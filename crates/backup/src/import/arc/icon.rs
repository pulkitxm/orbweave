use serde_json::Value;

const MAX_ICON_CHARS: usize = 16;

const NAMED: &[(&str, &str)] = &[
    ("airplane", "\u{2708}\u{fe0f}"),
    ("bag", "\u{1f6cd}\u{fe0f}"),
    ("bandage", "\u{1fa79}"),
    ("barbell", "\u{1f3cb}\u{fe0f}"),
    ("baseball", "\u{26be}"),
    ("bed", "\u{1f6cf}\u{fe0f}"),
    ("bonfire", "\u{1f525}"),
    ("book", "\u{1f4d6}"),
    ("bookmark", "\u{1f516}"),
    ("bulb", "\u{1f4a1}"),
    ("calendar", "\u{1f4c5}"),
    ("chatBubbleEllipses", "\u{1f4ac}"),
    ("checkbox", "\u{2705}"),
    ("cloud", "\u{2601}\u{fe0f}"),
    ("cloudOutline", "\u{2601}\u{fe0f}"),
    ("code", "\u{1f4bb}"),
    ("colorPalette", "\u{1f3a8}"),
    ("colorPallete", "\u{1f3a8}"),
    ("construction", "\u{1f527}"),
    ("document", "\u{1f4c4}"),
    ("egg", "\u{1f95a}"),
    ("ellipse", "\u{26ab}"),
    ("fileTrayFull", "\u{1f4e5}"),
    ("flag", "\u{1f6a9}"),
    ("flash", "\u{26a1}"),
    ("folder", "\u{1f4c1}"),
    ("gift", "\u{1f381}"),
    ("heart", "\u{2764}\u{fe0f}"),
    ("leaf", "\u{1f343}"),
    ("mail", "\u{1f4e7}"),
    ("map", "\u{1f5fa}\u{fe0f}"),
    ("medical", "\u{1f3e5}"),
    ("moon", "\u{1f319}"),
    ("musicalNote", "\u{1f3b5}"),
    ("notifications", "\u{1f514}"),
    ("paw", "\u{1f43e}"),
    ("people", "\u{1f465}"),
    ("pizza", "\u{1f355}"),
    ("planet", "\u{1fa90}"),
    ("receipt", "\u{1f9fe}"),
    ("restaurant", "\u{1f374}"),
    ("rss", "\u{1f4e1}"),
    ("search", "\u{1f50d}"),
    ("server", "\u{1f5c4}\u{fe0f}"),
    ("skull", "\u{1f480}"),
    ("square", "\u{2b1b}"),
    ("star", "\u{2b50}"),
    ("sunny", "\u{2600}\u{fe0f}"),
    ("terminal", "\u{2328}\u{fe0f}"),
    ("thumbsUp", "\u{1f44d}"),
    ("train", "\u{1f686}"),
    ("triangle", "\u{1f53a}"),
    ("video", "\u{1f3a5}"),
];

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn named(name: &str) -> Option<String> {
    NAMED.iter().find(|(known, _)| *known == name).map(|(_, emoji)| (*emoji).to_owned())
}

fn emoji(value: Option<&Value>) -> Option<String> {
    if let Some(code) = value.and_then(Value::as_u64) {
        return u32::try_from(code).ok().and_then(char::from_u32).filter(|c| !c.is_control() && !c.is_whitespace()).map(String::from);
    }
    text(value).filter(|s| s.chars().count() <= MAX_ICON_CHARS).map(str::to_owned)
}

pub fn icon(space: &Value) -> String {
    let Some(kind) = space.get("customInfo").and_then(|info| info.get("iconType")) else { return String::new() };
    emoji(kind.get("emoji_v2"))
        .or_else(|| emoji(kind.get("emoji")))
        .or_else(|| [kind.get("icon"), kind.get("symbol"), Some(kind)].into_iter().find_map(|name| named(text(name)?)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(kind: Value) -> String {
        icon(&json!({ "customInfo": { "iconType": kind } }))
    }

    #[test]
    fn emoji_win_over_names_in_every_encoding() {
        assert_eq!(read(json!({ "emoji_v2": "\u{1f52c}", "emoji": 128188, "icon": "star" })), "\u{1f52c}");
        assert_eq!(read(json!({ "emoji": 128188 })), "\u{1f4bc}");
        assert_eq!(read(json!({ "emoji": "\u{1f3e0}" })), "\u{1f3e0}");
    }

    #[test]
    fn known_names_map_and_unknown_ones_stay_empty() {
        assert_eq!(read(json!({ "icon": "star" })), "\u{2b50}");
        assert_eq!(read(json!({ "icon": "video" })), "\u{1f3a5}");
        assert_eq!(read(json!({ "symbol": "heart" })), "\u{2764}\u{fe0f}");
        assert_eq!(read(json!("moon")), "\u{1f319}");
        for unknown in [json!({ "icon": "some-future-glyph" }), json!({ "icon": 7 }), json!({}), json!(null), json!([])] {
            assert_eq!(read(unknown), "");
        }
        assert_eq!(icon(&json!({})), "");
    }

    #[test]
    fn broken_emoji_are_ignored() {
        for broken in [json!(-1), json!(0), json!(0xd800), json!(u64::MAX), json!(1.5), json!("x".repeat(MAX_ICON_CHARS + 1))] {
            assert_eq!(read(json!({ "emoji": broken })), "");
        }
    }
}
