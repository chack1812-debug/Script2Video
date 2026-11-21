//! 切替クリップ(`xfade`)の ffmpeg の引数・効果の一覧・モザイクの式。プロセスは起動しない。

use std::collections::BTreeSet;

use crate::ffmpeg::{
    background_input_args, base_args, encode_args, layer_filter, overlay_input_args, Background,
    EncodeSettings,
};
use crate::transition::{Boundary, TransitionParams};

/// `ffmpeg -hide_banner -h filter=xfade` の出力から、`transition` の効果名だけを取り出す(`custom` を除く)。
pub fn parse_xfade_effects(help_text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    // `transition <int> …` の行の字下げ。これより深い字下げの行が効果名
    let mut option_indent = None;
    for line in help_text.lines() {
        let indent = line.len() - line.trim_start().len();
        let mut tokens = line.split_whitespace();
        let Some(name) = tokens.next() else {
            continue;
        };
        match option_indent {
            None => {
                if name == "transition" && tokens.next() == Some("<int>") {
                    option_indent = Some(indent);
                }
            }
            Some(oi) => {
                if indent <= oi {
                    break;
                }
                // 効果の行は「名前 番号 フラグ 説明」
                let numbered = tokens.next().is_some_and(|t| t.parse::<i64>().is_ok());
                if numbered && name != "custom" {
                    out.insert(name.to_string());
                }
            }
        }
    }
    out
}

/// 大きさ指定ありの `pixelize` の `xfade=transition=custom` の式。
/// P は 1 → 0 で進む(P > 0.5 の間は前の入力)。ブロックの大きさは中央で `size` px の最大になる。
/// `xfade` は yuv420p を受けず、入力は yuv444p(色差の平面も輝度と同じ大きさ)になるので、
/// どの平面(PLANE 0・1・2)も同じ大きさのブロックにする(`transition_filter` で yuv444p に揃えて渡す)。
/// `st()`/`ld()` はスライスの並列処理で壊れるので使わず、ブロックの大きさの式をそのまま繰り返す。
pub fn pixelize_expr(size: u32) -> String {
    let block = format!("max(1,floor({size}*(1-abs(2*P-1))))");
    let at = |f: String| format!("{f}(floor(X/{block})*{block},floor(Y/{block})*{block})");
    let pick = |c: char| {
        format!(
            "if(eq(PLANE,0),{},if(eq(PLANE,1),{},{}))",
            at(format!("{c}0")),
            at(format!("{c}1")),
            at(format!("{c}2"))
        )
    };
    format!("if(gt(P,0.5),{},{})", pick('a'), pick('b'))
}

/// 切替クリップの片側の素材(カットの背景・窓に合わせた重ね画像の一覧・カット内の窓 [from, to))。
#[derive(Debug, Clone)]
pub struct TransitionInput<'a> {
    pub bg: &'a Background,
    pub overlay_list: &'a str,
    pub from: i64,
    pub to: i64,
}

/// k コマの秒数(マイクロ秒に四捨五入した小数)。
fn seconds(k: i64, fps: u32) -> String {
    let fps = i128::from(fps);
    let us = (2 * i128::from(k) * 1_000_000 + fps).div_euclid(2 * fps);
    format!("{}.{:06}", us / 1_000_000, us % 1_000_000)
}

/// k コマで混ぜる `xfade` フィルタ(入力のラベルは呼び出し側が付ける)。
fn xfade_filter(p: &TransitionParams, k: i64, fps: u32) -> String {
    let transition = match (p.effect.as_str(), p.size) {
        ("pixelize", Some(size)) => format!("custom:expr='{}'", pixelize_expr(size)),
        (effect, _) => effect.to_string(),
    };
    format!(
        "xfade=transition={transition}:duration={}:offset=0",
        seconds(k, fps)
    )
}

/// k コマの単色(BT.709・tv レンジに変換した色)のフィルタ。`xfade` に渡すので yuv444p。
fn color_filter(rgb: [u8; 3], k: i64, s: &EncodeSettings, label: &str) -> String {
    let [r, g, b] = rgb;
    format!(
        "color=c=0x{r:02X}{g:02X}{b:02X}:s={}x{}:r={},format=rgb24,scale=out_color_matrix=bt709:out_range=tv,format=yuv444p,setsar=1,trim=end_frame={k},setpts=PTS-STARTPTS[{label}]",
        s.width, s.height, s.fps
    )
}

/// 切替クリップの `-filter_complex` 文字列。入力は 0・1 が前の背景・重ね画像、2・3 が次の背景・重ね画像。
/// `xfade` は yuv420p を受けない(ffmpeg が yuv444p への変換を自動で挟む)ので、入力を明示的に
/// yuv444p(同じ大きさ・SAR 1・同じ fps)に揃えて渡し、混ぜたあとで yuv420p に戻す。
pub fn transition_filter(
    prev: &TransitionInput,
    next: &TransitionInput,
    b: &Boundary,
    s: &EncodeSettings,
) -> String {
    let n = b.pre + b.post;
    let p = layer_filter(prev.bg, 0, 1, prev.from, prev.to, s, "0");
    let q = layer_filter(next.bg, 2, 3, next.from, next.to, s, "1");
    match b.params.color {
        None => format!(
            "{p};{q};[v0]format=yuv444p[p0];[v1]format=yuv444p[p1];[p0][p1]{},format=yuv420p[v]",
            xfade_filter(&b.params, n, s.fps)
        ),
        // 前の窓の先頭 pre コマ → 単色、単色 → 次の窓の後ろ post コマ、を同じ効果で混ぜてつなぐ
        Some(rgb) => format!(
            "{p};{q};[v0]trim=end_frame={pre},setpts=PTS-STARTPTS,format=yuv444p[p0];[v1]trim=start_frame={pre},setpts=PTS-STARTPTS,format=yuv444p[p1];{c0};{c1};[p0][c0]{x0}[x0];[c1][p1]{x1}[x1];[x0][x1]concat=n=2:v=1:a=0,format=yuv420p[v]",
            pre = b.pre,
            c0 = color_filter(rgb, b.pre, s, "c0"),
            c1 = color_filter(rgb, b.post, s, "c1"),
            x0 = xfade_filter(&b.params, b.pre, s.fps),
            x1 = xfade_filter(&b.params, b.post, s.fps),
        ),
    }
}

/// 切替クリップ(pre + post コマ)を作る ffmpeg の引数。エンコード設定はカットファイルと同じ。
/// 前の窓は `[L_prev − pre, L_prev + post)`、次の窓は `[−pre, post)` を呼び出し側が渡す。
pub fn transition_args(
    prev: &TransitionInput,
    next: &TransitionInput,
    b: &Boundary,
    out: &str,
    s: &EncodeSettings,
) -> Vec<String> {
    let mut a = base_args();
    for t in [prev, next] {
        a.extend(background_input_args(t.bg, s));
        a.extend(overlay_input_args(t.overlay_list));
    }
    a.push("-filter_complex".into());
    a.push(transition_filter(prev, next, b, s));
    a.extend(encode_args(b.pre + b.post, out, s));
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::{cut_args, Fit};

    /// この環境の ffmpeg(2026-03 の gyan full build)の `ffmpeg -hide_banner -h filter=xfade` の実出力の抜粋。
    const HELP: &str = "Filter xfade
  Cross fade one video with another video.
    slice threading supported
    Inputs:
       #0: main (video)
       #1: xfade (video)
    Outputs:
       #0: default (video)
xfade AVOptions:
   transition        <int>        ..FV....... set cross fade transition (from -1 to 57) (default fade)
     custom          -1           ..FV....... custom transition
     fade            0            ..FV....... fade transition
     wipeleft        1            ..FV....... wipe left transition
     pixelize        26           ..FV....... pixelize transition
     revealup        56           ..FV....... reveal up transition
     revealdown      57           ..FV....... reveal down transition
   duration          <duration>   ..FV....... set cross fade duration (default 1)
   offset            <duration>   ..FV....... set cross fade start relative to first input stream (default 0)
   expr              <string>     ..FV....... set expression for custom transition
";

    #[test]
    fn 効果の一覧を読む() {
        let e = parse_xfade_effects(HELP);
        for name in ["fade", "wipeleft", "pixelize", "revealup", "revealdown"] {
            assert!(e.contains(name), "{name}: {e:?}");
        }
        for name in ["custom", "duration", "offset", "expr", "transition", "#0:"] {
            assert!(!e.contains(name), "{name}: {e:?}");
        }
        assert_eq!(e.len(), 5);
        assert!(parse_xfade_effects("").is_empty());
        assert!(parse_xfade_effects("Unknown filter 'xfade'.").is_empty());
    }

    #[test]
    fn モザイクの式() {
        let e = pixelize_expr(48);
        assert!(!e.contains("st(") && !e.contains("ld("), "{e}");
        assert!(e.starts_with("if(gt(P,0.5),"), "{e}");
        assert!(e.contains("max(1,floor(48*(1-abs(2*P-1))))"), "{e}");
        // xfade の中は yuv444p なので、色差の平面でもブロックを半分にしない(実 ffmpeg で確認。報告書を参照)
        assert!(!e.contains("if(eq(PLANE,0),1,2)"), "{e}");
        assert!(
            e.contains("if(eq(PLANE,0),a0(") && e.contains("if(eq(PLANE,1),a1("),
            "{e}"
        );
        for f in ["a0(", "a1(", "a2(", "b0(", "b1(", "b2("] {
            assert!(e.contains(f), "{f}: {e}");
        }
        // 前の入力(a)が先、次の入力(b)が後
        assert!(e.find("a0(").unwrap() < e.find("b0(").unwrap());
        // フィルタの区切りの ':' を含まない(フィルタの引数の中で式が切れないため)
        assert!(!e.contains(':'), "{e}");
        let open = e.matches('(').count();
        assert_eq!(open, e.matches(')').count(), "{e}");
    }

    fn st() -> EncodeSettings {
        EncodeSettings {
            width: 640,
            height: 360,
            fps: 30,
            crf: 20,
            preset: "medium".into(),
            threads: 4,
            fit: Fit::Contain,
            background: [0, 0, 0],
        }
    }

    fn boundary(effect: &str, size: Option<u32>, color: Option<[u8; 3]>) -> Boundary {
        Boundary {
            pre: 7,
            post: 8,
            params: TransitionParams {
                effect: effect.into(),
                size,
                color,
                duration_ms: 500,
            },
        }
    }

    fn filter_of(a: &[String]) -> &str {
        &a[a.iter().position(|x| x == "-filter_complex").unwrap() + 1]
    }

    #[test]
    fn 切替クリップの引数() {
        let png = Background::Png {
            path: "a.png".into(),
        };
        let vid = Background::Video {
            path: "v.mp4".into(),
            looped: false,
            matrix: "bt709".into(),
            range: "tv".into(),
        };
        let prev = TransitionInput {
            bg: &png,
            overlay_list: "tov_a.txt",
            from: 53,
            to: 68,
        };
        let next = TransitionInput {
            bg: &vid,
            overlay_list: "tov_b.txt",
            from: -7,
            to: 8,
        };
        let a = transition_args(&prev, &next, &boundary("fade", None, None), "tr.mp4", &st());
        // 入力は 前の背景・前の重ね・次の背景・次の重ね の順
        let inputs: Vec<&str> = a
            .iter()
            .enumerate()
            .filter(|(_, x)| *x == "-i")
            .map(|(i, _)| a[i + 1].as_str())
            .collect();
        assert_eq!(inputs, ["a.png", "tov_a.txt", "v.mp4", "tov_b.txt"]);
        let f = filter_of(&a);
        assert!(f.starts_with("[0:v]setpts=PTS-STARTPTS,fps=30,"), "{f}");
        assert!(
            f.contains("trim=start_frame=53:end_frame=68,setpts=PTS-STARTPTS[bg0];[1:v]"),
            "{f}"
        );
        assert!(f.contains("[bg0][o0]overlay="), "{f}");
        assert!(f.contains("[2:v]setpts=PTS-STARTPTS,fps=30,"), "{f}");
        assert!(
            f.contains("tpad=stop_mode=clone:stop=-1,tpad=start_mode=clone:start=7,trim=start_frame=0:end_frame=15,setpts=PTS-STARTPTS[bg1];[3:v]"),
            "{f}"
        );
        assert!(
            f.ends_with(";[v0]format=yuv444p[p0];[v1]format=yuv444p[p1];[p0][p1]xfade=transition=fade:duration=0.500000:offset=0,format=yuv420p[v]"),
            "{f}"
        );
        // エンコードの設定はカットと同じ(出力の 15 コマ)
        let cut = cut_args(&png, "ovl.txt", 15, "tr.mp4", &st());
        let tail = |v: &[String]| -> Vec<String> {
            v[v.iter().position(|x| x == "-map").unwrap()..].to_vec()
        };
        assert_eq!(tail(&a), tail(&cut));
        assert_eq!(&a[..3], &cut[..3]);
    }

    #[test]
    fn モザイクの大きさの指定は_custom() {
        let png = Background::Png {
            path: "a.png".into(),
        };
        let t = TransitionInput {
            bg: &png,
            overlay_list: "o.txt",
            from: 0,
            to: 15,
        };
        let f = transition_filter(&t, &t, &boundary("pixelize", Some(24), None), &st());
        assert!(
            f.contains(&format!(
                "[p0][p1]xfade=transition=custom:expr='{}':duration=0.500000:offset=0,format=yuv420p[v]",
                pixelize_expr(24)
            )),
            "{f}"
        );
        let f = transition_filter(&t, &t, &boundary("pixelize", None, None), &st());
        assert!(f.contains("xfade=transition=pixelize:duration="), "{f}");
    }

    #[test]
    fn 色を挟む切替() {
        let png = Background::Png {
            path: "a.png".into(),
        };
        let t = TransitionInput {
            bg: &png,
            overlay_list: "o.txt",
            from: 0,
            to: 15,
        };
        let f = transition_filter(
            &t,
            &t,
            &boundary("wipeleft", None, Some([255, 0, 16])),
            &st(),
        );
        assert!(
            f.contains("[v0]trim=end_frame=7,setpts=PTS-STARTPTS,format=yuv444p[p0]"),
            "{f}"
        );
        assert!(
            f.contains("[v1]trim=start_frame=7,setpts=PTS-STARTPTS,format=yuv444p[p1]"),
            "{f}"
        );
        assert!(f.contains("color=c=0xFF0010:s=640x360:r=30,format=rgb24,scale=out_color_matrix=bt709:out_range=tv,format=yuv444p,setsar=1,trim=end_frame=7,setpts=PTS-STARTPTS[c0]"), "{f}");
        assert!(
            f.contains("trim=end_frame=8,setpts=PTS-STARTPTS[c1]"),
            "{f}"
        );
        // 7/30 秒 = 0.233333、8/30 秒 = 0.266667(どちらも同じ効果・同じ向き)
        assert!(
            f.contains("[p0][c0]xfade=transition=wipeleft:duration=0.233333:offset=0[x0]"),
            "{f}"
        );
        assert!(
            f.contains("[c1][p1]xfade=transition=wipeleft:duration=0.266667:offset=0[x1]"),
            "{f}"
        );
        assert!(
            f.ends_with("[x0][x1]concat=n=2:v=1:a=0,format=yuv420p[v]"),
            "{f}"
        );
    }

    #[test]
    fn 秒数の丸め() {
        assert_eq!(seconds(15, 30), "0.500000");
        assert_eq!(seconds(7, 30), "0.233333");
        assert_eq!(seconds(8, 30), "0.266667");
        assert_eq!(seconds(90, 60), "1.500000");
    }
}
