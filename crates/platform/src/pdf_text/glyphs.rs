use std::collections::HashMap;
use std::sync::OnceLock;

use super::glyph_names::NAMES;

const MAX_NAME: usize = 128;
const SIZE_SUFFIXES: [&str; 6] = ["display", "text", "Bigg", "bigg", "Big", "big"];
const LIGATURES: [&str; 7] = ["ff", "fi", "fl", "ffi", "ffl", "st", "st"];

fn table() -> &'static HashMap<&'static str, char> {
    static TABLE: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut words = NAMES.split_ascii_whitespace();
        std::iter::from_fn(|| Some((words.next()?, words.next()?.chars().next()?))).collect()
    })
}

pub(super) fn push_clean(out: &mut String, ch: char) {
    match ch {
        '\t' | '\n' | '\r' | '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{3000}' => out.push(' '),
        '\u{ad}' | '\u{2010}' | '\u{2011}' => out.push('-'),
        '\u{fb00}'..='\u{fb06}' => out.push_str(LIGATURES[ch as usize - 0xfb00]),
        '\u{f0b7}' => out.push('\u{2022}'),
        '\u{f0a7}' => out.push('\u{25aa}'),
        '\u{e000}'..='\u{f8ff}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' => {}
        '\u{feff}' | '\u{fff0}'..='\u{ffff}' => {}
        _ if ch.is_control() => {}
        _ => out.push(ch),
    }
}

fn hex(digits: &str) -> Option<u32> {
    digits.bytes().all(|byte| byte.is_ascii_hexdigit()).then(|| u32::from_str_radix(digits, 16).ok()).flatten()
}

fn by_code(name: &str) -> Option<String> {
    if let Some(digits) = name.strip_prefix("uni").filter(|digits| !digits.is_empty() && digits.len() % 4 == 0 && digits.is_ascii()) {
        let units: Option<Vec<u16>> = digits.as_bytes().chunks(4).map(|unit| Some(hex(std::str::from_utf8(unit).ok()?)? as u16)).collect();
        return String::from_utf16(&units?).ok();
    }
    let digits = name.strip_prefix('u').filter(|digits| (4..=6).contains(&digits.len()))?;
    char::from_u32(hex(digits)?).map(String::from)
}

fn cyrillic(name: &str) -> Option<char> {
    let number: u32 = name.strip_prefix("afii")?.parse().ok()?;
    let code = match number {
        10017..=10022 => 0x410 + number - 10017,
        10023 => 0x401,
        10024..=10049 => 0x416 + number - 10024,
        10050 => 0x490,
        10051..=10061 => 0x402 + number - 10051,
        10062 => 0x40e,
        10065..=10070 => 0x430 + number - 10065,
        10071 => 0x451,
        10072..=10097 => 0x436 + number - 10072,
        10098 => 0x491,
        10099..=10109 => 0x452 + number - 10099,
        10110 => 0x45e,
        10145 => 0x40f,
        10193 => 0x45f,
        _ => return None,
    };
    char::from_u32(code)
}

fn component(name: &str) -> Option<String> {
    if name == "space" || name == "nbspace" {
        return Some(" ".into());
    }
    if name.len() == 1 {
        return Some(name.into());
    }
    let known = table().get(name).copied().or_else(|| cyrillic(name)).map(String::from);
    known.or_else(|| by_code(name)).or_else(|| {
        let base = SIZE_SUFFIXES.iter().find_map(|suffix| name.strip_suffix(suffix))?;
        table().get(base).copied().map(String::from)
    })
}

pub(super) fn text_of(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok().filter(|name| (1..=MAX_NAME).contains(&name.len()))?;
    let stem = match name.find('.') {
        Some(0) => return None,
        Some(dot) => &name[..dot],
        None => name,
    };
    let raw = component(stem).or_else(|| if stem.contains('_') { stem.split('_').map(component).collect() } else { None })?;
    let mut clean = String::new();
    raw.chars().for_each(|ch| push_clean(&mut clean, ch));
    (!clean.is_empty()).then_some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_give_their_text() {
        for (name, text) in [
            ("A", "A"),
            ("space", " "),
            ("eacute", "é"),
            ("Lslash", "Ł"),
            ("omega", "ω"),
            ("emdash", "\u{2014}"),
            ("fi", "fi"),
            ("ffi", "ffi"),
            ("f_f_i", "ffi"),
            ("a.sc", "a"),
            ("uni00410042", "AB"),
            ("uni20AC", "€"),
            ("u1F600", "😀"),
            ("afii10017", "А"),
            ("afii10097", "я"),
            ("afii10101", "є"),
            ("summationdisplay", "∑"),
            ("parenleftbig", "("),
        ] {
            assert_eq!(text_of(name.as_bytes()).as_deref(), Some(text), "{name}");
        }
    }

    #[test]
    fn unknown_names_have_no_text() {
        for name in ["", ".notdef", "g123", "uniD800", "uni12", "u110000", "uni+123", "x_nothing", "\u{e9}t\u{e9}"] {
            assert_eq!(text_of(name.as_bytes()), None, "{name}");
        }
        assert_eq!(text_of(&[0xff, 0xfe]), None);
        assert_eq!(text_of("a_".repeat(100).as_bytes()), None);
    }

    #[test]
    fn every_entry_of_the_table_is_a_pair() {
        assert_eq!(NAMES.split_ascii_whitespace().count() % 2, 0);
        for pair in NAMES.split_ascii_whitespace().collect::<Vec<_>>().chunks(2) {
            assert!(pair[0].is_ascii() && pair[0].len() > 1, "{pair:?}");
            assert_eq!(pair[1].chars().count(), 1, "{pair:?}");
        }
    }

    #[test]
    fn text_is_cleaned_of_controls_and_joined_letters() {
        let mut out = String::new();
        "a\u{a0}\u{fb01}\0\u{200b}\u{f0b7}\u{ad}\u{fffd}".chars().for_each(|ch| push_clean(&mut out, ch));
        assert_eq!(out, "a fi\u{2022}-");
    }
}
