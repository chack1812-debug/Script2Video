//! `render` コマンドの結合テスト。実際の ffmpeg・ffprobe を使う。
//! ffmpeg が無い環境ではテストは失敗する。飛ばすのは `S2V_SKIP_FFMPEG_TESTS=1` のときだけ。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use s2v_cli::{run_build, run_render, BuildArgs, Outcome, RenderArgs};
use s2v_export::wavio::read_stereo_48k;
use s2v_video::audio_check::{best_lag, decode_args, f32le};
use s2v_video::frames::{frame, total_frames};

const W: usize = 320;
const H: usize = 180;

fn skip() -> bool {
    std::env::var("S2V_SKIP_FFMPEG_TESTS").as_deref() == Ok("1")
}

const HEADER: &str = "@scene 居間\n@pause\nsentence 500\ncast 300\nparagraph 1000\n@cast\nA:田中,pan=-30\n\n@script\n";

/// 台詞 1 つ + ト書き 1 つの、画像のカット 1 つの台本。
const SIMPLE: &str =
    "#paragraph[S01] 朝\n#visual (image) 朝の居間。\n#note[N01] 翌朝、港。\n[S01-L001] A:おはよう。\n";

/// 台詞 2 つ(1110ms と 1410ms から)。ト書きなし。
const TWO_LINES: &str = "#paragraph[S01] 朝\n#visual (image) 朝の居間。\n[S01-L001] A:おはよう。\n[S01-L002] A:おはよう。\n";

enum Asset {
    /// 単色の PNG
    Png([u8; 3]),
    /// 任意の方法で作る(出力先のパスを受け取る)
    Make(Box<dyn Fn(&Path)>),
}

struct Project {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    script: PathBuf,
    config: PathBuf,
}

impl Project {
    fn seg(&self) -> PathBuf {
        self.dir.join("work").join("render").join("seg")
    }
    fn output(&self) -> PathBuf {
        self.dir.join("output.mp4")
    }
    fn log(&self) -> String {
        fs::read_to_string(self.dir.join("Process.log")).unwrap_or_default()
    }
    fn render(&self) -> Outcome {
        run_render(&RenderArgs {
            script: self.script.clone(),
            config: Some(self.config.clone()),
        })
    }
    /// 成功(0 または 1)を確かめる。失敗なら Process.log を添えて落とす。
    fn render_ok(&self) -> Outcome {
        let o = self.render();
        assert!(
            o != Outcome::Failed,
            "render が失敗しました\n{}",
            self.log()
        );
        o
    }
    fn timeline(&self) -> s2v_timeline::Timeline {
        let text = fs::read_to_string(self.dir.join("timeline").join("timeline.json")).unwrap();
        s2v_timeline::load_str(&text).unwrap()
    }
    fn rewrite_config(&self, render_section: &str) {
        fs::write(&self.config, config_text(render_section)).unwrap();
    }
}

fn font_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("s2v-render/tests/fonts/test-vrt2.ttf")
}

/// 同梱の config.toml の `[render]` だけを差し替えた設定(他の節は同梱のまま)。
fn config_text(render_section: &str) -> String {
    let base = include_str!("../../../config.toml");
    let a = base.find("\n[render]").expect("[render] 節");
    let b = base.find("\n[prompts]").expect("[prompts] 節");
    format!("{}\n[render]\n{render_section}\n{}", &base[..a], &base[b..])
}

fn base_render(fps: u32, extra: &str) -> String {
    format!(
        "width = {W}\nheight = {H}\nfps = {fps}\nfont_path = '{}'\nfont_size = 16.0\nbubble_padding = 6\nnote_padding = 4\nmargin = 8\nbubble_gap = 6\ntail_length = 12\npreset = \"ultrafast\"\ncrf = 10\n{extra}\n",
        font_path().display()
    )
}

/// 440Hz の収録(build_golden.rs の write_voice と同じ: 200ms 無音 + 1000ms + 300ms 無音)。
fn write_voice(path: &Path) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..72_000usize {
        let v = if (9_600..57_600).contains(&i) {
            0.1 * (2.0 * std::f64::consts::PI * 440.0 * (i - 9_600) as f64 / 48_000.0).sin()
        } else {
            0.0
        };
        w.write_sample((v * 32_767.0).round() as i16).unwrap();
    }
    w.finalize().unwrap();
}

fn solid_png(rgb: [u8; 3]) -> Vec<u8> {
    let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
    pm.encode_png().unwrap()
}

/// 台本を書き、収録を置き、素材を置き、build を通して timeline と full_dialogue.wav を作る。
fn project(body: &str, assets: &[(&str, Asset)], fps: u32, extra: &str) -> Project {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("台本 テスト");
    let voices = dir.join("voices");
    let tracks = dir.join("tracks");
    fs::create_dir_all(&voices).unwrap();
    fs::create_dir_all(&tracks).unwrap();
    let script = dir.join("第1話.txt");
    fs::write(&script, format!("{HEADER}{body}")).unwrap();
    for line in body.lines() {
        if let Some(rest) = line.strip_prefix('[') {
            if let Some((id, _)) = rest.split_once(']') {
                write_voice(&voices.join(format!("{}.wav", id.replace('-', "_"))));
            }
        }
    }
    for (name, asset) in assets {
        let path = tracks.join(name);
        match asset {
            Asset::Png(rgb) => fs::write(&path, solid_png(*rgb)).unwrap(),
            Asset::Make(f) => f(&path),
        }
    }
    let config = dir.join("config.toml");
    fs::write(&config, config_text(&base_render(fps, extra))).unwrap();
    let o = run_build(&BuildArgs {
        script: script.clone(),
        voice_dir: None,
        config: Some(config.clone()),
        no_cache: false,
    });
    assert!(o != Outcome::Failed, "build が失敗しました");
    Project {
        _tmp: tmp,
        dir,
        script,
        config,
    }
}

/// ffmpeg を引数の配列で起動する。起動できない・失敗したときは落とす。
fn ffmpeg(cwd: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-n", "-v", "error"])
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("ffmpeg を起動できません(PATH に ffmpeg が必要です。飛ばすなら S2V_SKIP_FFMPEG_TESTS=1)");
    assert!(
        out.status.success(),
        "ffmpeg {args:?} が失敗しました: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn ffprobe_json(cwd: &Path, args: &[&str]) -> serde_json::Value {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-of", "json"])
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("ffprobe を起動できません");
    assert!(
        out.status.success(),
        "ffprobe {args:?} が失敗しました: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn streams(mp4: &Path) -> Vec<serde_json::Value> {
    let v = ffprobe_json(
        mp4.parent().unwrap(),
        &["-show_streams", mp4.file_name().unwrap().to_str().unwrap()],
    );
    v["streams"].as_array().unwrap().clone()
}

/// コマ n を rgb24 で取り出す。出力のタグ(bt709・tv)で明示的に変換する。
fn frame_rgb(mp4: &Path, n: i64) -> Vec<u8> {
    let vf = format!("select=eq(n\\,{n}),scale=in_color_matrix=bt709:in_range=tv");
    let buf = ffmpeg(
        mp4.parent().unwrap(),
        &[
            "-i",
            mp4.file_name().unwrap().to_str().unwrap(),
            "-vf",
            &vf,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ],
    );
    assert_eq!(buf.len(), W * H * 3, "コマ {n} を取り出せません");
    buf
}

fn px(buf: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * W + x) * 3;
    [buf[i], buf[i + 1], buf[i + 2]]
}

fn count_near(buf: &[u8], target: [u8; 3], tol: i32) -> usize {
    buf.as_chunks::<3>()
        .0
        .iter()
        .filter(|p| (0..3).all(|c| (i32::from(p[c]) - i32::from(target[c])).abs() <= tol))
        .count()
}

fn count_red(buf: &[u8]) -> usize {
    buf.as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p[0] >= 220 && p[1] < 40 && p[2] < 40)
        .count()
}

const RED: [u8; 3] = [230, 20, 20];

/// コマ k の左半分が灰色 k*4 の PNG を 60 枚並べた動画(ほぼ可逆)。
fn make_gray_video(out: &Path) {
    let work = tempfile::tempdir().unwrap();
    for k in 0..60u8 {
        let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 255));
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(k * 4, k * 4, k * 4, 255);
        paint.anti_alias = false;
        let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, (W / 2) as f32, H as f32).unwrap();
        pm.fill_rect(rect, &paint, tiny_skia::Transform::identity(), None);
        pm.save_png(work.path().join(format!("f_{k:03}.png")))
            .unwrap();
    }
    ffmpeg(
        work.path(),
        &[
            "-framerate",
            "30",
            "-i",
            "f_%03d.png",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv420p",
            "clip.mp4",
        ],
    );
    fs::copy(work.path().join("clip.mp4"), out).unwrap();
}

/// 単色の動画(2 秒)。`vf` と `tags` で色の扱いを指定する。
fn make_color_video(out: &Path, rgb: [u8; 3], vf: &str, tags: &[&str]) {
    let work = tempfile::tempdir().unwrap();
    fs::write(work.path().join("c.png"), solid_png(rgb)).unwrap();
    let mut args = vec![
        "-loop",
        "1",
        "-framerate",
        "30",
        "-i",
        "c.png",
        "-frames:v",
        "60",
        "-vf",
        vf,
        "-c:v",
        "libx264",
        "-qp",
        "0",
    ];
    args.extend_from_slice(tags);
    args.push("clip.mp4");
    ffmpeg(work.path(), &args);
    fs::copy(work.path().join("clip.mp4"), out).unwrap();
}

fn video_asset(f: impl Fn(&Path) + 'static) -> Asset {
    Asset::Make(Box::new(f))
}

#[test]
fn renders_image_cut_with_bubble_and_passes_output_checks() {
    if skip() {
        return;
    }
    let p = project(SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
    p.render_ok();
    assert!(p.output().is_file());
    let s = streams(&p.output());
    let v = s.iter().find(|s| s["codec_type"] == "video").unwrap();
    let a = s.iter().find(|s| s["codec_type"] == "audio").unwrap();
    assert_eq!(
        (v["width"].as_u64(), v["height"].as_u64()),
        (Some(320), Some(180))
    );
    assert_eq!(v["r_frame_rate"], "30/1");
    assert_eq!(a["codec_name"], "aac");
    // 台詞の表示中のコマ
    let tl = p.timeline();
    let l = &tl.lines[0];
    let n = (frame(l.start_ms, 30) + frame(l.end_ms, 30)) / 2;
    let buf = frame_rgb(&p.output(), n);
    assert!(
        count_near(&buf, [255, 255, 255], 3) > 100,
        "吹き出しの白がありません"
    );
    assert!(count_red(&buf) > 100, "背景の赤がありません");
    assert!(
        p.log().contains("output.mp4 を書き出しました"),
        "{}",
        p.log()
    );
}

fn boundary_frame_check(fps: u32) {
    let p = project(TWO_LINES, &[("S01.png", Asset::Png(RED))], fps, "");
    p.render_ok();
    let tl = p.timeline();
    let start = frame(tl.lines[1].start_ms, fps);
    let at = frame_rgb(&p.output(), start);
    let before = frame_rgb(&p.output(), start - 1);
    assert!(
        count_near(&at, [255, 255, 255], 3) > 100,
        "fps {fps}: コマ {start} に吹き出しの白がありません"
    );
    assert_eq!(
        count_near(&before, [255, 255, 255], 30),
        0,
        "fps {fps}: コマ {} に吹き出しの白があります",
        start - 1
    );
    assert!(count_red(&before) > 1000, "背景の赤だけのはず");
}

#[test]
fn overlay_switches_exactly_at_the_boundary_frame() {
    if skip() {
        return;
    }
    boundary_frame_check(30);
    boundary_frame_check(60);
}

fn half_grid_check(fps: u32) {
    let p = project(TWO_LINES, &[("S01.png", Asset::Png(RED))], fps, "");
    p.render_ok();
    let tl = p.timeline();
    let n = total_frames(tl.duration_ms, fps);
    // 区間の始まり: 0、各台詞の始め・終わり
    let mut bounds: Vec<i64> = vec![0];
    for l in &tl.lines {
        for f in [frame(l.start_ms, fps), frame(l.end_ms, fps)] {
            if f > 0 && f < n && !bounds.contains(&f) {
                bounds.push(f);
            }
        }
    }
    bounds.sort();
    let mut want: Vec<i64> = bounds
        .iter()
        .map(|&r| if r == 0 { 0 } else { 2 * r - 1 })
        .collect();
    want.push(2 * n);
    let v = ffprobe_json(
        &p.seg(),
        &[
            "-show_streams",
            "-show_packets",
            "-select_streams",
            "v",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            "ovl_0001.txt",
        ],
    );
    let tb = format!("1/{}", 2 * fps);
    assert_eq!(v["streams"][0]["time_base"], tb.as_str(), "fps {fps}");
    let got: Vec<i64> = v["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["pts"].as_i64().unwrap())
        .collect();
    assert_eq!(got, want, "fps {fps}");
}

#[test]
fn overlay_list_pts_are_on_the_half_frame_grid() {
    if skip() {
        return;
    }
    half_grid_check(30);
    half_grid_check(60);
}

const VIDEO_SCRIPT: &str = "#paragraph[S01] 朝\n#visual (video) 朝の居間。\n[S01-L001] A:おはよう。\n#pause 800\n[S01-L002] A:おはよう。\n#pause 1500\n";
const LOOP_SCRIPT: &str = "#paragraph[S01] 朝\n#visual (video loop) 朝の居間。\n[S01-L001] A:おはよう。\n#pause 800\n[S01-L002] A:おはよう。\n#pause 1500\n";

fn gray_at(buf: &[u8]) -> i32 {
    // 左下(吹き出しの無い場所)の灰色
    i32::from(px(buf, 8, 170)[0])
}

#[test]
fn video_asset_continues_across_intervals_and_freezes_or_loops() {
    if skip() {
        return;
    }
    let assets = [("S01.mp4", video_asset(make_gray_video))];
    // loop なし
    let p = project(VIDEO_SCRIPT, &assets, 30, "");
    p.render_ok();
    let n = total_frames(p.timeline().duration_ms, 30);
    assert!(n > 100, "カットが短すぎます: {n} コマ");
    for k in 0..n {
        let g = gray_at(&frame_rgb(&p.output(), k));
        let want = i32::from(k.min(59) as u8) * 4;
        assert!((g - want).abs() <= 3, "コマ {k}: 灰色 {g} (期待 {want} ±3)");
    }
    // 区間が分かれている(台詞が出入りする)
    let tl = p.timeline();
    assert!(frame(tl.lines[0].end_ms, 30) > 0 && frame(tl.lines[1].start_ms, 30) < n);

    // loop あり
    let p = project(LOOP_SCRIPT, &assets, 30, "");
    p.render_ok();
    let n = total_frames(p.timeline().duration_ms, 30);
    for k in 0..n {
        let g = gray_at(&frame_rgb(&p.output(), k));
        let want = i32::from((k % 60) as u8) * 4;
        assert!(
            (g - want).abs() <= 3,
            "loop のコマ {k}: 灰色 {g} (期待 {want} ±3)"
        );
    }
}

#[test]
fn colors_survive_within_tolerance() {
    if skip() {
        return;
    }
    let sample = [200, 100, 50];
    let bt709 = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p";
    let cases: Vec<(&str, Asset)> = vec![
        ("sRGB PNG", Asset::Png(sample)),
        (
            "BT.709",
            video_asset(move |o| {
                make_color_video(
                    o,
                    sample,
                    bt709,
                    &[
                        "-colorspace",
                        "bt709",
                        "-color_primaries",
                        "bt709",
                        "-color_trc",
                        "bt709",
                        "-color_range",
                        "tv",
                    ],
                )
            }),
        ),
        (
            "BT.601",
            video_asset(move |o| {
                make_color_video(
                    o,
                    sample,
                    "scale=out_color_matrix=bt601:out_range=tv,format=yuv420p",
                    &["-colorspace", "smpte170m", "-color_range", "tv"],
                )
            }),
        ),
        (
            "full レンジ",
            video_asset(move |o| {
                make_color_video(
                    o,
                    sample,
                    "scale=out_color_matrix=bt709:out_range=pc,format=yuv420p",
                    &["-colorspace", "bt709", "-color_range", "pc"],
                )
            }),
        ),
    ];
    for (label, asset) in cases {
        let name = if label == "sRGB PNG" {
            "S01.png"
        } else {
            "S01.mp4"
        };
        let body = if name.ends_with(".mp4") {
            SIMPLE.replace("(image)", "(video)")
        } else {
            SIMPLE.to_string()
        };
        let p = project(&body, &[(name, asset)], 30, "");
        p.render_ok();
        let l = &p.timeline().lines[0];
        let n = (frame(l.start_ms, 30) + frame(l.end_ms, 30)) / 2;
        let buf = frame_rgb(&p.output(), n);
        let got = px(&buf, 8, 170);
        // PNG は RGB→YUV の 1 回、動画は素材の作成と出力で 2 回、8 ビットの YUV 4:2:0 を通るので、
        // 動画の許容は 5(行列を取り違えると 10 以上ずれるので、取り違えは見つかる)
        let tol = if label == "sRGB PNG" { 3 } else { 5 };
        for c in 0..3 {
            assert!(
                (i32::from(got[c]) - i32::from(sample[c])).abs() <= tol,
                "{label}: {got:?} (期待 {sample:?} ±{tol})"
            );
        }
        // 吹き出しの白
        assert!(
            count_near(&buf, [255, 255, 255], 3) > 100,
            "{label}: 白が崩れています"
        );
        // 出力のタグ
        let s = streams(&p.output());
        let v = s.iter().find(|s| s["codec_type"] == "video").unwrap();
        assert_eq!(v["color_space"], "bt709", "{label}");
        assert_eq!(v["color_range"], "tv", "{label}");
        assert_eq!(v["color_primaries"], "bt709", "{label}");
        assert_eq!(v["color_transfer"], "bt709", "{label}");
    }
}

#[test]
fn hdr_or_bt2020_asset_is_rejected() {
    if skip() {
        return;
    }
    let asset = video_asset(|o| {
        make_color_video(
            o,
            [200, 100, 50],
            "format=yuv420p",
            &[
                "-colorspace",
                "bt2020nc",
                "-color_primaries",
                "bt2020",
                "-color_trc",
                "smpte2084",
                "-color_range",
                "tv",
            ],
        )
    });
    let p = project(
        &SIMPLE.replace("(image)", "(video)"),
        &[("S01.mp4", asset)],
        30,
        "",
    );
    assert_eq!(p.render(), Outcome::Failed);
    assert!(!p.output().exists());
    assert!(p.log().contains("対応していません"), "{}", p.log());
}

#[test]
fn audio_matches_full_dialogue() {
    if skip() {
        return;
    }
    let p = project(SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
    p.render_ok();
    // render の検査と同じ引数(decode_args)で、独立に復号する
    let out = Command::new("ffmpeg")
        .args(decode_args("output.mp4"))
        .current_dir(&p.dir)
        .output()
        .expect("ffmpeg を起動できません");
    assert!(out.status.success());
    let raw = out.stdout;
    let decoded = f32le(&raw);
    let reference: Vec<f32> = read_stereo_48k(&p.dir.join("full_dialogue.wav"))
        .unwrap()
        .iter()
        .map(|f| (f[0] + f[1]) / 2.0)
        .collect();
    let lag = best_lag(&reference, &decoded, 2048);
    assert!(lag.abs() <= 2, "ずれ {lag} サンプル");
    let diff = (decoded.len() as i64 - reference.len() as i64).abs();
    assert!(diff <= 1024, "長さの差 {diff} サンプル");
}

#[test]
fn failed_render_keeps_previous_output() {
    if skip() {
        return;
    }
    let p = project(SIMPLE, &[], 30, "");
    fs::write(p.output(), b"old").unwrap();
    assert_eq!(p.render(), Outcome::Failed);
    assert_eq!(fs::read(p.output()).unwrap(), b"old");
    assert!(p.log().contains("素材が足りません"), "{}", p.log());
}

#[test]
fn broken_bubbles_json_keeps_previous_output() {
    if skip() {
        return;
    }
    let p = project(SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
    fs::write(p.output(), b"old").unwrap();
    fs::write(p.dir.join("bubbles.json"), "{").unwrap();
    assert_eq!(p.render(), Outcome::Failed);
    assert_eq!(fs::read(p.output()).unwrap(), b"old");
    assert!(p.log().contains("bubbles.json"), "{}", p.log());
}

#[test]
fn missing_ffmpeg_is_failed_without_writing() {
    // ffmpeg を起動しない経路なので、S2V_SKIP_FFMPEG_TESTS でも実行する
    let p = project(SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
    p.rewrite_config(&base_render(30, "ffmpeg = \"存在しない-ffmpeg.exe\""));
    assert_eq!(p.render(), Outcome::Failed);
    assert!(!p.dir.join("work").join("render").exists());
    assert!(!p.output().exists());
    let log = p.log();
    assert!(
        log.contains("ffmpeg が見つかりません: 存在しない-ffmpeg.exe"),
        "{log}"
    );
}

#[test]
fn default_image_is_used_with_warning() {
    if skip() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let img = tmp.path().join("代わり.png");
    fs::write(&img, solid_png([20, 20, 230])).unwrap();
    let extra = format!("default_image = '{}'", img.display());
    let p = project(SIMPLE, &[], 30, &extra);
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert!(p.output().is_file());
    assert!(p.log().contains("default_image"), "{}", p.log());
    let l = &p.timeline().lines[0];
    let buf = frame_rgb(
        &p.output(),
        (frame(l.start_ms, 30) + frame(l.end_ms, 30)) / 2,
    );
    let got = px(&buf, 8, 170);
    assert!(got[2] > 200 && got[0] < 50, "青のはず: {got:?}");
}

#[test]
fn stale_build_is_rejected() {
    if skip() {
        return;
    }
    let p = project(SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
    fs::write(p.dir.join("full_dialogue.wav"), b"x").unwrap();
    assert_eq!(p.render(), Outcome::Failed);
    assert!(!p.output().exists());
    assert!(p.log().contains("別の build"), "{}", p.log());
}

#[test]
fn missing_glyph_is_warned_in_process_log() {
    if skip() {
        return;
    }
    let body = "#paragraph[S01] 朝\n#visual (image) 朝の居間。\n[S01-L001] A:龘おはよう。\n";
    let p = project(body, &[("S01.png", Asset::Png(RED))], 30, "");
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert!(p.output().is_file());
    let log = p.log();
    assert!(
        log.contains("S01-L001") && log.contains("フォントに無い文字") && log.contains('龘'),
        "{log}"
    );
}

#[test]
fn parallel_jobs_render_every_cut_in_order() {
    if skip() {
        return;
    }
    let body = "#paragraph[S01] 朝\n#visual (image) 朝。\n[S01-L001] A:おはよう。\n#paragraph[S02] 昼\n#visual (image) 昼。\n[S02-L001] A:おはよう。\n#paragraph[S03] 夜\n#visual (image) 夜。\n[S03-L001] A:おはよう。\n";
    let assets = [
        ("S01.png", Asset::Png([230, 20, 20])),
        ("S02.png", Asset::Png([20, 230, 20])),
        ("S03.png", Asset::Png([20, 20, 230])),
    ];
    let p = project(body, &assets, 30, "jobs = 2");
    p.render_ok();
    let tl = p.timeline();
    // 各カットの中ほどのコマの背景色が、台本の並びどおり(赤・緑・青)
    for (i, want) in [[230, 20, 20], [20, 230, 20], [20, 20, 230]]
        .iter()
        .enumerate()
    {
        let c = &tl.scenes[i].cuts[0];
        let n = (frame(c.start_ms, 30) + frame(c.end_ms, 30)) / 2;
        let got = px(&frame_rgb(&p.output(), n), 8, 170);
        for k in 0..3 {
            assert!(
                (i32::from(got[k]) - want[k]).abs() <= 4,
                "カット {i}: {got:?} (期待 {want:?})"
            );
        }
    }
    assert!(p.seg().join("cut_0003.mp4").is_file());
}

#[test]
fn overlong_auto_item_is_clipped_with_warning() {
    if skip() {
        return;
    }
    let long = "おはよう。".repeat(60);
    let body = format!("#paragraph[S01] 朝\n#visual (image) 朝。\n[S01-L001] A:{long}\n");
    let p = project(&body, &[("S01.png", Asset::Png(RED))], 30, "");
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert!(p.output().is_file());
    assert!(p.log().contains("画面に収まりません"), "{}", p.log());
    // 枠(画面いっぱいの白)が出ている
    let l = &p.timeline().lines[0];
    let buf = frame_rgb(
        &p.output(),
        (frame(l.start_ms, 30) + frame(l.end_ms, 30)) / 2,
    );
    assert!(count_near(&buf, [255, 255, 255], 3) > 1000);
}

const SUBTITLE: &str = "style = \"subtitle\"";

#[test]
fn subtitle_style_with_four_line_line_refuses_and_exits_1() {
    if skip() {
        return;
    }
    // 4 行になる長い台詞が 2 件
    let long = "あ".repeat(60);
    let body = format!(
        "#paragraph[S01] 朝\n#visual (image) 朝。\n[S01-L001] A:{long}\n[S01-L002] A:おはよう。\n#pause 2000\n[S01-L003] A:{long}\n"
    );
    let p = project(&body, &[("S01.png", Asset::Png(RED))], 30, SUBTITLE);
    fs::write(p.output(), b"old").unwrap();
    let mtime = fs::metadata(p.output()).unwrap().modified().unwrap();
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert_eq!(fs::read(p.output()).unwrap(), b"old");
    assert_eq!(fs::metadata(p.output()).unwrap().modified().unwrap(), mtime);
    assert!(!p.dir.join("work").join("render").exists());
    let log = p.log();
    for id in ["S01-L001", "S01-L003"] {
        let line = log
            .lines()
            .find(|l| l.contains(id) && l.contains("台詞が四行以上"))
            .unwrap_or_else(|| panic!("{id} の警告がありません\n{log}"));
        assert!(line.contains("A:"), "{line}");
        assert!(line.contains(&long), "{line}");
        assert!(line.contains("(4 行)") || line.contains("(5 行)"), "{line}");
    }
    assert!(!log.contains("S01-L002: 台詞が四行以上"), "{log}");
    assert!(
        log.contains("output.mp4 は作っていません(変更もしていません)"),
        "{log}"
    );
}

#[test]
fn subtitle_style_renders_with_three_line_line() {
    if skip() {
        return;
    }
    let p = project(SIMPLE, &[("S01.png", Asset::Png(RED))], 30, SUBTITLE);
    p.render_ok();
    assert!(p.output().is_file(), "{}", p.log());
    assert!(!p.log().contains("台詞が四行以上"), "{}", p.log());
}

/// 字幕の本文の 1 行に入る "あ" は 16 字(幅 320 - 余白 2*8 - 字幕の余白 2*20 = 264、文字 16)。
/// 3 行ちょうど(48 字)は出力でき、4 行になる最小(49 字)は止まる。
fn subtitle_boundary(chars: usize) -> Project {
    let t = "あ".repeat(chars);
    let body = format!(
        "#paragraph[S01] 朝
#visual (image) 朝。
[S01-L001] A:{t}
"
    );
    project(&body, &[("S01.png", Asset::Png(RED))], 30, SUBTITLE)
}

#[test]
fn subtitle_style_three_full_lines_render_and_four_lines_refuse() {
    if skip() {
        return;
    }
    let p = subtitle_boundary(48);
    p.render_ok();
    assert!(p.output().is_file(), "{}", p.log());
    assert!(!p.log().contains("台詞が四行以上"), "{}", p.log());

    let p = subtitle_boundary(49);
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert!(!p.output().exists());
    assert!(p.log().contains("(4 行)"), "{}", p.log());
}

/// 字幕の本文が 1 文字(font_size 16)に満たない字幕の余白(幅 320 - 余白 2*8 - 2*150 = 4)。
/// 設定は吹き出し(既定)のままなので、設定の検査(validate)は通る。
const NARROW_SUBTITLE_BODY: &str = "subtitle_padding = 150";

#[test]
fn bubble_config_with_subtitle_scene_checks_subtitle_body_width() {
    if skip() {
        return;
    }
    let assets = || {
        [
            ("S01.png", Asset::Png(RED)),
            ("S02.png", Asset::Png([20, 230, 20])),
        ]
    };
    // 字幕のシーンがある台本は、本文の幅が足りないので止まる
    let mixed = "#paragraph[S01] 朝 style=subtitle\n#visual (image) 朝。\n[S01-L001] A:おはよう。\n#paragraph[S02] 昼 style=bubble\n#visual (image) 昼。\n[S02-L001] A:おはよう。\n";
    let p = project(mixed, &assets(), 30, NARROW_SUBTITLE_BODY);
    assert_eq!(p.render(), Outcome::Failed, "{}", p.log());
    assert!(!p.output().exists());
    assert!(p.log().contains("render.subtitle_padding"), "{}", p.log());

    // 同じ設定でも、全シーンが吹き出しなら字幕の本文の幅は問わない
    let bubbles = "#paragraph[S01] 朝\n#visual (image) 朝。\n[S01-L001] A:おはよう。\n#paragraph[S02] 昼 style=bubble\n#visual (image) 昼。\n[S02-L001] A:おはよう。\n";
    let p = project(bubbles, &assets(), 30, NARROW_SUBTITLE_BODY);
    p.render_ok();
    assert!(p.output().is_file(), "{}", p.log());
    assert!(!p.log().contains("render.subtitle_padding"), "{}", p.log());
}

/// 画面の下端から数えて、字幕が入る帯(余白 40 + 3 行ぶん)に当たる領域の上端の y。
const SUBTITLE_TOP: usize = H - 100;

/// 領域 [y0, y1) の白(字幕の文字・吹き出しの塗り)の画素数。
fn white_in_rows(buf: &[u8], y0: usize, y1: usize) -> usize {
    count_near(&buf[y0 * W * 3..y1 * W * 3], [255, 255, 255], 3)
}

fn mid_frame(p: &Project, id: &str) -> Vec<u8> {
    let tl = p.timeline();
    let l = tl.lines.iter().find(|l| l.id == id).expect(id);
    frame_rgb(
        &p.output(),
        (frame(l.start_ms, 30) + frame(l.end_ms, 30)) / 2,
    )
}

#[test]
fn mixed_styles_render_one_video() {
    if skip() {
        return;
    }
    // config.toml の既定は吹き出し。S01 だけ字幕、S02 は吹き出し
    let body = "#paragraph[S01] 朝 style=subtitle\n#visual (image) 朝。\n[S01-L001] A:おはよう、今日もいい天気だね。\n#paragraph[S02] 昼 style=bubble\n#visual (image) 昼。\n[S02-L001] A:おはよう、今日もいい天気だね。\n";
    let assets = [("S01.png", Asset::Png(RED)), ("S02.png", Asset::Png(RED))];
    let p = project(body, &assets, 30, "");
    p.render_ok();
    assert!(p.output().is_file(), "{}", p.log());

    let sub = mid_frame(&p, "S01-L001");
    let bub = mid_frame(&p, "S02-L001");
    let (sub_bottom, sub_rest) = (
        white_in_rows(&sub, SUBTITLE_TOP, H),
        white_in_rows(&sub, 0, SUBTITLE_TOP),
    );
    let (bub_bottom, bub_rest) = (
        white_in_rows(&bub, SUBTITLE_TOP, H),
        white_in_rows(&bub, 0, SUBTITLE_TOP),
    );
    // 字幕のシーン: 最下段に白い文字があり、白い塗りの吹き出しは無い
    // (上の領域の白は発言者名のラベルの文字だけ。吹き出しの塗りは数千画素になる)
    assert!(sub_bottom > 30, "字幕の文字がありません: {sub_bottom}");
    assert!(
        sub_rest + sub_bottom < 1000,
        "字幕のシーンに吹き出しが出ています: bottom={sub_bottom} rest={sub_rest}"
    );
    // 吹き出しのシーン: 白い塗りの枠が大きく出ている(字幕の文字より桁違いに多い)
    assert!(
        bub_rest + bub_bottom > 3000,
        "吹き出しの枠がありません: {}",
        bub_rest + bub_bottom
    );
    assert!(
        bub_rest > 5 * sub_rest.max(1),
        "吹き出しの枠が少なすぎます: bub_rest={bub_rest} sub_rest={sub_rest}"
    );
}

#[test]
fn subtitle_scene_four_lines_refuses_but_bubble_scene_long_line_does_not() {
    if skip() {
        return;
    }
    let long = "あ".repeat(60);
    let assets = || [("S01.png", Asset::Png(RED)), ("S02.png", Asset::Png(RED))];
    // 字幕のシーンに長い台詞 → 止まる
    let body = format!(
        "#paragraph[S01] 朝 style=subtitle\n#visual (image) 朝。\n[S01-L001] A:{long}\n#paragraph[S02] 昼 style=bubble\n#visual (image) 昼。\n[S02-L001] A:おはよう。\n"
    );
    let p = project(&body, &assets(), 30, "");
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert!(!p.output().exists());
    assert!(
        p.log().contains("S01-L001 A: 台詞が四行以上"),
        "{}",
        p.log()
    );

    // 同じ長さの台詞が吹き出しのシーンだけにある → 止まらない
    let body = format!(
        "#paragraph[S01] 朝 style=subtitle\n#visual (image) 朝。\n[S01-L001] A:おはよう。\n#paragraph[S02] 昼 style=bubble\n#visual (image) 昼。\n[S02-L001] A:{long}\n"
    );
    let p = project(&body, &assets(), 30, "");
    let o = p.render();
    assert_ne!(o, Outcome::Failed, "{}", p.log());
    assert!(p.output().is_file(), "{}", p.log());
    assert!(!p.log().contains("台詞が四行以上"), "{}", p.log());
}

#[test]
fn scene_without_style_inherits_previous_scene_style_until_changed() {
    if skip() {
        return;
    }
    let assets = || {
        [
            ("S01.png", Asset::Png(RED)),
            ("S02.png", Asset::Png(RED)),
            ("S03.png", Asset::Png(RED)),
        ]
    };
    let t = "おはよう、今日もいい天気だね。";
    // S01 だけ style=subtitle、S02 は無指定(引き継ぐ)、S03 は style=bubble(吹き出しに戻る)。config は既定(吹き出し)。
    let body = format!(
        "#paragraph[S01] 朝 style=subtitle
#visual (image) 朝。
[S01-L001] A:{t}
#paragraph[S02] 昼
#visual (image) 昼。
[S02-L001] A:{t}
#paragraph[S03] 夜 style=bubble
#visual (image) 夜。
[S03-L001] A:{t}
"
    );
    let p = project(&body, &assets(), 30, "");
    p.render_ok();
    assert!(p.output().is_file(), "{}", p.log());
    let total = |id: &str| {
        let b = mid_frame(&p, id);
        (white_in_rows(&b, SUBTITLE_TOP, H), white_in_rows(&b, 0, H))
    };
    let (s1_bottom, s1) = total("S01-L001");
    let (s2_bottom, s2) = total("S02-L001");
    let (_, s3) = total("S03-L001");
    assert!(s1_bottom > 30 && s1 < 1000, "S01: {s1_bottom}/{s1}");
    assert!(
        s2_bottom > 30 && s2 < 1000,
        "S02 が字幕でありません: {s2_bottom}/{s2}"
    );
    assert!(s3 > 3000, "S03 が吹き出しでありません: {s3}");

    // 引き継いだ S02 にも字幕の規則(4 行以上は止まる)がかかる
    let long = "あ".repeat(60);
    let body = format!(
        "#paragraph[S01] 朝 style=subtitle
#visual (image) 朝。
[S01-L001] A:おはよう。
#paragraph[S02] 昼
#visual (image) 昼。
[S02-L001] A:{long}
"
    );
    let p = project(&body, &assets(), 30, "");
    assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
    assert!(!p.output().exists());
    assert!(
        p.log().contains("S02-L001 A: 台詞が四行以上"),
        "{}",
        p.log()
    );
}

/// 全シーンの各台詞の中間フレーム(RGB 全体)を集める。
fn all_mid_frames(p: &Project) -> Vec<Vec<u8>> {
    let tl = p.timeline();
    let ids: Vec<String> = tl.lines.iter().map(|l| l.id.clone()).collect();
    assert!(ids.len() >= 4, "台詞が少なすぎます: {ids:?}");
    ids.iter().map(|id| mid_frame(p, id)).collect()
}

fn three_scene_body(style: &str) -> String {
    let t = "おはよう、今日もいい天気だね。";
    let mut s = String::new();
    for (i, name) in ["朝", "昼", "夜"].iter().enumerate() {
        let n = i + 1;
        s.push_str(&format!(
            "#paragraph[S0{n}] {name}{style}\n#visual (image) {name}。\n[S0{n}-L001] A:{t}\n[S0{n}-L002] A:{t}\n"
        ));
    }
    s
}

fn three_scene_assets() -> [(&'static str, Asset); 3] {
    [
        ("S01.png", Asset::Png(RED)),
        ("S02.png", Asset::Png(RED)),
        ("S03.png", Asset::Png(RED)),
    ]
}

fn render_frames(style_attr: &str, extra: &str) -> Vec<Vec<u8>> {
    let p = project(
        &three_scene_body(style_attr),
        &three_scene_assets(),
        30,
        extra,
    );
    p.render_ok();
    assert!(p.output().is_file(), "{}", p.log());
    all_mid_frames(&p)
}

#[test]
fn script_without_style_renders_same_as_explicit_bubble_under_default_config() {
    if skip() {
        return;
    }
    let none = render_frames("", "");
    let explicit = render_frames(" style=bubble", "");
    assert_eq!(
        none, explicit,
        "style= なしと style=bubble でフレームが違います"
    );
    // 自明に通らないための確認: 字幕とは別物
    let subtitle = render_frames(" style=subtitle", "");
    assert_ne!(none, subtitle);
}

#[test]
fn script_without_style_renders_same_as_explicit_subtitle_under_subtitle_config() {
    if skip() {
        return;
    }
    let none = render_frames("", SUBTITLE);
    let explicit = render_frames(" style=subtitle", SUBTITLE);
    assert_eq!(
        none, explicit,
        "style= なしと style=subtitle でフレームが違います"
    );
    let bubble = render_frames(" style=bubble", SUBTITLE);
    assert_ne!(none, bubble);
}

/// 切替クリップ: 窓付きのカット本体・切替クリップを実 ffmpeg で作り、カットの検査と再エンコードなしの連結を確かめる。
mod transition_clips {
    use super::{count_red, ffmpeg, ffprobe_json, make_gray_video, skip, RED};
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use s2v_video::ffmpeg::{
        concat_args, concat_list, cut_args, window_args, Background, EncodeSettings, Fit,
    };
    use s2v_video::frames::{overlay_list, CutPlan};
    use s2v_video::probe::{check_cut, check_cuts_consistent, parse_probe, probe_args, Probe};
    use s2v_video::transition::{
        plan_segments, window_intervals, Boundary, Segment, TransitionParams,
    };
    use s2v_video::xfade::{parse_xfade_effects, transition_args, TransitionInput};

    const TW: usize = 640;
    const TH: usize = 360;

    fn settings() -> EncodeSettings {
        EncodeSettings {
            width: TW as u32,
            height: TH as u32,
            fps: 30,
            crf: 10,
            preset: "ultrafast".into(),
            threads: 2,
            fit: Fit::Contain,
            background: [0, 0, 0],
        }
    }

    /// 組み立てた引数の配列のまま ffmpeg を起動する(render と同じ)。
    fn run(cwd: &Path, args: &[String]) {
        let out = Command::new("ffmpeg")
            .args(args)
            .current_dir(cwd)
            .output()
            .expect("ffmpeg を起動できません(飛ばすなら S2V_SKIP_FFMPEG_TESTS=1)");
        assert!(
            out.status.success(),
            "ffmpeg {args:?} が失敗しました: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn probe(cwd: &Path, name: &str) -> Probe {
        let out = Command::new("ffprobe")
            .args(probe_args(name))
            .current_dir(cwd)
            .output()
            .expect("ffprobe を起動できません");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        parse_probe(&String::from_utf8_lossy(&out.stdout)).unwrap()
    }

    fn assert_cut(cwd: &Path, name: &str, n: i64) -> Probe {
        let p = probe(cwd, name);
        let errs = check_cut(&p, n, 30);
        assert!(errs.is_empty(), "{name}: {errs:?}");
        p
    }

    fn png(path: &Path, f: impl Fn(&mut tiny_skia::Pixmap)) {
        let mut pm = tiny_skia::Pixmap::new(TW as u32, TH as u32).unwrap();
        f(&mut pm);
        pm.save_png(path).unwrap();
    }

    fn fill_rect(pm: &mut tiny_skia::Pixmap, x: f32, y: f32, w: f32, h: f32, rgb: [u8; 3]) {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
        paint.anti_alias = false;
        let rect = tiny_skia::Rect::from_xywh(x, y, w, h).unwrap();
        pm.fill_rect(rect, &paint, tiny_skia::Transform::identity(), None);
    }

    fn solid(path: &Path, rgb: [u8; 3]) {
        png(path, |pm| {
            pm.fill(tiny_skia::Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255))
        });
    }

    /// 6px の市松模様(2 色)。
    fn checker(path: &Path, c0: [u8; 3], c1: [u8; 3]) {
        png(path, |pm| {
            pm.fill(tiny_skia::Color::from_rgba8(c0[0], c0[1], c0[2], 255));
            for y in (0..TH).step_by(6) {
                for x in (0..TW).step_by(6) {
                    if (x / 6 + y / 6) % 2 == 1 {
                        fill_rect(pm, x as f32, y as f32, 6.0, 6.0, c1);
                    }
                }
            }
        });
    }

    /// 透明な重ね画像と、左上に白い箱のある重ね画像。
    fn overlays(dir: &Path) {
        png(&dir.join("ov_empty.png"), |_| {});
        png(&dir.join("ov_box.png"), |pm| {
            fill_rect(pm, 20.0, 20.0, 100.0, 60.0, [255, 255, 255])
        });
    }

    fn write_list(dir: &Path, name: &str, iv: &[(i64, String)], from: i64, to: i64) {
        fs::write(
            dir.join(name),
            overlay_list(&window_intervals(iv, from, to), to - from, 30),
        )
        .unwrap();
    }

    fn frame_at(mp4: &Path, n: i64) -> Vec<u8> {
        let vf = format!("select=eq(n\\,{n}),scale=in_color_matrix=bt709:in_range=tv");
        let buf = ffmpeg(
            mp4.parent().unwrap(),
            &[
                "-i",
                mp4.file_name().unwrap().to_str().unwrap(),
                "-vf",
                &vf,
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-",
            ],
        );
        assert_eq!(buf.len(), TW * TH * 3, "コマ {n} を取り出せません");
        buf
    }

    fn at(buf: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * TW + x) * 3;
        [buf[i], buf[i + 1], buf[i + 2]]
    }

    fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
        (0..3).all(|c| (i32::from(a[c]) - i32::from(b[c])).abs() <= tol)
    }

    /// 灰色の動画の左下の灰色(320×180 の動画を 640×360 に拡大している)。
    fn gray(buf: &[u8]) -> i32 {
        i32::from(at(buf, 16, 340)[0])
    }

    fn params(
        effect: &str,
        size: Option<u32>,
        color: Option<[u8; 3]>,
        ms: i64,
    ) -> TransitionParams {
        TransitionParams {
            effect: effect.into(),
            size,
            color,
            duration_ms: ms,
        }
    }

    fn plan(id: &str, frames: i64) -> CutPlan {
        CutPlan {
            cut_id: id.into(),
            start_frame: 0,
            frames,
            intervals: vec![],
        }
    }

    fn iv(v: &[(i64, &str)]) -> Vec<(i64, String)> {
        v.iter().map(|(t, n)| (*t, n.to_string())).collect()
    }

    #[test]
    fn transition_effects_are_read_from_the_real_ffmpeg() {
        if skip() {
            return;
        }
        let out = Command::new("ffmpeg")
            .args(["-hide_banner", "-h", "filter=xfade"])
            .output()
            .expect("ffmpeg を起動できません");
        let e = parse_xfade_effects(&String::from_utf8_lossy(&out.stdout));
        for name in [
            "fade",
            "wipeleft",
            "dissolve",
            "pixelize",
            "fadeblack",
            "revealdown",
        ] {
            assert!(e.contains(name), "{name}: {e:?}");
        }
        assert!(!e.contains("custom") && !e.contains("duration"), "{e:?}");
    }

    #[test]
    fn transition_window_pre_roll_freezes_first_frame_and_extension_continues() {
        if skip() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        overlays(d);
        make_gray_video(&d.join("b.mp4"));
        let ivs = iv(&[(0, "ov_empty.png")]);
        let s = settings();
        let vid = |looped| Background::Video {
            path: "b.mp4".into(),
            looped,
            matrix: "bt709".into(),
            range: "tv".into(),
        };
        // 前倒し: [-7, 8) は 7 コマ先頭で止まり、そのあと 0..7
        write_list(d, "pre.txt", &ivs, -7, 8);
        run(
            d,
            &window_args(&vid(false), "pre.txt", -7, 8, "pre.mp4", &s),
        );
        assert_cut(d, "pre.mp4", 15);
        for k in 0..15 {
            let want = ((k - 7).max(0) * 4) as i32;
            let g = gray(&frame_at(&d.join("pre.mp4"), k));
            assert!((g - want).abs() <= 3, "前倒しのコマ {k}: {g}(期待 {want})");
        }
        // 延長: [53, 68) は 59 のあと最後のコマで止まる。ループなら 0 から回る
        write_list(d, "ext.txt", &ivs, 53, 68);
        run(
            d,
            &window_args(&vid(false), "ext.txt", 53, 68, "ext.mp4", &s),
        );
        run(
            d,
            &window_args(&vid(true), "ext.txt", 53, 68, "loop.mp4", &s),
        );
        assert_cut(d, "ext.mp4", 15);
        assert_cut(d, "loop.mp4", 15);
        for k in 0..15 {
            let f = 53 + k;
            let (want, want_loop) = ((f.min(59) * 4) as i32, ((f % 60) * 4) as i32);
            let g = gray(&frame_at(&d.join("ext.mp4"), k));
            let gl = gray(&frame_at(&d.join("loop.mp4"), k));
            assert!((g - want).abs() <= 3, "延長のコマ {k}: {g}(期待 {want})");
            assert!(
                (gl - want_loop).abs() <= 3,
                "ループのコマ {k}: {gl}(期待 {want_loop})"
            );
        }
    }

    /// A(赤の画像 60 コマ)→ fade 500ms → B(灰色の動画 60 コマ)を、本体・切替クリップ・本体に分けて作り、連結する。
    #[test]
    fn transition_clip_and_windowed_bodies_concat_copy_without_gaps() {
        if skip() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        overlays(d);
        solid(&d.join("a.png"), RED);
        make_gray_video(&d.join("b.mp4"));
        let s = settings();
        let bgs = [
            Background::Png {
                path: "a.png".into(),
            },
            Background::Video {
                path: "b.mp4".into(),
                looped: false,
                matrix: "bt709".into(),
                range: "tv".into(),
            },
        ];
        let ivs = [
            iv(&[(0, "ov_empty.png"), (40, "ov_box.png")]),
            iv(&[(0, "ov_box.png"), (30, "ov_empty.png")]),
        ];
        let plans = [plan("A", 60), plan("B", 60)];
        let (segs, warns) =
            plan_segments(&plans, &[None, Some(params("fade", None, None, 500))], 30);
        assert!(warns.is_empty(), "{warns:?}");
        let mut files = Vec::new();
        let mut probes = Vec::new();
        for (k, seg) in segs.iter().enumerate() {
            let (name, list) = (format!("seg_{k}.mp4"), format!("seg_{k}.txt"));
            let n = match seg {
                Segment::Body { cut, from, to } => {
                    write_list(d, &list, &ivs[*cut], *from, *to);
                    run(d, &window_args(&bgs[*cut], &list, *from, *to, &name, &s));
                    to - from
                }
                Segment::Transition {
                    prev,
                    next,
                    boundary,
                } => {
                    let (pre, post) = (boundary.pre, boundary.post);
                    let l = plans[*prev].frames;
                    let (pl, nl) = (format!("seg_{k}_p.txt"), format!("seg_{k}_n.txt"));
                    write_list(d, &pl, &ivs[*prev], l - pre, l + post);
                    write_list(d, &nl, &ivs[*next], -pre, post);
                    let p = TransitionInput {
                        bg: &bgs[*prev],
                        overlay_list: &pl,
                        from: l - pre,
                        to: l + post,
                    };
                    let q = TransitionInput {
                        bg: &bgs[*next],
                        overlay_list: &nl,
                        from: -pre,
                        to: post,
                    };
                    run(d, &transition_args(&p, &q, boundary, &name, &s));
                    pre + post
                }
            };
            probes.push((name.clone(), assert_cut(d, &name, n)));
            files.push(name);
        }
        assert_eq!(files.len(), 3, "{segs:?}");
        // 切替の無い今までのカットとも一致する(同じ連結に混ぜられる)
        fs::write(d.join("full.txt"), overlay_list(&ivs[0], 60, 30)).unwrap();
        run(d, &cut_args(&bgs[0], "full.txt", 60, "cut_full.mp4", &s));
        probes.push(("cut_full.mp4".into(), assert_cut(d, "cut_full.mp4", 60)));
        let errs = check_cuts_consistent(&probes);
        assert!(errs.is_empty(), "{errs:?}");

        fs::write(d.join("concat.txt"), concat_list(&files)).unwrap();
        run(d, &concat_args("concat.txt", "video.mp4"));
        let v = ffprobe_json(
            d,
            &[
                "-count_frames",
                "-show_streams",
                "-show_packets",
                "-select_streams",
                "v",
                "video.mp4",
            ],
        );
        let st = &v["streams"][0];
        assert_eq!(st["nb_read_frames"], "120", "{st}");
        assert_eq!(st["time_base"], "1/30000", "{st}");
        assert_eq!(st["duration_ts"].as_i64(), Some(120 * 1000), "{st}");
        let packets = v["packets"].as_array().unwrap();
        let mut pts: Vec<i64> = packets.iter().map(|p| p["pts"].as_i64().unwrap()).collect();
        let dts: Vec<i64> = packets.iter().map(|p| p["dts"].as_i64().unwrap()).collect();
        assert!(
            dts.windows(2).all(|w| w[0] < w[1]),
            "dts が増えていません: {dts:?}"
        );
        pts.sort();
        let want: Vec<i64> = (0..120).map(|k| k * 1000 + pts[0]).collect();
        assert_eq!(pts, want, "pts が 1 コマずつ続いていません");

        // 中身: 本体 A・切替の先頭(前の入力だけ)・本体 B の続き
        let out = d.join("video.mp4");
        for k in [0, 30, 52, 53] {
            let b = frame_at(&out, k);
            assert!(
                near(at(&b, 600, 300), RED, 12),
                "コマ {k}: {:?}",
                at(&b, 600, 300)
            );
        }
        // 重ね画像の箱: A は 40 から、切替の間も出たまま、B は 30(出力 90)で消える
        for (k, shown) in [
            (39, false),
            (40, true),
            (53, true),
            (60, true),
            (89, true),
            (90, false),
        ] {
            let b = frame_at(&out, k);
            let white = near(at(&b, 60, 50), [255, 255, 255], 12);
            assert_eq!(white, shown, "コマ {k} の箱: {:?}", at(&b, 60, 50));
        }
        for k in 68..120 {
            let b = frame_at(&out, k);
            let want = ((k - 60) * 4) as i32;
            assert!(
                (gray(&b) - want).abs() <= 3,
                "コマ {k}: 灰色 {}(期待 {want})",
                gray(&b)
            );
            assert_eq!(count_red(&b), 0, "コマ {k} に赤があります");
        }
    }

    /// 大きさ指定ありの pixelize: 中央のコマ(P = 0.5)は 32px のブロックごとに均一。
    #[test]
    fn transition_pixelize_with_size_makes_uniform_blocks() {
        if skip() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        overlays(d);
        checker(&d.join("a.png"), [20, 200, 20], [240, 240, 240]);
        checker(&d.join("b.png"), [230, 20, 20], [20, 20, 230]);
        fs::write(
            d.join("o.txt"),
            overlay_list(&iv(&[(0, "ov_empty.png")]), 18, 30),
        )
        .unwrap();
        let (a, b) = (
            Background::Png {
                path: "a.png".into(),
            },
            Background::Png {
                path: "b.png".into(),
            },
        );
        let p = TransitionInput {
            bg: &a,
            overlay_list: "o.txt",
            from: 51,
            to: 69,
        };
        let q = TransitionInput {
            bg: &b,
            overlay_list: "o.txt",
            from: -9,
            to: 9,
        };
        let boundary = Boundary {
            pre: 9,
            post: 9,
            params: params("pixelize", Some(32), None, 600),
        };
        run(
            d,
            &transition_args(&p, &q, &boundary, "px.mp4", &settings()),
        );
        assert_cut(d, "px.mp4", 18);
        let buf = frame_at(&d.join("px.mp4"), 9);
        let mut reds = std::collections::BTreeSet::new();
        for by in 0..TH / 32 {
            for bx in 0..TW / 32 {
                let c = at(&buf, bx * 32 + 16, by * 32 + 16);
                for y in by * 32 + 3..by * 32 + 29 {
                    for x in bx * 32 + 3..bx * 32 + 29 {
                        assert!(
                            near(at(&buf, x, y), c, 16),
                            "ブロック ({bx},{by}) の ({x},{y}) が {:?}(中央 {c:?})",
                            at(&buf, x, y)
                        );
                    }
                }
                reds.insert(near(c, [230, 20, 20], 30));
            }
        }
        // 次の入力の 2 色(赤・青)がどちらも出ている
        assert_eq!(reds.len(), 2, "ブロックが 1 色だけです");
    }

    /// 色を挟む切替: 中央(pre コマ目)は指定色、先頭は前の入力。
    #[test]
    fn transition_through_color_shows_the_color_at_the_middle() {
        if skip() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        overlays(d);
        solid(&d.join("a.png"), RED);
        solid(&d.join("b.png"), [20, 20, 230]);
        fs::write(
            d.join("o.txt"),
            overlay_list(&iv(&[(0, "ov_empty.png")]), 16, 30),
        )
        .unwrap();
        let (a, b) = (
            Background::Png {
                path: "a.png".into(),
            },
            Background::Png {
                path: "b.png".into(),
            },
        );
        let p = TransitionInput {
            bg: &a,
            overlay_list: "o.txt",
            from: 52,
            to: 68,
        };
        let q = TransitionInput {
            bg: &b,
            overlay_list: "o.txt",
            from: -8,
            to: 8,
        };
        let color = [30, 200, 60];
        let boundary = Boundary {
            pre: 8,
            post: 8,
            params: params("wipeleft", None, Some(color), 533),
        };
        run(
            d,
            &transition_args(&p, &q, &boundary, "col.mp4", &settings()),
        );
        assert_cut(d, "col.mp4", 16);
        let out = d.join("col.mp4");
        let first = frame_at(&out, 0);
        assert!(
            near(at(&first, 320, 180), RED, 12),
            "{:?}",
            at(&first, 320, 180)
        );
        let mid = frame_at(&out, 8);
        for (x, y) in [(10, 10), (320, 180), (630, 350)] {
            assert!(
                near(at(&mid, x, y), color, 6),
                "({x},{y}): {:?}",
                at(&mid, x, y)
            );
        }
    }
}

/// render への切替の組み込み: 台本・config.toml の transition= から切替クリップを作って連結する。
mod render_transitions {
    use super::{ffprobe_json, frame_rgb, project, px, skip, Asset, Outcome, Project, RED};
    use s2v_video::frames::{frame, total_frames};
    use std::fs;
    use std::path::Path;

    const GREEN: [u8; 3] = [20, 230, 20];
    const BLUE: [u8; 3] = [20, 20, 230];

    /// 画像のカット 3 つ(赤・緑・青、台詞 1 つずつ)。引数は `#paragraph`・`#cut[C02]`・`#cut[C03]` の行の後ろに付ける。
    fn body(p1: &str, c2: &str, c3: &str) -> String {
        format!(
            "#paragraph[S01] 朝{p1}\n#visual (image) 赤。\n[S01-L001] A:おはよう。\n#cut[C02]{c2}\n#visual (image) 緑。\n[S01-L002] A:おはよう。\n#cut[C03]{c3}\n#visual (image) 青。\n[S01-L003] A:おはよう。\n"
        )
    }

    fn assets() -> [(&'static str, Asset); 3] {
        [
            ("S01.png", Asset::Png(RED)),
            ("S01_C02.png", Asset::Png(GREEN)),
            ("S01_C03.png", Asset::Png(BLUE)),
        ]
    }

    /// `work/render/seg` のカット・切替クリップの名前(並べ替え済み)。
    fn seg_mp4s(p: &Project) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(p.seg())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".mp4") && (n.starts_with("cut_") || n.starts_with("tr_")))
            .collect();
        v.sort();
        v
    }

    fn count_frames(mp4: &Path) -> i64 {
        let v = ffprobe_json(
            mp4.parent().unwrap(),
            &[
                "-count_frames",
                "-select_streams",
                "v",
                "-show_streams",
                mp4.file_name().unwrap().to_str().unwrap(),
            ],
        );
        v["streams"][0]["nb_read_frames"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    }

    /// カットの先頭のコマ(境界 T)。
    fn cut_start(p: &Project, id: &str) -> i64 {
        let tl = p.timeline();
        let c = tl
            .scenes
            .iter()
            .flat_map(|s| &s.cuts)
            .find(|c| c.id == id)
            .unwrap();
        frame(c.start_ms, 30)
    }

    /// 左下(吹き出しの出ない所)の色。
    fn corner(p: &Project, n: i64) -> [u8; 3] {
        px(&frame_rgb(&p.output(), n), 8, 170)
    }

    fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
        (0..3).all(|c| (i32::from(a[c]) - i32::from(b[c])).abs() <= tol)
    }

    fn assert_total_frames(p: &Project) {
        let total = total_frames(p.timeline().duration_ms, 30);
        assert_eq!(count_frames(&p.output()), total, "総コマ数が変わりました");
    }

    #[test]
    fn script_without_transition_makes_only_cut_files_and_same_concat_list() {
        if skip() {
            return;
        }
        let p = project(&body("", "", ""), &assets(), 30, "");
        assert_eq!(p.render_ok(), Outcome::Ok, "{}", p.log());
        assert_eq!(
            seg_mp4s(&p),
            ["cut_0001.mp4", "cut_0002.mp4", "cut_0003.mp4"]
        );
        assert_eq!(
            fs::read_to_string(p.seg().join("concat.txt")).unwrap(),
            "file 'cut_0001.mp4'\nfile 'cut_0002.mp4'\nfile 'cut_0003.mp4'\n"
        );
        assert_total_frames(&p);
    }

    #[test]
    fn cut_fade_500ms_is_centered_on_the_boundary() {
        if skip() {
            return;
        }
        let p = project(&body("", " transition=fade 500", ""), &assets(), 30, "");
        assert_eq!(p.render_ok(), Outcome::Ok, "{}", p.log());
        assert_eq!(
            seg_mp4s(&p),
            [
                "cut_0001.mp4",
                "cut_0002.mp4",
                "cut_0003.mp4",
                "tr_0001.mp4"
            ]
        );
        assert_eq!(
            fs::read_to_string(p.seg().join("concat.txt")).unwrap(),
            "file 'cut_0001.mp4'\nfile 'tr_0001.mp4'\nfile 'cut_0002.mp4'\nfile 'cut_0003.mp4'\n"
        );
        assert_eq!(count_frames(&p.seg().join("tr_0001.mp4")), 15);
        assert_total_frames(&p);
        // 区間は [T − 7, T + 8)。外側は前後のカットの色、T はほぼ中間の色
        let t = cut_start(&p, "S01-C02");
        let before = corner(&p, t - 8);
        let after = corner(&p, t + 8);
        assert!(near(before, RED, 6), "T-8: {before:?}");
        assert!(near(after, GREEN, 6), "T+8: {after:?}");
        let mid = corner(&p, t);
        assert!(near(mid, [125, 125, 20], 30), "T: {mid:?}");
        // 区間の中では前が赤寄り、後ろが緑寄り
        let (a, b) = (corner(&p, t - 6), corner(&p, t + 6));
        assert!(a[0] > a[1] && b[1] > b[0], "{a:?} {b:?}");
        // C03 の境界はハードカット
        let t3 = cut_start(&p, "S01-C03");
        assert!(near(corner(&p, t3 - 1), GREEN, 6));
        assert!(near(corner(&p, t3), BLUE, 6));
    }

    #[test]
    fn config_default_applies_and_transition_cut_cancels_it() {
        if skip() {
            return;
        }
        let p = project(
            &body("", "", " transition=cut"),
            &assets(),
            30,
            "transition = \"fade 500\"",
        );
        assert_eq!(p.render_ok(), Outcome::Ok, "{}", p.log());
        assert_eq!(
            seg_mp4s(&p),
            [
                "cut_0001.mp4",
                "cut_0002.mp4",
                "cut_0003.mp4",
                "tr_0001.mp4"
            ]
        );
        let t2 = cut_start(&p, "S01-C02");
        let mid = corner(&p, t2);
        assert!(near(mid, [125, 125, 20], 30), "T: {mid:?}");
        let t3 = cut_start(&p, "S01-C03");
        assert!(near(corner(&p, t3 - 1), GREEN, 6));
        assert!(near(corner(&p, t3), BLUE, 6));
        assert_total_frames(&p);
    }

    #[test]
    fn color_sandwich_shows_the_color_at_the_boundary() {
        if skip() {
            return;
        }
        let p = project(
            &body("", "", " transition=wipeleft #ff0000 800"),
            &assets(),
            30,
            "",
        );
        assert_eq!(p.render_ok(), Outcome::Ok, "{}", p.log());
        // 800ms = 24 コマ(前 12・後 12)
        assert_eq!(count_frames(&p.seg().join("tr_0001.mp4")), 24);
        let t3 = cut_start(&p, "S01-C03");
        let buf = frame_rgb(&p.output(), t3);
        for (x, y) in [(8, 8), (160, 90), (310, 170)] {
            let got = px(&buf, x, y);
            assert!(near(got, [255, 0, 0], 16), "({x},{y}): {got:?}");
        }
        assert!(near(corner(&p, t3 - 13), GREEN, 6));
        assert!(near(corner(&p, t3 + 12), BLUE, 6));
        assert_total_frames(&p);
    }

    #[test]
    fn short_cuts_shrink_the_transition_with_a_warning() {
        if skip() {
            return;
        }
        let p = project(&body("", " transition=fade 4000", ""), &assets(), 30, "");
        assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
        let log = p.log();
        assert!(
            log.contains("S01-C01") && log.contains("S01-C02") && log.contains("縮めます"),
            "{log}"
        );
        let n = count_frames(&p.seg().join("tr_0001.mp4"));
        assert!(n < 120, "{n}");
        assert_total_frames(&p);
    }

    #[test]
    fn transition_on_the_first_paragraph_is_ignored() {
        if skip() {
            return;
        }
        let p = project(&body(" transition=fade 500", "", ""), &assets(), 30, "");
        p.render_ok();
        assert_eq!(
            seg_mp4s(&p),
            ["cut_0001.mp4", "cut_0002.mp4", "cut_0003.mp4"]
        );
        assert_total_frames(&p);
    }

    #[test]
    fn unknown_effect_stops_before_touching_the_work_folder() {
        if skip() {
            return;
        }
        let p = project(&body("", " transition=fade 500", ""), &assets(), 30, "");
        // ffmpeg の xfade に無い効果を timeline.json に書き込む(英小文字なので timeline の検証は通る)
        let path = p.dir.join("timeline").join("timeline.json");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"fade\""), "{text}");
        fs::write(&path, text.replace("\"fade\"", "\"zzznosuch\"")).unwrap();
        assert_eq!(p.render(), Outcome::Failed, "{}", p.log());
        let log = p.log();
        assert!(log.contains("zzznosuch"), "{log}");
        assert!(!p.output().exists());
        assert!(!p.dir.join("work").join("render").exists());
    }

    #[test]
    fn transition_on_a_zero_frame_cut_is_ignored_without_panic() {
        if skip() {
            return;
        }
        // C02 は長さ 0(plan_cuts が落とす)。C02 の切替(30 コマ)は無視され、
        // C03 の切替(15 コマ)が C01 との境界に付く
        let body = "#paragraph[S01] 朝\n#visual (image) 赤。\n[S01-L001] A:おはよう。\n#cut[C02] transition=fade 1000\n#cut[C03] transition=fade 500\n#visual (image) 青。\n[S01-L002] A:おはよう。\n";
        let p = project(
            body,
            &[
                ("S01.png", Asset::Png(RED)),
                ("S01_C03.png", Asset::Png(BLUE)),
            ],
            30,
            "",
        );
        p.render_ok();
        assert_eq!(
            seg_mp4s(&p),
            ["cut_0001.mp4", "cut_0002.mp4", "tr_0001.mp4"]
        );
        assert_eq!(count_frames(&p.seg().join("tr_0001.mp4")), 15);
        assert_total_frames(&p);
    }
}

/// チャプター(#chapter・chapter_auto): output.mp4 への埋め込みと output.chapters.txt。
mod chapters {
    use super::{ffprobe_json, project, skip, streams, Asset, Outcome, Project, RED};
    use std::fs;
    use std::path::PathBuf;

    /// `#chapter` 2 つ(台詞 1 つ目と 2 つ目の前)の台本。2 つ目の題名は ffmetadata で
    /// エスケープの要る文字(`=` `;` `#` `\`)を含む。
    const TWO_CHAPTERS: &str = "#paragraph[S01] 朝\n#visual (image) 朝の居間。\n#chapter 始まり\n[S01-L001] A:おはよう。\n#chapter 港の=朝;#2\\x\n[S01-L002] A:おはよう。\n";
    const TITLE2: &str = "港の=朝;#2\\x";

    fn txt(p: &Project) -> PathBuf {
        p.dir.join("output.chapters.txt")
    }

    /// ffprobe で読んだ output.mp4 のチャプター((開始 ms, 題名) の並び)。
    fn probed_chapters(p: &Project) -> Vec<(i64, String)> {
        let v = ffprobe_json(&p.dir, &["-show_chapters", "output.mp4"]);
        v["chapters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                assert_eq!(c["time_base"], "1/1000", "{c}");
                (
                    c["start"].as_i64().unwrap(),
                    c["tags"]["title"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn m_ss(ms: i64) -> String {
        format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
    }

    #[test]
    fn two_chapters_are_embedded_and_written_as_text() {
        if skip() {
            return;
        }
        let p = project(TWO_CHAPTERS, &[("S01.png", Asset::Png(RED))], 30, "");
        // チャプターが 3 つ未満なので YouTube の警告が出る(終了コード 1)
        assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
        let tl = p.timeline();
        assert_eq!(tl.chapters.len(), 2);
        let (a, b) = (&tl.chapters[0], &tl.chapters[1]);
        assert!(a.start_ms < b.start_ms, "{:?}", tl.chapters);
        assert_eq!(
            probed_chapters(&p),
            vec![(0, "始まり".to_string()), (b.start_ms, TITLE2.to_string())]
        );
        assert_eq!(
            fs::read_to_string(txt(&p)).unwrap(),
            format!(
                "{} 始まり\n{} {TITLE2}\n",
                m_ss(a.start_ms),
                m_ss(b.start_ms)
            )
        );
        assert!(!p.dir.join("output.chapters.txt.tmp").exists());
        let log = p.log();
        assert!(log.contains("3 つ以上"), "{log}");
        assert!(
            log.contains("チャプター 2 個") && log.contains("output.chapters.txt"),
            "{log}"
        );
        // 映像・音声は今までどおり(チャプター用の data ストリームが 1 本増えるだけ)
        let s = streams(&p.output());
        assert_eq!(
            s.iter()
                .filter(|s| s["codec_type"] == "video" || s["codec_type"] == "audio")
                .count(),
            2,
            "{s:?}"
        );
    }

    #[test]
    fn first_chapter_after_the_first_line_starts_at_zero_in_the_mp4() {
        if skip() {
            return;
        }
        let body = "#paragraph[S01] 朝
#visual (image) 朝の居間。
[S01-L001] A:おはよう。
#chapter 港
[S01-L002] A:おはよう。
";
        let p = project(body, &[("S01.png", Asset::Png(RED))], 30, "");
        // 先頭が 0:00 でない(と 3 つ未満)の警告だけ。終了コード 1
        assert_eq!(p.render(), Outcome::Warnings, "{}", p.log());
        let start = p.timeline().chapters[0].start_ms;
        assert!(start > 0, "{start}");
        // txt は台本どおりの時刻、mp4 は 0 から(mp4 のチャプターは 0 から始まる)
        assert_eq!(
            fs::read_to_string(txt(&p)).unwrap(),
            format!(
                "{} 港
",
                m_ss(start)
            )
        );
        assert_eq!(probed_chapters(&p), vec![(0, "港".to_string())]);
        assert!(p.log().contains("先頭が 0:00"), "{}", p.log());
    }

    #[test]
    fn chapter_auto_with_a_leading_pause_starts_at_zero() {
        if skip() {
            return;
        }
        let body = "#paragraph[S01] 朝
#visual (image) 朝の居間。
#pause 1500
[S01-L001] A:おはよう。
";
        let p = project(
            body,
            &[("S01.png", Asset::Png(RED))],
            30,
            "chapter_auto = true",
        );
        p.render_ok();
        assert_eq!(
            fs::read_to_string(txt(&p)).unwrap(),
            "0:00 朝
"
        );
        assert_eq!(probed_chapters(&p), vec![(0, "朝".to_string())]);
        assert!(!p.log().contains("先頭が 0:00"), "{}", p.log());
    }

    #[test]
    fn script_without_chapters_writes_no_chapters() {
        if skip() {
            return;
        }
        let p = project(super::SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
        assert_eq!(p.render(), Outcome::Ok, "{}", p.log());
        assert!(!txt(&p).exists());
        assert!(probed_chapters(&p).is_empty());
        assert_eq!(streams(&p.output()).len(), 2);
        assert!(!p.log().contains("チャプター"), "{}", p.log());
    }

    #[test]
    fn script_without_chapters_sets_an_old_chapters_txt_aside() {
        if skip() {
            return;
        }
        let p = project(super::SIMPLE, &[("S01.png", Asset::Png(RED))], 30, "");
        fs::write(txt(&p), "古い").unwrap();
        assert_eq!(p.render(), Outcome::Ok, "{}", p.log());
        assert!(!txt(&p).exists());
        let stale = txt(&p).with_file_name("output.chapters.stale.txt");
        assert_eq!(fs::read_to_string(stale).unwrap(), "古い");
    }

    #[test]
    fn chapter_auto_makes_one_chapter_per_paragraph() {
        if skip() {
            return;
        }
        let p = project(
            super::SIMPLE,
            &[("S01.png", Asset::Png(RED))],
            30,
            "chapter_auto = true",
        );
        p.render_ok();
        assert_eq!(fs::read_to_string(txt(&p)).unwrap(), "0:00 朝\n");
        assert_eq!(probed_chapters(&p), vec![(0, "朝".to_string())]);
    }

    #[test]
    fn failed_render_keeps_previous_mp4_and_chapters_txt() {
        if skip() {
            return;
        }
        // 素材が無い → 失敗
        let p = project(TWO_CHAPTERS, &[], 30, "");
        fs::write(p.output(), b"old").unwrap();
        fs::write(txt(&p), "古い").unwrap();
        assert_eq!(p.render(), Outcome::Failed);
        assert_eq!(fs::read(p.output()).unwrap(), b"old");
        assert_eq!(fs::read_to_string(txt(&p)).unwrap(), "古い");
        assert!(!p.dir.join("output.chapters.txt.tmp").exists());
    }

    #[test]
    fn failed_mp4_replacement_restores_the_chapters_txt() {
        if skip() {
            return;
        }
        // output.mp4 がフォルダ → 検証は通るが、最後の mp4 の置き換えに失敗する
        let p = project(TWO_CHAPTERS, &[("S01.png", Asset::Png(RED))], 30, "");
        fs::create_dir(p.output()).unwrap();
        fs::write(txt(&p), "古い").unwrap();
        assert_eq!(p.render(), Outcome::Failed, "{}", p.log());
        assert!(p.output().is_dir());
        assert_eq!(fs::read_to_string(txt(&p)).unwrap(), "古い");
        assert!(p.log().contains("置き換えられません"), "{}", p.log());
    }
}
