//! 切替区間(カット間の切替)の計画。純粋な計算だけを置く。

use crate::frames::{frame, CutPlan};

/// 境界ごとの切替の指定(s2v-core には依存しないので、ここで持つ)。
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionParams {
    pub effect: String,
    pub size: Option<u32>,
    pub color: Option<[u8; 3]>,
    pub duration_ms: i64,
}

/// 縮めたあとの、境界の前後のコマ数。
#[derive(Debug, Clone, PartialEq)]
pub struct Boundary {
    /// 前のカットの末尾から取るコマ数
    pub pre: i64,
    /// 次のカットの先頭から取るコマ数
    pub post: i64,
    pub params: TransitionParams,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    /// カット `cut`(plans の添字)の、カット内のコマ範囲 [from, to)。from < to のものだけ作る
    Body { cut: usize, from: i64, to: i64 },
    /// plans[prev] と plans[next] の境界の切替クリップ(コマ数は pre + post)
    Transition {
        prev: usize,
        next: usize,
        boundary: Boundary,
    },
}

/// specs[i] は plans[i] へ入る境界の切替(None = ハードカット)。specs[0] は無視する。
/// 足りない specs は None 扱い。
/// 戻り値: 時系列のセグメントと警告。セグメントのコマ数の合計は plans のコマ数の合計に等しい。
pub fn plan_segments(
    plans: &[CutPlan],
    specs: &[Option<TransitionParams>],
    fps: u32,
) -> (Vec<Segment>, Vec<String>) {
    let mut warnings = Vec::new();
    // boundaries[i] は plans[i-1] と plans[i] の境界(境界ごとに独立に縮める。連鎖しない)
    let mut boundaries: Vec<Option<Boundary>> = vec![None; plans.len()];
    for i in 1..plans.len() {
        let Some(Some(params)) = specs.get(i) else {
            continue;
        };
        let n = frame(params.duration_ms, fps).max(0);
        let (pre, post) = (n / 2, n - n / 2);
        // 各カットは先頭側と末尾側に半分ずつまでしか使えない(両側の切替で重ならないため)
        let h = (plans[i - 1].frames / 2).min(plans[i].frames / 2).max(0);
        let (pre2, post2) = (pre.min(h), post.min(h));
        if pre2 + post2 < 2 {
            warnings.push(if n < 2 {
                format!(
                    "カット {} と {} の間の切替は時間が短すぎて 2 コマに満たないので、そのまま切り替えます",
                    plans[i - 1].cut_id,
                    plans[i].cut_id
                )
            } else {
                format!(
                    "カット {} と {} の間はカットが短すぎて切替を入れられないので、そのまま切り替えます",
                    plans[i - 1].cut_id,
                    plans[i].cut_id
                )
            });
            continue;
        }
        if (pre2, post2) != (pre, post) {
            warnings.push(format!(
                "カット {} と {} の間はカットが短いので、切替を {} コマから {} コマに縮めます",
                plans[i - 1].cut_id,
                plans[i].cut_id,
                n,
                pre2 + post2
            ));
        }
        boundaries[i] = Some(Boundary {
            pre: pre2,
            post: post2,
            params: params.clone(),
        });
    }

    let mut segments = Vec::new();
    for (i, plan) in plans.iter().enumerate() {
        if let Some(b) = &boundaries[i] {
            segments.push(Segment::Transition {
                prev: i - 1,
                next: i,
                boundary: b.clone(),
            });
        }
        let from = boundaries[i].as_ref().map_or(0, |b| b.post);
        let to = plan.frames
            - boundaries
                .get(i + 1)
                .and_then(|b| b.as_ref())
                .map_or(0, |b| b.pre);
        if from < to {
            segments.push(Segment::Body { cut: i, from, to });
        }
    }
    (segments, warnings)
}

/// 重ね画像の区間 (rel_start, ファイル名) を窓 [from, to) に切り出す。窓の先頭は rel 0。
/// from < 0(前倒し)のときは、カット先頭の区間を先頭に置く(from の分だけ後ろへずらす)。
pub fn window_intervals(intervals: &[(i64, String)], from: i64, to: i64) -> Vec<(i64, String)> {
    let len = to - from;
    if intervals.is_empty() || len <= 0 {
        return Vec::new();
    }
    // 窓の先頭で有効な区間(from が先頭より前なら、カット先頭の区間)
    let first = intervals
        .iter()
        .rposition(|(start, _)| *start <= from)
        .unwrap_or(0);
    let mut out = vec![(0, intervals[first].1.clone())];
    for (start, name) in &intervals[first + 1..] {
        let rel = start - from;
        if rel > 0 && rel < len {
            out.push((rel, name.clone()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(id: &str, frames: i64) -> CutPlan {
        CutPlan {
            cut_id: id.into(),
            start_frame: 0,
            frames,
            intervals: vec![],
        }
    }

    fn fade(ms: i64) -> Option<TransitionParams> {
        Some(TransitionParams {
            effect: "fade".into(),
            size: None,
            color: None,
            duration_ms: ms,
        })
    }

    fn total(segs: &[Segment]) -> i64 {
        segs.iter()
            .map(|s| match s {
                Segment::Body { from, to, .. } => to - from,
                Segment::Transition { boundary, .. } => boundary.pre + boundary.post,
            })
            .sum()
    }

    fn body(cut: usize, from: i64, to: i64) -> Segment {
        Segment::Body { cut, from, to }
    }

    fn tr(prev: usize, next: usize, pre: i64, post: i64, ms: i64) -> Segment {
        Segment::Transition {
            prev,
            next,
            boundary: Boundary {
                pre,
                post,
                params: fade(ms).unwrap(),
            },
        }
    }

    #[test]
    fn fade_500ms_at_30fps_is_15_frames() {
        assert_eq!(frame(500, 30), 15);
    }

    #[test]
    fn 三つのカットに二つの切替() {
        let plans = [plan("A", 60), plan("B", 60), plan("C", 60)];
        let (segs, warns) = plan_segments(&plans, &[None, fade(500), fade(500)], 30);
        assert_eq!(
            segs,
            vec![
                body(0, 0, 53),
                tr(0, 1, 7, 8, 500),
                body(1, 8, 53),
                tr(1, 2, 7, 8, 500),
                body(2, 8, 60),
            ]
        );
        assert!(warns.is_empty());
        assert_eq!(total(&segs), 180);
    }

    #[test]
    fn 指定なしなら本体だけ() {
        let plans = [plan("A", 60), plan("B", 60), plan("C", 60)];
        for specs in [vec![], vec![None, None, None], vec![fade(500)]] {
            let (segs, warns) = plan_segments(&plans, &specs, 30);
            assert_eq!(segs, vec![body(0, 0, 60), body(1, 0, 60), body(2, 0, 60)]);
            assert!(warns.is_empty());
        }
    }

    #[test]
    fn specs0_は無視する() {
        let plans = [plan("A", 60), plan("B", 60)];
        let (segs, _) = plan_segments(&plans, &[fade(500), None], 30);
        assert_eq!(segs, vec![body(0, 0, 60), body(1, 0, 60)]);
    }

    #[test]
    fn 短いカットは切替を縮めて警告する() {
        let plans = [plan("A", 60), plan("B", 6), plan("C", 60)];
        let (segs, warns) = plan_segments(&plans, &[None, fade(500), fade(500)], 30);
        assert_eq!(
            segs,
            vec![
                body(0, 0, 57),
                tr(0, 1, 3, 3, 500),
                // B は 6 コマすべてが切替に使われ、本体は残らない
                tr(1, 2, 3, 3, 500),
                body(2, 3, 60),
            ]
        );
        assert_eq!(warns.len(), 2);
        assert_eq!(total(&segs), 126);
    }

    #[test]
    fn 短いカットの警告は縮めた境界ごとに一件() {
        let plans = [plan("A", 60), plan("B", 6)];
        let (segs, warns) = plan_segments(&plans, &[None, fade(500)], 30);
        assert_eq!(
            segs,
            vec![body(0, 0, 57), tr(0, 1, 3, 3, 500), body(1, 3, 6)]
        );
        assert_eq!(warns.len(), 1);
        assert_eq!(total(&segs), 66);
    }

    #[test]
    fn 一コマのカットはハードカットに戻して警告する() {
        let plans = [plan("A", 60), plan("B", 1)];
        let (segs, warns) = plan_segments(&plans, &[None, fade(500)], 30);
        assert_eq!(segs, vec![body(0, 0, 60), body(1, 0, 1)]);
        assert_eq!(warns.len(), 1);
    }

    #[test]
    fn 色と_size_はそのまま渡る() {
        let plans = [plan("A", 60), plan("B", 60)];
        let p = TransitionParams {
            effect: "pixelize".into(),
            size: Some(24),
            color: Some([255, 0, 0]),
            duration_ms: 600,
        };
        let (segs, _) = plan_segments(&plans, &[None, Some(p.clone())], 30);
        let Segment::Transition { boundary, .. } = &segs[1] else {
            panic!("{segs:?}")
        };
        assert_eq!(boundary.params, p);
        assert_eq!((boundary.pre, boundary.post), (9, 9));
    }

    #[test]
    fn 長さ0と1のplansで落ちない() {
        let (segs, warns) = plan_segments(&[], &[fade(500)], 30);
        assert!(segs.is_empty() && warns.is_empty());
        let (segs, _) = plan_segments(&[plan("A", 10)], &[fade(500), fade(500)], 30);
        assert_eq!(segs, vec![body(0, 0, 10)]);
        let (segs, _) = plan_segments(&[plan("A", 0)], &[], 30);
        assert!(segs.is_empty());
    }

    #[test]
    fn コマ数の合計は常に保たれる() {
        let lens = [0i64, 1, 2, 3, 5, 6, 7, 15, 30, 61];
        let durations = [0i64, 30, 100, 500, 2000];
        for &a in &lens {
            for &b in &lens {
                for &c in &lens {
                    for &d in &durations {
                        for mix in 0..4 {
                            let plans = [plan("A", a), plan("B", b), plan("C", c)];
                            let specs = [
                                None,
                                if mix & 1 == 1 { fade(d) } else { None },
                                if mix & 2 == 2 { fade(d) } else { None },
                            ];
                            let (segs, _) = plan_segments(&plans, &specs, 30);
                            assert_eq!(total(&segs), a + b + c, "{a} {b} {c} {d} {mix}");
                            for s in &segs {
                                if let Segment::Body { cut, from, to } = s {
                                    assert!(0 <= *from && from < to && *to <= plans[*cut].frames);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn iv(v: &[(i64, &str)]) -> Vec<(i64, String)> {
        v.iter().map(|(t, n)| (*t, n.to_string())).collect()
    }

    #[test]
    fn 窓の切り出し() {
        let src = iv(&[(0, "a"), (10, "b"), (20, "c")]);
        assert_eq!(
            window_intervals(&src, 5, 25),
            iv(&[(0, "a"), (5, "b"), (15, "c")])
        );
        assert_eq!(window_intervals(&src, -4, 16), iv(&[(0, "a"), (14, "b")]));
        assert_eq!(window_intervals(&src, 12, 18), iv(&[(0, "b")]));
        assert!(window_intervals(&[], 0, 10).is_empty());
    }

    #[test]
    fn warning_distinguishes_short_duration_from_short_cuts() {
        let plans = [plan("S01-C01", 100), plan("S01-C02", 100)];
        // 切替の時間そのものが 2 コマ未満(1 コマ)
        let (_, w) = plan_segments(&plans, &[None, fade(30)], 30);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("時間が短すぎ"), "{}", w[0]);
        // 時間は足りるが、カットが短い
        let plans = [plan("S01-C01", 1), plan("S01-C02", 1)];
        let (_, w) = plan_segments(&plans, &[None, fade(1000)], 30);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("カットが短すぎ"), "{}", w[0]);
    }
}
