//! `script2video render`(映像工程設計書 §4)。
//! 素材・吹き出し・ト書き・音声を合成して `output.mp4` を作る。失敗したときは `output.mp4` を変えない。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use s2v_core::config::{Fit as CoreFit, RenderConfig};
use s2v_core::transition::TransitionSpec;
use s2v_export::wavio::read_stereo_48k;
use s2v_render::bubbles::Placed;
use s2v_render::draw::Overlay;
use s2v_render::font::FontFace;
use s2v_render::scene::{compose, draw_item, Item, Placement, SubtitleIssue, SubtitleProblem};
use s2v_timeline::chapters::{ffmetadata, resolve_chapters, youtube_text, youtube_warnings};
use s2v_timeline::{CutEntry, Timeline};
use s2v_video::audio_check::{check_audio, check_av_length, decode_args, f32le, is_silent};
use s2v_video::ffmpeg::{
    concat_args, concat_list, cut_args, mux_args, window_args, Background, EncodeSettings, Fit,
};
use s2v_video::frames::{overlay_list, total_frames, CutPlan};
use s2v_video::probe::{
    chapters_probe_args, check_chapters, check_cut, check_cuts_consistent, check_output,
    probe_args, without_chapter_track,
};
use s2v_video::transition::{plan_segments, window_intervals, Segment, TransitionParams};
use s2v_video::xfade::{parse_xfade_effects, transition_args, TransitionInput};

use crate::layout::{check_contained, normalize_path, script_folder};
use crate::prepare::{preflight, prepare, probe_file, run_checked, MissingAssets, Prepared};
use crate::proclog::ProcLog;
use crate::Outcome;

pub struct RenderArgs {
    pub script: PathBuf,
    /// 設定ファイル(省略時は同梱の既定設定)。
    pub config: Option<PathBuf>,
}

/// 実行して終了コードを返す。予期しないエラーは終了コード 2。
pub fn run_render(args: &RenderArgs) -> Outcome {
    match render(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("[ERROR] {e:#}");
            Outcome::Failed
        }
    }
}

fn render(args: &RenderArgs) -> anyhow::Result<Outcome> {
    // 何かを書く前の検査。失敗は標準エラーにだけ出す(Process.log はまだ触らない)
    let pf = match preflight(&args.script, args.config.as_deref()) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("[ERROR] {msg}");
            eprintln!("[ERROR] 出力していません");
            return Ok(Outcome::Failed);
        }
    };
    let (config, dir) = (&pf.config, &pf.dir);

    // 2. Process.log(追記)
    let mut log = ProcLog::append(&dir.join("Process.log"), "render")?;
    let result = render_main(args, &config.render, dir, &mut log);
    match result {
        // 成功: output.mp4 は置き換え済み。ログの書込み確認は置き換えの前に済ませてあるので、
        // ここで失敗扱いにしない(置き換え後の結果を覆さない)
        Ok(RenderEnd::Written) if log.warning_count() > 0 => Ok(Outcome::Warnings),
        Ok(RenderEnd::Written) => Ok(Outcome::Ok),
        // 字幕の問題で止めた: output.mp4 は作っていない。警告(終了コード 1)で終わる
        Ok(RenderEnd::Refused) => Ok(refused_outcome(&log)),
        Err(msg) => {
            log.error(&msg);
            log.error("output.mp4 は変更していません");
            if let Err(e) = log.check() {
                eprintln!("[ERROR] {e:#}");
            }
            Ok(Outcome::Failed)
        }
    }
}

/// 止めたときの終わり方。警告がログに残っていなければ、理由を追えないので失敗(2)にする。
fn refused_outcome(log: &ProcLog) -> Outcome {
    match log.check() {
        Ok(()) => Outcome::Warnings,
        Err(e) => {
            eprintln!("[ERROR] {e:#}");
            Outcome::Failed
        }
    }
}

/// `max(1, 論理コア数 ÷ jobs)`。
fn threads_for(cores: usize, jobs: u32) -> u32 {
    (cores / jobs.max(1) as usize).max(1) as u32
}

/// 区間ごとの項目の組に重ね画像のファイル名を割り当てる。同じ組は 1 つのファイルにまとめる。
/// 戻り値: (組 → ファイル名, カットごとの (r_k, ファイル名))。空の組は `ov_empty.png`。
#[allow(clippy::type_complexity)]
fn assign_overlay_files(
    plans: &[CutPlan],
) -> (BTreeMap<Vec<String>, String>, Vec<Vec<(i64, String)>>) {
    let mut files: BTreeMap<Vec<String>, String> = BTreeMap::new();
    let mut next = 1;
    let mut per_cut = Vec::new();
    for plan in plans {
        let mut v = Vec::new();
        for iv in &plan.intervals {
            let name = files
                .entry(iv.items.clone())
                .or_insert_with(|| {
                    if iv.items.is_empty() {
                        "ov_empty.png".to_string()
                    } else {
                        let n = format!("ov_{next:04}.png");
                        next += 1;
                        n
                    }
                })
                .clone();
            v.push((iv.rel_start, name));
        }
        per_cut.push(v);
    }
    (files, per_cut)
}

/// 重ね画像を描いて `seg` に PNG として書く。
fn write_overlays(
    seg: &Path,
    files: &BTreeMap<Vec<String>, String>,
    items: &[Item],
    placed: &BTreeMap<String, Placed>,
    clipped: &BTreeSet<String>,
    cfg: &RenderConfig,
    face: &FontFace,
) -> Result<(), String> {
    // 使われる項目だけを 1 回ずつ描く
    let used: BTreeSet<&String> = files.keys().flatten().collect();
    let by_id: BTreeMap<&str, &Item> = items.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut drawn: BTreeMap<&str, Overlay> = BTreeMap::new();
    for id in used {
        let ov = draw_item(
            by_id[id.as_str()],
            &placed[id],
            clipped.contains(id.as_str()),
            cfg,
            face,
        )
        .map_err(|e| format!("{id}: {e}"))?;
        drawn.insert(id.as_str(), ov);
    }
    for (set, name) in files {
        let layers: Vec<(&Placed, &Overlay)> = set
            .iter()
            .map(|id| (&placed[id], &drawn[id.as_str()]))
            .collect();
        let img = compose(cfg, &layers);
        let png = img
            .encode_png()
            .map_err(|e| format!("{name} を PNG にできません: {e}"))?;
        std::fs::write(seg.join(name), png).map_err(|e| format!("{name} を書けません: {e}"))?;
    }
    Ok(())
}

/// `render_main` の終わり方。
#[derive(Debug)]
enum RenderEnd {
    /// output.mp4 を置き換えた
    Written,
    /// 字幕の問題で止めた(output.mp4 は作らず、変えてもいない)
    Refused,
}

/// 字幕の問題 1 件を、Process.log に書く文にする。
fn subtitle_issue_message(i: &SubtitleIssue) -> String {
    match &i.problem {
        SubtitleProblem::TooManyLines { lines } => {
            let who = i
                .speaker
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!(" {s}"))
                .unwrap_or_default();
            format!(
                "{}{who}: 台詞が四行以上({lines} 行)です。台詞を分割して台本を作り直してください: {}",
                i.id, i.text
            )
        }
        SubtitleProblem::Overflow => format!(
            "{}: 字幕が画面に収まりません(同時に出る字幕が多いか、字幕が高すぎます)",
            i.id
        ),
    }
}

/// カットごとの、そのカットへ入る境界の切替(`plans` と同じ並び。None はハードカット)。
/// 台本(`timeline.json` のカットの `transition`)の指定が優先し、無ければ `config.toml` の既定。
/// `cut` は既定を打ち消してハードカットにする。`plans[0]` は入る元が無いので常に None。
/// カットはカット ID で引くので、`plan_cuts` が落としたカット(コマ数 0)の指定は使われない。
pub fn resolve_specs(
    plans: &[CutPlan],
    tl: &Timeline,
    default: &Option<TransitionSpec>,
) -> Vec<Option<TransitionParams>> {
    let by_id: BTreeMap<&str, &CutEntry> = tl
        .scenes
        .iter()
        .flat_map(|s| &s.cuts)
        .map(|c| (c.id.as_str(), c))
        .collect();
    let from_default = || match default {
        Some(TransitionSpec::Effect(t)) => Some(TransitionParams {
            effect: t.effect.clone(),
            size: t.size,
            color: t.color,
            duration_ms: t.duration_ms,
        }),
        Some(TransitionSpec::Cut) | None => None,
    };
    plans
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 {
                return None;
            }
            match by_id
                .get(p.cut_id.as_str())
                .and_then(|c| c.transition.as_ref())
            {
                Some(t) if t.effect == "cut" => None,
                // duration_ms が無い効果は timeline.json の検証で弾かれている
                Some(t) => t.duration_ms.map(|ms| TransitionParams {
                    effect: t.effect.clone(),
                    size: t.size,
                    color: t.color.as_deref().and_then(RenderConfig::rgb),
                    duration_ms: ms,
                }),
                None => from_default(),
            }
        })
        .collect()
}

/// `plan_cuts` が落としたカット(コマ数 0)や、落とした結果として動画の先頭になったカットに
/// 台本の切替の指定があるとき、その指定が使われない旨の警告を作る(仕様 5.1「警告して無視」)。
/// `cut` は切替ではないので警告しない。台本の最初のカットの指定は validate が警告する。
pub fn dropped_transition_warnings(plans: &[CutPlan], tl: &Timeline) -> Vec<String> {
    let kept: BTreeSet<&str> = plans.iter().map(|p| p.cut_id.as_str()).collect();
    let cuts: Vec<&CutEntry> = tl.scenes.iter().flat_map(|s| &s.cuts).collect();
    let has_transition = |c: &CutEntry| c.transition.as_ref().is_some_and(|t| t.effect != "cut");
    let mut warnings = Vec::new();
    for c in &cuts {
        if !kept.contains(c.id.as_str()) && has_transition(c) {
            warnings.push(format!(
                "カット {} は長さが 0 コマで動画に出ないので、そのカットの切替の指定は無視します",
                c.id
            ));
        }
    }
    if let (Some(first), Some(head)) = (plans.first(), cuts.first()) {
        if first.cut_id != head.id {
            if let Some(c) = cuts.iter().find(|c| c.id == first.cut_id) {
                if has_transition(c) {
                    warnings.push(format!(
                        "カット {} は動画の最初のカットになるので、入る元が無く、切替の指定は無視します",
                        c.id
                    ));
                }
            }
        }
    }
    warnings
}

/// 使う切替の効果が、ffmpeg の `xfade` の効果の一覧 `available` にあるかを確かめる。
pub fn check_effects(
    available: &BTreeSet<String>,
    specs: &[Option<TransitionParams>],
) -> Result<(), String> {
    let missing: BTreeSet<&str> = specs
        .iter()
        .flatten()
        .map(|p| p.effect.as_str())
        .filter(|e| !available.contains(*e))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "使っている ffmpeg の xfade に無い切替効果です: {}(使える効果は ffmpeg -hide_banner -h filter=xfade で確かめられます)",
        missing.into_iter().collect::<Vec<_>>().join("、")
    ))
}

/// 作るファイル 1 つ(カット本体または切替クリップ)。
struct SegmentJob {
    /// `cut_NNNN.mp4` / `tr_NNNN.mp4`
    name: String,
    /// ログに書く説明(カット ID など)
    label: String,
    /// 期待するコマ数
    frames: i64,
}

fn render_main(
    args: &RenderArgs,
    cfg: &RenderConfig,
    dir: &Path,
    log: &mut ProcLog,
) -> Result<RenderEnd, String> {
    let cwd =
        std::env::current_dir().map_err(|e| format!("現在のフォルダを取得できません: {e}"))?;
    let abs = |p: &Path| normalize_path(p, &cwd).to_string_lossy().into_owned();

    // 2〜7. 起動時の検査(bubbles と共通)
    let Prepared {
        timeline: tl,
        face,
        ffmpeg,
        ffprobe,
        items,
        placement:
            Placement {
                placed,
                clipped,
                subtitle_issues,
            },
        plans,
        assets,
        ..
    } = prepare(&args.script, cfg, dir, MissingAssets::Error, log)?;

    // チャプター: 台本の #chapter(無ければ chapter_auto でシーンごと)。問題は警告だけ
    let (chapters, chapter_warnings) = resolve_chapters(&tl, cfg.chapter_auto);
    for w in chapter_warnings
        .iter()
        .chain(&youtube_warnings(&chapters, tl.duration_ms))
    {
        log.warn(w);
    }

    // 字幕の問題があれば、作業フォルダに触る前に全件を書いて止める
    if !subtitle_issues.is_empty() {
        for i in &subtitle_issues {
            log.warn(subtitle_issue_message(i));
        }
        log.warn("output.mp4 は作っていません(変更もしていません)");
        return Ok(RenderEnd::Refused);
    }

    // 切替: 台本の指定と config.toml の既定を解決し、使う効果が ffmpeg にあるかを
    // 作業フォルダに触る前に確かめる(切替が 1 つも無ければ ffmpeg に問い合わせない)
    let specs = resolve_specs(&plans, &tl, &cfg.transition);
    if specs.iter().any(Option::is_some) {
        let help = run_checked(
            &ffmpeg,
            &["-hide_banner".into(), "-h".into(), "filter=xfade".into()],
            dir,
        )?;
        check_effects(
            &parse_xfade_effects(&String::from_utf8_lossy(&help)),
            &specs,
        )?;
    }
    let (segments, mut segment_warnings) = plan_segments(&plans, &specs, cfg.fps);
    segment_warnings.extend(dropped_transition_warnings(&plans, &tl));
    for w in &segment_warnings {
        log.warn(w);
    }

    let total = total_frames(tl.duration_ms, cfg.fps);
    let seg = dir.join("work").join("render").join("seg");
    let backgrounds: Vec<Background> = plans
        .iter()
        .map(|p| assets[&p.cut_id].background.clone())
        .collect();

    // 8. 作業フォルダ
    let root = script_folder(&args.script, &cwd);
    check_contained(&root, "work").map_err(|e| format!("{e:#}"))?;
    check_contained(&root, "work/render").map_err(|e| format!("{e:#}"))?;
    let render_dir = dir.join("work").join("render");
    if render_dir.exists() {
        std::fs::remove_dir_all(&render_dir)
            .map_err(|e| format!("{} を消せません: {e}", render_dir.display()))?;
    }
    std::fs::create_dir_all(&seg).map_err(|e| format!("{} を作れません: {e}", seg.display()))?;

    // 9. 重ね画像と一覧
    let (files, per_cut) = assign_overlay_files(&plans);
    write_overlays(&seg, &files, &items, &placed, &clipped, cfg, &face)?;
    let settings = EncodeSettings {
        width: cfg.width,
        height: cfg.height,
        fps: cfg.fps,
        crf: cfg.crf,
        preset: cfg.preset.clone(),
        threads: threads_for(
            std::thread::available_parallelism().map_or(1, |n| n.get()),
            cfg.jobs,
        ),
        fit: match cfg.fit {
            CoreFit::Contain => Fit::Contain,
            CoreFit::Cover => Fit::Cover,
        },
        background: RenderConfig::rgb(&cfg.background).unwrap_or([0, 0, 0]),
    };
    let write_list = |name: &str, text: String| {
        std::fs::write(seg.join(name), text).map_err(|e| format!("{name} を書けません: {e}"))
    };
    let mut seg_jobs: Vec<SegmentJob> = Vec::new();
    let mut ffmpeg_jobs: Vec<Vec<String>> = Vec::new();
    let mut tr_no = 0;
    for segment in &segments {
        match segment {
            Segment::Body { cut: i, from, to } => {
                let (i, plan) = (*i, &plans[*i]);
                let no = i + 1;
                let (cut_name, list_name) =
                    (format!("cut_{no:04}.mp4"), format!("ovl_{no:04}.txt"));
                if (*from, *to) == (0, plan.frames) {
                    // 切替の無いカット: 今までと同じ
                    write_list(&list_name, overlay_list(&per_cut[i], plan.frames, cfg.fps))?;
                    ffmpeg_jobs.push(cut_args(
                        &backgrounds[i],
                        &list_name,
                        plan.frames,
                        &cut_name,
                        &settings,
                    ));
                } else {
                    // 切替の区間を除いたカットの本体
                    write_list(
                        &list_name,
                        overlay_list(
                            &window_intervals(&per_cut[i], *from, *to),
                            to - from,
                            cfg.fps,
                        ),
                    )?;
                    ffmpeg_jobs.push(window_args(
                        &backgrounds[i],
                        &list_name,
                        *from,
                        *to,
                        &cut_name,
                        &settings,
                    ));
                }
                seg_jobs.push(SegmentJob {
                    name: cut_name,
                    label: plan.cut_id.clone(),
                    frames: to - from,
                });
            }
            Segment::Transition {
                prev,
                next,
                boundary,
            } => {
                tr_no += 1;
                let (pre, post) = (boundary.pre, boundary.post);
                let len = plans[*prev].frames;
                let name = format!("tr_{tr_no:04}.mp4");
                let (prev_list, next_list) = (
                    format!("ovl_tr_{tr_no:04}_prev.txt"),
                    format!("ovl_tr_{tr_no:04}_next.txt"),
                );
                // 前のカットは [L − pre, L + post)(延長つき)、次のカットは [−pre, post)(前倒しつき)
                write_list(
                    &prev_list,
                    overlay_list(
                        &window_intervals(&per_cut[*prev], len - pre, len + post),
                        pre + post,
                        cfg.fps,
                    ),
                )?;
                write_list(
                    &next_list,
                    overlay_list(
                        &window_intervals(&per_cut[*next], -pre, post),
                        pre + post,
                        cfg.fps,
                    ),
                )?;
                ffmpeg_jobs.push(transition_args(
                    &TransitionInput {
                        bg: &backgrounds[*prev],
                        overlay_list: &prev_list,
                        from: len - pre,
                        to: len + post,
                    },
                    &TransitionInput {
                        bg: &backgrounds[*next],
                        overlay_list: &next_list,
                        from: -pre,
                        to: post,
                    },
                    boundary,
                    &name,
                    &settings,
                ));
                seg_jobs.push(SegmentJob {
                    name,
                    label: format!(
                        "{} → {} の切替 {}",
                        plans[*prev].cut_id, plans[*next].cut_id, boundary.params.effect
                    ),
                    frames: pre + post,
                });
            }
        }
    }

    // 10. カットファイル・切替クリップ(jobs 個まで並列)
    let results = run_parallel(&ffmpeg, &seg, &ffmpeg_jobs, cfg.jobs as usize);
    let mut first_error = None;
    for (job, r) in seg_jobs.iter().zip(&results) {
        match r {
            Some(Ok(d)) => log.info(format!(
                "{} を作りました({}、{:.2} 秒)",
                job.name,
                job.label,
                d.as_secs_f64()
            )),
            Some(Err(e)) => {
                first_error.get_or_insert_with(|| format!("{}: {e}", job.label));
            }
            None => {}
        }
    }
    if let Some(e) = first_error {
        return Err(e);
    }

    // 11. カットの検査・連結・多重化(コマ数の期待値は切替の区間を差し引いた値)
    let mut probes = Vec::new();
    let mut internal = Vec::new();
    for job in &seg_jobs {
        let name = &job.name;
        let p = probe_file(&ffprobe, &probe_args(name), &seg)?;
        internal.extend(
            check_cut(&p, job.frames, cfg.fps)
                .into_iter()
                .map(|e| format!("{name}: {e}")),
        );
        probes.push((name.clone(), p));
    }
    let cut_files: Vec<String> = seg_jobs.into_iter().map(|j| j.name).collect();
    internal.extend(check_cuts_consistent(&probes));
    if !internal.is_empty() {
        return Err(format!(
            "内部の誤り: カットファイルが想定と違います\n{}",
            internal.join("\n")
        ));
    }
    std::fs::write(seg.join("concat.txt"), concat_list(&cut_files))
        .map_err(|e| format!("concat.txt を書けません: {e}"))?;
    run_checked(&ffmpeg, &concat_args("concat.txt", "video.mp4"), &seg)?;
    let wav = dir.join("full_dialogue.wav");
    let chapters_meta = if chapters.is_empty() {
        None
    } else {
        write_list(CHAPTERS_META, ffmetadata(&chapters, tl.duration_ms))?;
        Some(CHAPTERS_META)
    };
    run_checked(
        &ffmpeg,
        &mux_args(
            "video.mp4",
            &abs(&wav),
            "output.tmp.mp4",
            &cfg.audio_bitrate,
            chapters_meta,
        ),
        &seg,
    )?;

    // 12. 出力の検証(チャプターがあれば、増えるチャプター用のトラックを除いて調べる)
    let mut out_probe = probe_file(&ffprobe, &probe_args("output.tmp.mp4"), &seg)?;
    if !chapters.is_empty() {
        out_probe = without_chapter_track(&out_probe);
    }
    let mut errs = check_output(&out_probe, cfg.width, cfg.height, cfg.fps, total);
    if !chapters.is_empty() {
        let json = run_checked(&ffprobe, &chapters_probe_args("output.tmp.mp4"), &seg)?;
        let expected: Vec<(i64, String)> = chapters
            .iter()
            .map(|c| (c.start_ms, c.title.clone()))
            .collect();
        errs.extend(check_chapters(&String::from_utf8_lossy(&json), &expected));
    }
    let decoded = f32le(&run_checked(&ffmpeg, &decode_args("output.tmp.mp4"), &seg)?);
    let reference: Vec<f32> = read_stereo_48k(&wav)
        .map_err(|e| format!("full_dialogue.wav を読めません: {e:#}"))?
        .iter()
        .map(|f| (f[0] + f[1]) / 2.0)
        .collect();
    if is_silent(&reference) {
        log.info("full_dialogue.wav 全体が無音なので、音声の時刻の検査を飛ばしました");
    }
    errs.extend(check_audio(&reference, &decoded));
    errs.extend(check_av_length(total, cfg.fps, decoded.len()));
    if !errs.is_empty() {
        return Err(format!("出力の検証に失敗しました\n{}", errs.join("\n")));
    }

    // 13. 置き換え(チャプターがあれば output.chapters.txt を一時ファイルに書いてから、mp4 と一緒に)
    let chapters_txt = if chapters.is_empty() {
        None
    } else {
        Some(stage_chapters_txt(
            dir,
            &youtube_text(&chapters),
            chapters.len(),
        )?)
    };
    commit_output(
        log,
        &seg.join("output.tmp.mp4"),
        &dir.join("output.mp4"),
        chapters_txt.as_ref(),
        &format!(
            "output.mp4 を書き出しました({total} コマ、{:.2} 秒)",
            total as f64 / f64::from(cfg.fps)
        ),
    )
}

/// 多重化に渡す ffmetadata(seg の中)。
const CHAPTERS_META: &str = "chapters.ffmeta";

/// output.chapters.txt の置き換えの準備ができたもの。
struct ChaptersCommit {
    /// 書き終えた一時ファイル(出力フォルダの output.chapters.txt.tmp)
    tmp: PathBuf,
    /// output.chapters.txt
    out: PathBuf,
    /// 置き換え前の output.chapters.txt の内容(無ければ None)。mp4 の置き換えに失敗したら戻す
    old: Option<Vec<u8>>,
    /// チャプターの数(ログ用)
    count: usize,
}

/// output.chapters.txt の新しい内容を出力フォルダの一時ファイルに書き、今の内容を控える。
fn stage_chapters_txt(dir: &Path, text: &str, count: usize) -> Result<ChaptersCommit, String> {
    let out = dir.join("output.chapters.txt");
    let tmp = dir.join("output.chapters.txt.tmp");
    let old = match std::fs::read(&out) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{} を読めません: {e}", out.display())),
    };
    std::fs::write(&tmp, text).map_err(|e| format!("{} を書けません: {e}", tmp.display()))?;
    Ok(ChaptersCommit {
        tmp,
        out,
        old,
        count,
    })
}

/// 成功の記録を先に書き、ログに書けていることを確かめてから output.mp4 へ置き換える。
/// 置き換えの後には失敗しうる処理を何も置かない(置き換え後に失敗扱いにならない)。
/// `chapters` があれば、mp4 の直前に output.chapters.txt を置き換える。mp4 の置き換えに失敗したら、
/// output.chapters.txt を元の内容に戻す(元が無ければ消す)。
fn commit_output(
    log: &mut ProcLog,
    tmp: &Path,
    out: &Path,
    chapters: Option<&ChaptersCommit>,
    success_msg: &str,
) -> Result<RenderEnd, String> {
    log.info(success_msg);
    if let Some(c) = chapters {
        log.info(format!(
            "チャプター {} 個を output.mp4 に埋め込み、output.chapters.txt を書き出しました",
            c.count
        ));
    }
    let discard_tmp = || {
        if let Some(c) = chapters {
            let _ = std::fs::remove_file(&c.tmp);
        }
    };
    if let Err(e) = log.check() {
        discard_tmp();
        return Err(format!("{e:#}"));
    }
    if let Some(c) = chapters {
        if let Err(e) = std::fs::rename(&c.tmp, &c.out) {
            discard_tmp();
            return Err(format!(
                "output.chapters.txt に置き換えられません: {}: {e}",
                c.out.display()
            ));
        }
    }
    if let Err(e) = std::fs::rename(tmp, out) {
        let mut msg = format!("output.mp4 に置き換えられません: {}: {e}", out.display());
        if let Some(c) = chapters {
            let restored = match &c.old {
                Some(b) => std::fs::write(&c.out, b),
                None => std::fs::remove_file(&c.out),
            };
            if let Err(e2) = restored {
                msg.push_str(&format!(
                    "\noutput.chapters.txt を元に戻せませんでした(新しい内容のままです): {}: {e2}",
                    c.out.display()
                ));
            }
        }
        return Err(msg);
    }
    // チャプターが無い新しい動画の隣に、古いタイムスタンプを残さない。失敗しても render は成功のまま
    if chapters.is_none() {
        if let Some(dir) = out.parent() {
            let old_txt = dir.join("output.chapters.txt");
            if old_txt.is_file() {
                let _ = std::fs::rename(&old_txt, dir.join("output.chapters.stale.txt"));
            }
        }
    }
    Ok(RenderEnd::Written)
}

/// ffmpeg を `jobs` 個まで並列に起動する。失敗が出たら新しい起動をやめる。
/// 戻り値は引数と同じ並びで、起動しなかったものは None。
fn run_parallel(
    ffmpeg: &str,
    seg: &Path,
    commands: &[Vec<String>],
    jobs: usize,
) -> Vec<Option<Result<Duration, String>>> {
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let results: Mutex<Vec<Option<Result<Duration, String>>>> =
        Mutex::new(vec![None; commands.len()]);
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, commands.len().max(1)) {
            s.spawn(|| loop {
                if failed.load(Ordering::SeqCst) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= commands.len() {
                    break;
                }
                let t = Instant::now();
                let r = run_checked(ffmpeg, &commands[i], seg).map(|_| t.elapsed());
                if r.is_err() {
                    failed.store(true, Ordering::SeqCst);
                }
                results.lock().unwrap()[i] = Some(r);
            });
        }
    });
    results.into_inner().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use s2v_core::transition::Transition;
    use s2v_render::scene::place_items;
    use s2v_render::ItemKind;
    use s2v_video::frames::Interval;

    fn plan(cut: &str, sets: &[(i64, &[&str])]) -> CutPlan {
        CutPlan {
            cut_id: cut.into(),
            start_frame: 0,
            frames: 100,
            intervals: sets
                .iter()
                .map(|(r, ids)| Interval {
                    rel_start: *r,
                    items: ids.iter().map(|s| s.to_string()).collect(),
                })
                .collect(),
        }
    }

    #[test]
    fn distinct_overlay_sets_are_written_once() {
        let plans = vec![
            plan(
                "S01-C01",
                &[(0, &[]), (10, &["A"]), (20, &[]), (30, &["A"])],
            ),
            plan("S01-C02", &[(0, &["A"]), (5, &["A", "B"])]),
        ];
        let (files, per_cut) = assign_overlay_files(&plans);
        assert_eq!(files.len(), 3, "{files:?}"); // 空・{A}・{A,B}
        assert_eq!(files[&Vec::<String>::new()], "ov_empty.png");
        assert_eq!(files[&vec!["A".to_string()]], "ov_0001.png");
        assert_eq!(
            files[&vec!["A".to_string(), "B".to_string()]],
            "ov_0002.png"
        );
        let names: Vec<&str> = per_cut[0].iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(
            names,
            vec!["ov_empty.png", "ov_0001.png", "ov_empty.png", "ov_0001.png"]
        );
        assert_eq!(per_cut[1][1], (5, "ov_0002.png".to_string()));
    }

    #[test]
    fn write_overlays_passes_the_clipped_set_to_drawing() {
        let face = FontFace::load(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../s2v-render/tests/fonts/test-vrt2.ttf"),
            0,
        )
        .unwrap();
        let cfg = RenderConfig {
            width: 320,
            height: 180,
            note_padding: 20,
            ..RenderConfig::default()
        };
        let items = vec![Item {
            id: "S01-N01".into(),
            kind: ItemKind::Note,
            text: "一二三四五".into(),
            start_ms: 0,
            end_ms: 1000,
            order: 0,
            speaker: None,
            style: None,
        }];
        // 文字が収まらない小さな枠
        let placed: BTreeMap<String, Placed> = [(
            "S01-N01".to_string(),
            Placed {
                kind: ItemKind::Note,
                x: 100,
                y: 50,
                w: 60,
                h: 60,
                tail: None,
                start_offset_ms: 0,
                end_offset_ms: 0,
            },
        )]
        .into();
        let files: BTreeMap<Vec<String>, String> =
            [(vec!["S01-N01".to_string()], "ov_0001.png".to_string())].into();

        // 切り詰めた印が無い項目は、収まらなければ失敗
        let d = tempfile::tempdir().unwrap();
        let e = write_overlays(
            d.path(),
            &files,
            &items,
            &placed,
            &BTreeSet::new(),
            &cfg,
            &face,
        )
        .unwrap_err();
        assert!(e.contains("S01-N01") && e.contains("収まりません"), "{e}");
        assert!(!d.path().join("ov_0001.png").exists());

        // 印がある項目は PNG が書かれ、枠(100..160, 50..110)の外は透明のまま
        let clipped: BTreeSet<String> = ["S01-N01".to_string()].into();
        write_overlays(d.path(), &files, &items, &placed, &clipped, &cfg, &face).unwrap();
        let pm = tiny_skia::Pixmap::load_png(d.path().join("ov_0001.png")).unwrap();
        assert_eq!((pm.width(), pm.height()), (320, 180));
        let mut inside = 0;
        for y in 0..180u32 {
            for x in 0..320u32 {
                let a = pm.pixel(x, y).unwrap().alpha();
                if (100..160).contains(&x) && (50..110).contains(&y) {
                    inside += u32::from(a > 0);
                } else {
                    assert_eq!(a, 0, "枠の外に描かれています: ({x}, {y})");
                }
            }
        }
        assert!(inside > 0);
    }

    #[test]
    fn manual_item_too_big_for_the_screen_is_clipped_inside_it() {
        let face = FontFace::load(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../s2v-render/tests/fonts/test-vrt2.ttf"),
            0,
        )
        .unwrap();
        let cfg = RenderConfig {
            width: 320,
            height: 180,
            ..RenderConfig::default()
        };
        let items = vec![Item {
            id: "S01-L001".into(),
            kind: ItemKind::Bubble,
            text: "あ".repeat(500),
            start_ms: 0,
            end_ms: 1000,
            order: 0,
            speaker: None,
            style: None,
        }];
        let manual: BTreeMap<String, Placed> = [(
            "S01-L001".to_string(),
            Placed {
                kind: ItemKind::Bubble,
                x: 200,
                y: 100,
                w: 60,
                h: 60,
                tail: None,
                start_offset_ms: 0,
                end_offset_ms: 0,
            },
        )]
        .into();
        let mut w = Vec::new();
        let Placement {
            placed, clipped, ..
        } = place_items(&items, &manual, &cfg, &face, &mut w);
        let p = &placed["S01-L001"];
        assert!(p.x >= 0 && p.y >= 0, "{p:?}");
        assert!(p.x as u32 + p.w <= 320 && p.y as u32 + p.h <= 180, "{p:?}");
        assert!(clipped.contains("S01-L001"), "{clipped:?}");
        assert!(w.iter().any(|m| m.contains("画面")), "{w:?}");

        let files: BTreeMap<Vec<String>, String> =
            [(vec!["S01-L001".to_string()], "ov_0001.png".to_string())].into();
        let d = tempfile::tempdir().unwrap();
        write_overlays(d.path(), &files, &items, &placed, &clipped, &cfg, &face).unwrap();
        assert!(d.path().join("ov_0001.png").exists());
    }

    struct FailingWriter;
    impl std::io::Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("書き込み失敗"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn commit_output_does_not_replace_when_the_log_cannot_be_written() {
        let d = tempfile::tempdir().unwrap();
        let (tmp, out) = (d.path().join("t.mp4"), d.path().join("output.mp4"));
        std::fs::write(&tmp, "new").unwrap();
        std::fs::write(&out, "old").unwrap();
        let mut log = ProcLog::from_writer(Box::new(FailingWriter));
        let e = commit_output(&mut log, &tmp, &out, None, "ok").unwrap_err();
        assert!(e.contains("Process.log"), "{e}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "old");
        assert!(tmp.exists());
    }

    #[test]
    fn commit_output_replaces_and_reports_rename_failure() {
        let d = tempfile::tempdir().unwrap();
        let (tmp, out) = (d.path().join("t.mp4"), d.path().join("output.mp4"));
        std::fs::write(&tmp, "new").unwrap();
        std::fs::write(&out, "old").unwrap();
        let mut log = ProcLog::from_writer(Box::new(Vec::<u8>::new()));
        commit_output(&mut log, &tmp, &out, None, "ok").unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "new");
        // 置き換え元が無ければ Err
        let e = commit_output(&mut log, &tmp, &out, None, "ok").unwrap_err();
        assert!(e.contains("置き換えられません"), "{e}");
    }

    /// 出力フォルダ d に output.mp4("old")と一時の mp4("new")を置き、
    /// output.chapters.txt を `old_txt`(None なら置かない)にして、新しいチャプターの一時ファイルを用意する。
    fn chapter_fixture(
        d: &Path,
        old_txt: Option<&str>,
    ) -> (PathBuf, PathBuf, PathBuf, ChaptersCommit) {
        let (tmp, out) = (d.join("t.mp4"), d.join("output.mp4"));
        std::fs::write(&tmp, "new").unwrap();
        std::fs::write(&out, "old").unwrap();
        let txt = d.join("output.chapters.txt");
        if let Some(t) = old_txt {
            std::fs::write(&txt, t).unwrap();
        }
        let c = stage_chapters_txt(d, "0:00 新\n", 1).unwrap();
        (tmp, out, txt, c)
    }

    #[test]
    fn stage_chapters_txt_writes_a_temp_file_and_keeps_the_old_content() {
        let d = tempfile::tempdir().unwrap();
        let (_, _, txt, c) = chapter_fixture(d.path(), Some("0:00 旧\n"));
        assert_eq!(c.tmp, d.path().join("output.chapters.txt.tmp"));
        assert_eq!(c.out, txt);
        assert_eq!(std::fs::read_to_string(&c.tmp).unwrap(), "0:00 新\n");
        assert_eq!(c.old.as_deref(), Some("0:00 旧\n".as_bytes()));
        assert_eq!(std::fs::read_to_string(&txt).unwrap(), "0:00 旧\n");
        let d2 = tempfile::tempdir().unwrap();
        let (_, _, _, c2) = chapter_fixture(d2.path(), None);
        assert_eq!(c2.old, None);
    }

    #[test]
    fn commit_output_replaces_the_chapters_txt_with_the_mp4() {
        let d = tempfile::tempdir().unwrap();
        let (tmp, out, txt, c) = chapter_fixture(d.path(), Some("0:00 旧\n"));
        let buf = std::sync::Arc::new(Mutex::new(Vec::<u8>::new()));
        let mut log = ProcLog::from_writer(Box::new(SharedWriter(buf.clone())));
        commit_output(&mut log, &tmp, &out, Some(&c), "ok").unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&txt).unwrap(), "0:00 新\n");
        assert!(!c.tmp.exists());
        let text = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
        assert!(
            text.contains("チャプター 1 個") && text.contains("output.chapters.txt"),
            "{text}"
        );
    }

    #[test]
    fn commit_output_keeps_both_when_the_log_cannot_be_written() {
        let d = tempfile::tempdir().unwrap();
        let (tmp, out, txt, c) = chapter_fixture(d.path(), Some("0:00 旧\n"));
        let mut log = ProcLog::from_writer(Box::new(FailingWriter));
        commit_output(&mut log, &tmp, &out, Some(&c), "ok").unwrap_err();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&txt).unwrap(), "0:00 旧\n");
    }

    #[test]
    fn commit_output_restores_the_chapters_txt_when_the_mp4_cannot_be_replaced() {
        // 置き換え元の mp4 が無い → mp4 の置き換えに失敗。txt は元の内容に戻す
        let d = tempfile::tempdir().unwrap();
        let (tmp, out, txt, c) = chapter_fixture(d.path(), Some("0:00 旧\n"));
        std::fs::remove_file(&tmp).unwrap();
        let mut log = ProcLog::from_writer(Box::new(Vec::<u8>::new()));
        let e = commit_output(&mut log, &tmp, &out, Some(&c), "ok").unwrap_err();
        assert!(e.contains("置き換えられません"), "{e}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&txt).unwrap(), "0:00 旧\n");
        // 元の txt が無かったなら、書いた txt を消す
        let d = tempfile::tempdir().unwrap();
        let (tmp, out, txt, c) = chapter_fixture(d.path(), None);
        std::fs::remove_file(&tmp).unwrap();
        commit_output(&mut log, &tmp, &out, Some(&c), "ok").unwrap_err();
        assert!(!txt.exists());
    }

    struct SharedWriter(std::sync::Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for SharedWriter {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn refused_is_warnings_only_when_the_log_was_written() {
        let ok = ProcLog::from_writer(Box::new(Vec::<u8>::new()));
        assert_eq!(refused_outcome(&ok), Outcome::Warnings);
        let mut bad = ProcLog::from_writer(Box::new(FailingWriter));
        bad.warn("x");
        assert_eq!(refused_outcome(&bad), Outcome::Failed);
    }

    #[test]
    fn subtitle_issue_messages() {
        let issue = |speaker: Option<&str>, problem| SubtitleIssue {
            id: "S01-L009".into(),
            speaker: speaker.map(String::from),
            text: "本文".into(),
            problem,
        };
        let m = subtitle_issue_message(&issue(None, SubtitleProblem::Overflow));
        assert_eq!(
            m,
            "S01-L009: 字幕が画面に収まりません(同時に出る字幕が多いか、字幕が高すぎます)"
        );
        let m = subtitle_issue_message(&issue(
            Some("田中"),
            SubtitleProblem::TooManyLines { lines: 5 },
        ));
        assert_eq!(
            m,
            "S01-L009 田中: 台詞が四行以上(5 行)です。台詞を分割して台本を作り直してください: 本文"
        );
        let m = subtitle_issue_message(&issue(None, SubtitleProblem::TooManyLines { lines: 4 }));
        assert!(m.starts_with("S01-L009: 台詞が四行以上(4 行)"), "{m}");
    }

    fn timeline_with(cuts: &[(&str, Option<serde_json::Value>)]) -> Timeline {
        let cuts: Vec<serde_json::Value> = cuts
            .iter()
            .enumerate()
            .map(|(i, (id, tr))| {
                let mut c = serde_json::json!({
                    "id": id, "start_ms": i * 1000, "end_ms": (i + 1) * 1000, "visual": null
                });
                if let Some(t) = tr {
                    c["transition"] = t.clone();
                }
                c
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "schema_version": 3, "script": "a.txt", "script_sha256": "", "audio_sha256": "",
            "sample_rate": 48000, "duration_ms": cuts.len() * 1000,
            "normalize": {"target_lufs": -16.0}, "cast": [],
            "scenes": [{
                "id": "S01", "name": null, "index": 0, "silent": false,
                "start_ms": 0, "end_ms": cuts.len() * 1000, "cuts": cuts, "notes": []
            }],
            "takes": [], "lines": [], "events": []
        }))
        .unwrap()
    }

    fn params(
        effect: &str,
        color: Option<[u8; 3]>,
        size: Option<u32>,
        ms: i64,
    ) -> TransitionParams {
        TransitionParams {
            effect: effect.into(),
            size,
            color,
            duration_ms: ms,
        }
    }

    fn fade_default(ms: i64) -> Option<TransitionSpec> {
        Some(TransitionSpec::Effect(Transition {
            effect: "fade".into(),
            size: None,
            color: None,
            duration_ms: ms,
        }))
    }

    #[test]
    fn resolve_specs_prefers_the_script_and_cut_cancels_the_default() {
        let tl = timeline_with(&[
            (
                "S01-C01",
                Some(serde_json::json!({"effect": "wipeleft", "duration_ms": 300})),
            ),
            ("S01-C02", None),
            (
                "S01-C03",
                Some(serde_json::json!({
                    "effect": "pixelize", "size": 24, "color": "#ff0010", "duration_ms": 600
                })),
            ),
            ("S01-C04", Some(serde_json::json!({"effect": "cut"}))),
        ]);
        let plans: Vec<CutPlan> = ["S01-C01", "S01-C02", "S01-C03", "S01-C04"]
            .iter()
            .map(|id| plan(id, &[(0, &[])]))
            .collect();
        // 既定なし: 台本の指定だけ。plans[0] は常に None
        assert_eq!(
            resolve_specs(&plans, &tl, &None),
            vec![
                None,
                None,
                Some(params("pixelize", Some([255, 0, 16]), Some(24), 600)),
                None
            ]
        );
        // 既定あり: 指定の無い C02 だけに既定が効き、C04 の cut は既定を打ち消す
        assert_eq!(
            resolve_specs(&plans, &tl, &fade_default(500)),
            vec![
                None,
                Some(params("fade", None, None, 500)),
                Some(params("pixelize", Some([255, 0, 16]), Some(24), 600)),
                None
            ]
        );
        // 既定が cut なら、指定の無い境界はハードカット
        assert_eq!(
            resolve_specs(&plans, &tl, &Some(TransitionSpec::Cut))[1],
            None
        );
    }

    #[test]
    fn resolve_specs_ignores_cuts_dropped_by_plan_cuts() {
        // C02(長さ 0 で plan_cuts が落とした)の指定は使われない
        let tl = timeline_with(&[
            ("S01-C01", None),
            (
                "S01-C02",
                Some(serde_json::json!({"effect": "fade", "duration_ms": 1000})),
            ),
            (
                "S01-C03",
                Some(serde_json::json!({"effect": "dissolve", "duration_ms": 500})),
            ),
        ]);
        let plans = vec![plan("S01-C01", &[(0, &[])]), plan("S01-C03", &[(0, &[])])];
        assert_eq!(
            resolve_specs(&plans, &tl, &None),
            vec![None, Some(params("dissolve", None, None, 500))]
        );
        // 最初のカットが落ちても、plans[0] は None
        let plans = vec![plan("S01-C02", &[(0, &[])]), plan("S01-C03", &[(0, &[])])];
        assert_eq!(resolve_specs(&plans, &tl, &fade_default(500))[0], None);
        assert!(resolve_specs(&[], &tl, &fade_default(500)).is_empty());
    }

    #[test]
    fn dropped_cuts_with_a_script_transition_are_warned() {
        let tl = timeline_with(&[
            (
                "S01-C01",
                Some(serde_json::json!({"effect": "fade", "duration_ms": 300})),
            ),
            (
                "S01-C02",
                Some(serde_json::json!({"effect": "fade", "duration_ms": 1000})),
            ),
            ("S01-C03", Some(serde_json::json!({"effect": "cut"}))),
            (
                "S01-C04",
                Some(serde_json::json!({"effect": "dissolve", "duration_ms": 500})),
            ),
            ("S01-C05", None),
        ]);
        // C01(最初)・C02・C03 が 0 コマで落ちた。C04 が先頭になる
        let plans = vec![plan("S01-C04", &[(0, &[])]), plan("S01-C05", &[(0, &[])])];
        let w = dropped_transition_warnings(&plans, &tl);
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(
            w[0].contains("S01-C01") && w[0].contains("無視"),
            "{}",
            w[0]
        );
        assert!(
            w[1].contains("S01-C02") && w[1].contains("無視"),
            "{}",
            w[1]
        );
        // 先頭になった C04 の指定も、入る元が無いので無視される
        assert!(
            w[2].contains("S01-C04") && w[2].contains("無視"),
            "{}",
            w[2]
        );
        // 落ちたカットが無く、先頭が台本の最初のカットなら警告なし
        let plans: Vec<CutPlan> = ["S01-C01", "S01-C02", "S01-C03", "S01-C04", "S01-C05"]
            .iter()
            .map(|id| plan(id, &[(0, &[])]))
            .collect();
        assert!(dropped_transition_warnings(&plans, &tl).is_empty());
    }

    #[test]
    fn check_effects_reports_unknown_effects_in_japanese() {
        let available: BTreeSet<String> = ["fade", "wipeleft", "pixelize"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let ok = vec![
            None,
            Some(params("fade", None, None, 500)),
            Some(params("pixelize", None, Some(24), 500)),
        ];
        assert_eq!(check_effects(&available, &ok), Ok(()));
        assert_eq!(check_effects(&available, &[]), Ok(()));
        let bad = vec![
            None,
            Some(params("zoomin", None, None, 500)),
            Some(params("fade", None, None, 500)),
            Some(params("zoomin", None, None, 500)),
        ];
        let e = check_effects(&available, &bad).unwrap_err();
        assert!(e.contains("zoomin") && e.contains("ffmpeg"), "{e}");
        assert_eq!(e.matches("zoomin").count(), 1, "{e}");
        // 一覧が空(ffmpeg が xfade を持たない)なら、どの効果も使えない
        let e = check_effects(&BTreeSet::new(), &ok).unwrap_err();
        assert!(e.contains("fade") && e.contains("pixelize"), "{e}");
    }

    #[test]
    fn threads_split_cores_by_jobs() {
        assert_eq!(threads_for(8, 1), 8);
        assert_eq!(threads_for(8, 3), 2);
        assert_eq!(threads_for(2, 4), 1);
        assert_eq!(threads_for(1, 64), 1);
    }
}
