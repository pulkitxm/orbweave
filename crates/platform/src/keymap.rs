use crate::types::{Key, Modifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyStroke {
    pub code: u16,
    pub characters: String,
    pub unmodified: String,
    pub shift: bool,
}

const LETTER_CODES: [u16; 26] = [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];

const DIGIT_CODES: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];

const SYMBOLS: [(char, char, u16); 11] = [
    ('-', '_', 27),
    ('=', '+', 24),
    ('[', '{', 33),
    (']', '}', 30),
    ('\\', '|', 42),
    (';', ':', 41),
    ('\'', '"', 39),
    (',', '<', 43),
    ('.', '>', 47),
    ('/', '?', 44),
    ('`', '~', 50),
];

const SHIFTED_DIGITS: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];

const FUNCTION_KEY_CODES: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];

pub fn char_key(c: char) -> Option<(u16, char, bool)> {
    if c.is_ascii_lowercase() {
        return Some((LETTER_CODES[(c as u8 - b'a') as usize], c, false));
    }
    if c.is_ascii_uppercase() {
        let lower = c.to_ascii_lowercase();
        return Some((LETTER_CODES[(lower as u8 - b'a') as usize], lower, true));
    }
    if c.is_ascii_digit() {
        return Some((DIGIT_CODES[(c as u8 - b'0') as usize], c, false));
    }
    if let Some(index) = SHIFTED_DIGITS.iter().position(|&s| s == c) {
        return Some((DIGIT_CODES[index], (b'0' + index as u8) as char, true));
    }
    for (plain, shifted, code) in SYMBOLS {
        if c == plain {
            return Some((code, plain, false));
        }
        if c == shifted {
            return Some((code, plain, true));
        }
    }
    match c {
        ' ' => Some((49, ' ', false)),
        '\n' | '\r' => Some((36, '\r', false)),
        '\t' => Some((48, '\t', false)),
        _ => None,
    }
}

fn function_key_number(name: &str) -> Option<u32> {
    let number: u32 = name.strip_prefix('F')?.parse().ok()?;
    (1..=12).contains(&number).then_some(number)
}

pub fn named_key(name: &str) -> Option<(u16, char)> {
    if let Some(number) = function_key_number(name) {
        let character = char::from_u32(0xF703 + number)?;
        return Some((FUNCTION_KEY_CODES[(number - 1) as usize], character));
    }
    let entry = match name {
        "Enter" | "Return" => (36, '\r'),
        "Tab" => (48, '\t'),
        "Space" | " " => (49, ' '),
        "Backspace" => (51, '\u{7f}'),
        "Escape" | "Esc" => (53, '\u{1b}'),
        "Delete" => (117, '\u{F728}'),
        "Home" => (115, '\u{F729}'),
        "End" => (119, '\u{F72B}'),
        "PageUp" => (116, '\u{F72C}'),
        "PageDown" => (121, '\u{F72D}'),
        "ArrowLeft" => (123, '\u{F702}'),
        "ArrowRight" => (124, '\u{F703}'),
        "ArrowDown" => (125, '\u{F701}'),
        "ArrowUp" => (126, '\u{F700}'),
        _ => return None,
    };
    Some(entry)
}

pub fn key_stroke(key: Key, modifiers: Modifiers) -> Option<KeyStroke> {
    match key {
        Key::Char(c) => {
            let (code, base, implied_shift) = char_key(c)?;
            let shift = implied_shift || modifiers.shift;
            let typed = if modifiers.shift && c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c };
            Some(KeyStroke { code, characters: typed.to_string(), unmodified: base.to_string(), shift })
        }
        Key::Named(name) => {
            let (code, character) = named_key(name)?;
            Some(KeyStroke { code, characters: character.to_string(), unmodified: character.to_string(), shift: modifiers.shift })
        }
    }
}

pub fn menu_key_equivalent(key: &str) -> Option<String> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(c.to_lowercase().collect());
    }
    if key == "Backspace" {
        return Some('\u{8}'.to_string());
    }
    if key == "Plus" {
        return Some("+".to_string());
    }
    named_key(key).map(|(_, character)| character.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_symbols_map_to_ansi_codes() {
        assert_eq!(char_key('a'), Some((0, 'a', false)));
        assert_eq!(char_key('X'), Some((7, 'x', true)));
        assert_eq!(char_key('0'), Some((29, '0', false)));
        assert_eq!(char_key('!'), Some((18, '1', true)));
        assert_eq!(char_key('?'), Some((44, '/', true)));
        assert_eq!(char_key('-'), Some((27, '-', false)));
        assert_eq!(char_key('\n'), Some((36, '\r', false)));
        assert_eq!(char_key('é'), None);
    }

    #[test]
    fn named_keys_use_function_key_characters() {
        assert_eq!(named_key("Enter"), Some((36, '\r')));
        assert_eq!(named_key("ArrowUp"), Some((126, '\u{F700}')));
        assert_eq!(named_key("F1"), Some((122, '\u{F704}')));
        assert_eq!(named_key("F12"), Some((111, '\u{F70F}')));
        assert_eq!(named_key("F13"), None);
        assert_eq!(named_key("Nope"), None);
    }

    #[test]
    fn strokes_carry_shift_and_base_characters() {
        let shifted = key_stroke(Key::Char('a'), Modifiers { shift: true, ..Modifiers::default() });
        assert_eq!(shifted, Some(KeyStroke { code: 0, characters: "A".into(), unmodified: "a".into(), shift: true }));
        let plus = key_stroke(Key::Char('+'), Modifiers::default()).map(|s| (s.code, s.shift));
        assert_eq!(plus, Some((24, true)));
        let enter = key_stroke(Key::Named("Enter"), Modifiers::default()).map(|s| s.characters);
        assert_eq!(enter.as_deref(), Some("\r"));
    }

    #[test]
    fn menu_equivalents_are_lowercase_or_function_keys() {
        assert_eq!(menu_key_equivalent("T").as_deref(), Some("t"));
        assert_eq!(menu_key_equivalent(",").as_deref(), Some(","));
        assert_eq!(menu_key_equivalent("Backspace").as_deref(), Some("\u{8}"));
        assert_eq!(menu_key_equivalent("ArrowLeft").as_deref(), Some("\u{F702}"));
        assert_eq!(menu_key_equivalent("Plus").as_deref(), Some("+"));
        assert_eq!(menu_key_equivalent("Unknown"), None);
    }
}
