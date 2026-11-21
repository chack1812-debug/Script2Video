//! シーン間の切替(transition)の型と、行からの切り出し・解析。

/// ffmpeg の xfade が持つ切替効果(`ffmpeg -h filter=xfade` の順。`custom` と `cut` は含めない)。
pub const XFADE_EFFECTS: &[&str] = &[
    "fade",
    "wipeleft",
    "wiperight",
    "wipeup",
    "wipedown",
    "slideleft",
    "slideright",
    "slideup",
    "slidedown",
    "circlecrop",
    "rectcrop",
    "distance",
    "fadeblack",
    "fadewhite",
    "radial",
    "smoothleft",
    "smoothright",
    "smoothup",
    "smoothdown",
    "circleopen",
    "circleclose",
    "vertopen",
    "vertclose",
    "horzopen",
    "horzclose",
    "dissolve",
    "pixelize",
    "diagtl",
    "diagtr",
    "diagbl",
    "diagbr",
    "hlslice",
    "hrslice",
    "vuslice",
    "vdslice",
    "hblur",
    "fadegrays",
    "wipetl",
    "wipetr",
    "wipebl",
    "wipebr",
    "squeezeh",
    "squeezev",
    "zoomin",
    "fadefast",
    "fadeslow",
    "hlwind",
    "hrwind",
    "vuwind",
    "vdwind",
    "coverleft",
    "coverright",
    "coverup",
    "coverdown",
    "revealleft",
    "revealright",
    "revealup",
    "revealdown",
];

/// 効果つきの切替。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Transition {
    pub effect: String,
    /// `pixelize` のブロックサイズ。
    pub size: Option<u32>,
    /// 切替で経由する色(RGB)。
    pub color: Option<[u8; 3]>,
    pub duration_ms: i64,
}

/// 切替の指定。`Cut` は効果なしの切り替え。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum TransitionSpec {
    Cut,
    Effect(Transition),
}

const KEY: &str = "transition=";

/// 行の引数部分から、`transition=` で始まる最初の語を探し、
/// (その手前, 切替部分の文字列) を返す。末尾の `style=` 語は切替に含めない。無ければ (入力, None)。
pub fn split_clause(arg: &str) -> (&str, Option<&str>) {
    for (i, _) in arg.match_indices(KEY) {
        let at_word_start = arg[..i].chars().next_back().is_none_or(char::is_whitespace);
        if !at_word_start {
            continue;
        }
        let before = arg[..i].trim_end();
        let mut clause = arg[i + KEY.len()..].trim();
        if let Some(pos) = clause.rfind(char::is_whitespace) {
            if clause[pos..].trim_start().starts_with("style=") {
                clause = clause[..pos].trim_end();
            }
        } else if clause.starts_with("style=") {
            clause = "";
        }
        return (before, Some(clause));
    }
    (arg, None)
}

fn is_ascii_uint(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_color(s: &str) -> Result<[u8; 3], String> {
    let hex = &s[1..];
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("色は #RRGGBB の形式で指定してください: {s}"));
    }
    let v = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
    Ok([v(0), v(2), v(4)])
}

/// `fade 500` / `pixelize 24 600` / `wipeleft #ff0000 800` / `cut` を解析する。
pub fn parse_clause(clause: &str) -> Result<TransitionSpec, String> {
    let tokens: Vec<&str> = clause.split_whitespace().collect();
    let Some((&effect, rest)) = tokens.split_first() else {
        return Err("切替の効果名がありません".to_string());
    };
    if effect == "cut" {
        return if rest.is_empty() {
            Ok(TransitionSpec::Cut)
        } else {
            Err("cut には引数を付けられません".to_string())
        };
    }
    if !XFADE_EFFECTS.contains(&effect) {
        return Err(format!("未知の切替効果です: {effect}"));
    }
    let Some((&dur, options)) = rest.split_last() else {
        return Err("切替の時間(ミリ秒)がありません".to_string());
    };
    if !is_ascii_uint(dur) {
        return Err(format!(
            "切替の時間は半角数字のミリ秒で指定してください: {dur}"
        ));
    }
    let duration_ms: i64 = dur
        .parse()
        .map_err(|_| format!("切替の時間が大きすぎます: {dur}"))?;
    if duration_ms <= 0 {
        return Err("切替の時間は 1 ミリ秒以上にしてください".to_string());
    }
    let mut size = None;
    let mut color = None;
    for &opt in options {
        if opt.starts_with('#') {
            if color.is_some() {
                return Err("色は 1 つだけ指定できます".to_string());
            }
            color = Some(parse_color(opt)?);
        } else if is_ascii_uint(opt) {
            if effect != "pixelize" {
                return Err(format!("サイズを指定できるのは pixelize だけです: {opt}"));
            }
            if size.is_some() {
                return Err("サイズは 1 つだけ指定できます".to_string());
            }
            let n = opt
                .parse::<u32>()
                .map_err(|_| format!("サイズが大きすぎます: {opt}"))?;
            if n == 0 {
                return Err("pixelize のサイズは 1 以上にしてください".to_string());
            }
            size = Some(n);
        } else {
            return Err(format!("切替の引数を解釈できません: {opt}"));
        }
    }
    Ok(TransitionSpec::Effect(Transition {
        effect: effect.to_string(),
        size,
        color,
        duration_ms,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eff(effect: &str, size: Option<u32>, color: Option<[u8; 3]>, ms: i64) -> TransitionSpec {
        TransitionSpec::Effect(Transition {
            effect: effect.to_string(),
            size,
            color,
            duration_ms: ms,
        })
    }

    #[test]
    fn 基本の解析() {
        assert_eq!(parse_clause("fade 500"), Ok(eff("fade", None, None, 500)));
        assert_eq!(
            parse_clause("pixelize 24 600").unwrap(),
            eff("pixelize", Some(24), None, 600)
        );
        assert_eq!(
            parse_clause("wipeleft #ff0000 800").unwrap(),
            eff("wipeleft", None, Some([255, 0, 0]), 800)
        );
        assert_eq!(
            parse_clause("pixelize 24 #000000 600").unwrap(),
            eff("pixelize", Some(24), Some([0, 0, 0]), 600)
        );
        assert_eq!(
            parse_clause("fade #FfA500 10").unwrap(),
            eff("fade", None, Some([255, 165, 0]), 10)
        );
    }

    #[test]
    fn cut_の解析() {
        assert_eq!(parse_clause("cut"), Ok(TransitionSpec::Cut));
        assert!(parse_clause("cut 500").is_err());
    }

    #[test]
    fn 不正な切替はエラー() {
        for s in [
            "wipeleft #ff0000 24 800",
            "foo 500",
            "fade",
            "",
            "fade 0",
            "fade -5",
            "fade 5x",
            "fade ５００",
            "pixelize 24 32 600",
            "fade #ff0000 #00ff00 500",
            "fade #ff00 500",
            "fade #gg0000 500",
            "a 1 transition=y 2",
            "fade 99999999999999999999",
        ] {
            assert!(parse_clause(s).is_err(), "エラーのはず: {s:?}");
        }
        assert!(parse_clause("x 1 transition=y 2").is_err());
    }

    #[test]
    fn pixelize_のサイズ_0_はエラー() {
        let e = parse_clause("pixelize 0 600").unwrap_err();
        assert!(e.contains("pixelize") && e.contains("1 以上"), "{e}");
        assert!(parse_clause("pixelize 1 600").is_ok());
    }

    #[test]
    fn 効果名は58個で_custom_と_cut_を含まない() {
        assert_eq!(XFADE_EFFECTS.len(), 58);
        assert_eq!(XFADE_EFFECTS[0], "fade");
        assert_eq!(XFADE_EFFECTS[57], "revealdown");
        assert!(!XFADE_EFFECTS.contains(&"custom"));
        assert!(!XFADE_EFFECTS.contains(&"cut"));
    }

    #[test]
    fn 行から切り出す() {
        assert_eq!(
            split_clause("港の朝 transition=fade 800"),
            ("港の朝", Some("fade 800"))
        );
        assert_eq!(
            split_clause("港の朝 transition=fade 800 style=subtitle"),
            ("港の朝", Some("fade 800"))
        );
        assert_eq!(
            split_clause("transition=wipeleft 500"),
            ("", Some("wipeleft 500"))
        );
        assert_eq!(split_clause("港の朝"), ("港の朝", None));
        assert_eq!(
            split_clause("a transition=x 1 transition=y 2"),
            ("a", Some("x 1 transition=y 2"))
        );
        assert_eq!(split_clause("a transition=cut style=x"), ("a", Some("cut")));
    }
}
