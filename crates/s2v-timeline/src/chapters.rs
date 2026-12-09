//! チャプター一覧の解決と、YouTube 説明欄テキスト・ffmetadata・警告の生成(純関数)。

use crate::Timeline;

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub start_ms: i64,
    pub title: String,
}

/// 動画のチャプター一覧と警告を返す。`tl.chapters` が優先、無ければ `auto` でシーンごと。
/// 開始が `duration_ms` 以上のものと、同じ開始時刻の後のものは警告して落とす。
pub fn resolve_chapters(tl: &Timeline, auto: bool) -> (Vec<Chapter>, Vec<String>) {
    let raw: Vec<Chapter> = if !tl.chapters.is_empty() {
        tl.chapters
            .iter()
            .map(|c| Chapter {
                start_ms: c.start_ms,
                title: c.title.clone(),
            })
            .collect()
    } else if auto {
        tl.scenes
            .iter()
            .map(|s| Chapter {
                start_ms: s.start_ms,
                title: s.name.clone().unwrap_or_else(|| s.id.clone()),
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut out: Vec<Chapter> = Vec::new();
    let mut warnings = Vec::new();
    for c in raw {
        if c.start_ms >= tl.duration_ms {
            warnings.push(format!(
                "チャプター「{}」は動画の長さ以降({})なので無視しました",
                c.title,
                mmss(c.start_ms)
            ));
        } else if out.last().is_some_and(|p| p.start_ms == c.start_ms) {
            warnings.push(format!(
                "チャプター「{}」は直前と同じ開始時刻({})なので無視しました",
                c.title,
                mmss(c.start_ms)
            ));
        } else {
            out.push(c);
        }
    }
    (out, warnings)
}

/// 開始時刻(ms)を `m:ss`、1 時間以上は `h:mm:ss` にする(秒未満は切り捨て)。
fn mmss(ms: i64) -> String {
    let t = ms.max(0) / 1000;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{}:{s:02}", t / 60)
    }
}

/// YouTube の説明欄に貼る `m:ss 題名` の行(各行は改行で終わる)。
pub fn youtube_text(chapters: &[Chapter]) -> String {
    chapters
        .iter()
        .map(|c| format!("{} {}\n", mmss(c.start_ms), c.title))
        .collect()
}

/// ffmpeg の `-i` に渡す ffmetadata(チャプター)。END は次の開始、最後は `duration_ms`。
pub fn ffmetadata(chapters: &[Chapter], duration_ms: i64) -> String {
    let mut out = String::from(";FFMETADATA1\n");
    for (k, c) in chapters.iter().enumerate() {
        let end = chapters.get(k + 1).map_or(duration_ms, |n| n.start_ms);
        let mut title = String::new();
        for ch in c.title.chars() {
            if matches!(ch, '=' | ';' | '#' | '\\' | '\n') {
                title.push('\\');
            }
            title.push(ch);
        }
        out.push_str(&format!(
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={end}\ntitle={title}\n",
            c.start_ms
        ));
    }
    out
}

/// YouTube がチャプターとして認識する条件(先頭が 0:00・3 つ以上・各 10 秒以上)の警告。
pub fn youtube_warnings(chapters: &[Chapter], duration_ms: i64) -> Vec<String> {
    let mut w = Vec::new();
    let Some(first) = chapters.first() else {
        return w;
    };
    if first.start_ms != 0 {
        w.push("YouTube のチャプターは先頭が 0:00 である必要があります".to_string());
    }
    if chapters.len() < 3 {
        w.push("YouTube のチャプターは 3 つ以上必要です".to_string());
    }
    let short = chapters.iter().enumerate().any(|(k, c)| {
        let end = chapters.get(k + 1).map_or(duration_ms, |n| n.start_ms);
        end - c.start_ms < 10_000
    });
    if short {
        w.push("YouTube のチャプターは各 10 秒以上必要です(短いチャプターがあります)".to_string());
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChapterEntry, Normalize, SceneEntry};

    fn ch(start_ms: i64, title: &str) -> Chapter {
        Chapter {
            start_ms,
            title: title.into(),
        }
    }

    fn scene(id: &str, name: Option<&str>, index: usize, start_ms: i64, end_ms: i64) -> SceneEntry {
        SceneEntry {
            id: id.into(),
            name: name.map(String::from),
            index,
            silent: false,
            start_ms,
            end_ms,
            cuts: vec![],
            notes: vec![],
            style: None,
        }
    }

    fn tl(duration_ms: i64) -> Timeline {
        Timeline {
            schema_version: 3,
            script: "x.txt".into(),
            script_sha256: "a".repeat(64),
            audio_sha256: "b".repeat(64),
            sample_rate: 48_000,
            duration_ms,
            normalize: Normalize { target_lufs: -16.0 },
            cast: vec![],
            scenes: vec![
                scene("S01", Some("導入"), 0, 0, 4_000),
                scene("S02", None, 1, 4_000, duration_ms),
            ],
            takes: vec![],
            lines: vec![],
            events: vec![],
            chapters: vec![],
        }
    }

    fn entry(title: &str, start_ms: i64) -> ChapterEntry {
        ChapterEntry {
            title: title.into(),
            start_ms,
        }
    }

    #[test]
    fn youtube_text_formats_per_line() {
        let v = [ch(0, "始まり"), ch(65_000, "港"), ch(3_723_000, "終わり")];
        assert_eq!(youtube_text(&v), "0:00 始まり\n1:05 港\n1:02:03 終わり\n");
        assert_eq!(youtube_text(&[ch(999, "a")]), "0:00 a\n");
    }

    #[test]
    fn ffmetadata_escapes_and_chains_ends() {
        let out = ffmetadata(&[ch(0, r"a=b;c#d\e"), ch(5_000, "B")], 9_000);
        let expected = [
            ";FFMETADATA1",
            "[CHAPTER]",
            "TIMEBASE=1/1000",
            "START=0",
            "END=5000",
            r"title=a\=b\;c\#d\\e",
            "[CHAPTER]",
            "TIMEBASE=1/1000",
            "START=5000",
            "END=9000",
            "title=B",
            "",
        ]
        .join("\n");
        assert_eq!(out, expected);
        assert!(ffmetadata(&[ch(0, "x\ny")], 1).contains("title=x\\\ny\n"));
    }

    #[test]
    fn resolve_prefers_explicit_chapters() {
        let mut t = tl(9_000);
        t.chapters = vec![entry("A", 0), entry("B", 3_000)];
        let (v, w) = resolve_chapters(&t, true);
        assert_eq!(v, vec![ch(0, "A"), ch(3_000, "B")]);
        assert!(w.is_empty());
    }

    #[test]
    fn resolve_auto_uses_scenes_with_name_or_id() {
        let (v, w) = resolve_chapters(&tl(9_000), true);
        assert_eq!(v, vec![ch(0, "導入"), ch(4_000, "S02")]);
        assert!(w.is_empty());
    }

    #[test]
    fn resolve_without_chapters_or_auto_is_empty() {
        let (v, w) = resolve_chapters(&tl(9_000), false);
        assert!(v.is_empty() && w.is_empty());
    }

    #[test]
    fn resolve_drops_chapter_at_duration_with_warning() {
        let mut t = tl(9_000);
        t.chapters = vec![entry("A", 0), entry("B", 9_000)];
        let (v, w) = resolve_chapters(&t, false);
        assert_eq!(v, vec![ch(0, "A")]);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("B"), "{w:?}");
    }

    #[test]
    fn resolve_keeps_first_of_same_start_with_warning() {
        let mut t = tl(9_000);
        t.chapters = vec![entry("A", 0), entry("B", 0), entry("C", 2_000)];
        let (v, w) = resolve_chapters(&t, false);
        assert_eq!(v, vec![ch(0, "A"), ch(2_000, "C")]);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("B"), "{w:?}");
    }

    #[test]
    fn youtube_warnings_check_three_conditions() {
        let ok = [ch(0, "a"), ch(10_000, "b"), ch(20_000, "c")];
        assert!(youtube_warnings(&ok, 30_000).is_empty());
        assert!(youtube_warnings(&[], 30_000).is_empty());
        let not_zero = [ch(1_000, "a"), ch(11_000, "b"), ch(21_000, "c")];
        assert_eq!(youtube_warnings(&not_zero, 40_000).len(), 1);
        let two = [ch(0, "a"), ch(10_000, "b")];
        assert_eq!(youtube_warnings(&two, 30_000).len(), 1);
        let short = [ch(0, "a"), ch(10_000, "b"), ch(19_000, "c")];
        let w = youtube_warnings(&short, 30_000);
        assert_eq!(w.len(), 1, "{w:?}");
        // 最後のチャプターも duration までで 10 秒未満なら警告
        let short_last = [ch(0, "a"), ch(10_000, "b"), ch(20_000, "c")];
        assert_eq!(youtube_warnings(&short_last, 29_000).len(), 1);
    }
}
