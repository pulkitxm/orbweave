use crate::types::{Key, Modifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub key: String,
    pub code: String,
    pub virtual_key: u16,
    pub text: Option<String>,
    pub shift: bool,
}

pub const MODIFIER_ALT: u8 = 1;
pub const MODIFIER_CONTROL: u8 = 2;
pub const MODIFIER_SHIFT: u8 = 8;

const SYMBOLS: [(char, char, &str, u16); 11] = [
    ('-', '_', "Minus", 0xBD),
    ('=', '+', "Equal", 0xBB),
    ('[', '{', "BracketLeft", 0xDB),
    (']', '}', "BracketRight", 0xDD),
    ('\\', '|', "Backslash", 0xDC),
    (';', ':', "Semicolon", 0xBA),
    ('\'', '"', "Quote", 0xDE),
    (',', '<', "Comma", 0xBC),
    ('.', '>', "Period", 0xBE),
    ('/', '?', "Slash", 0xBF),
    ('`', '~', "Backquote", 0xC0),
];

const SHIFTED_DIGITS: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];

const NAMED: [(&str, &str, &str, u16, Option<&str>); 14] = [
    ("Enter", "Enter", "Enter", 0x0D, Some("\r")),
    ("Tab", "Tab", "Tab", 0x09, None),
    ("Space", " ", "Space", 0x20, Some(" ")),
    ("Backspace", "Backspace", "Backspace", 0x08, None),
    ("Escape", "Escape", "Escape", 0x1B, None),
    ("Delete", "Delete", "Delete", 0x2E, None),
    ("Home", "Home", "Home", 0x24, None),
    ("End", "End", "End", 0x23, None),
    ("PageUp", "PageUp", "PageUp", 0x21, None),
    ("PageDown", "PageDown", "PageDown", 0x22, None),
    ("ArrowLeft", "ArrowLeft", "ArrowLeft", 0x25, None),
    ("ArrowUp", "ArrowUp", "ArrowUp", 0x26, None),
    ("ArrowRight", "ArrowRight", "ArrowRight", 0x27, None),
    ("ArrowDown", "ArrowDown", "ArrowDown", 0x28, None),
];

fn canonical_name(name: &str) -> &str {
    match name {
        "Return" => "Enter",
        "Esc" => "Escape",
        " " => "Space",
        other => other,
    }
}

fn function_key(name: &str) -> Option<u16> {
    let number: u16 = name.strip_prefix('F')?.parse().ok()?;
    (1..=12).contains(&number).then_some(0x70 + number - 1)
}

pub fn char_press(c: char) -> Option<KeyPress> {
    let press =
        |key: String, code: String, virtual_key: u16, shift: bool| KeyPress { text: Some(key.clone()), key, code, virtual_key, shift };
    if c.is_ascii_lowercase() {
        return Some(press(c.to_string(), format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u16, false));
    }
    if c.is_ascii_uppercase() {
        return Some(press(c.to_string(), format!("Key{c}"), c as u16, true));
    }
    if c.is_ascii_digit() {
        return Some(press(c.to_string(), format!("Digit{c}"), c as u16, false));
    }
    if let Some(index) = SHIFTED_DIGITS.iter().position(|&s| s == c) {
        return Some(press(c.to_string(), format!("Digit{index}"), 0x30 + index as u16, true));
    }
    for (plain, shifted, code, virtual_key) in SYMBOLS {
        if c == plain || c == shifted {
            return Some(press(c.to_string(), code.to_string(), virtual_key, c == shifted));
        }
    }
    match c {
        ' ' => named_press("Space"),
        '\n' | '\r' => named_press("Enter"),
        '\t' => named_press("Tab"),
        _ => None,
    }
}

pub fn named_press(name: &str) -> Option<KeyPress> {
    let name = canonical_name(name);
    if let Some(virtual_key) = function_key(name) {
        return Some(KeyPress { key: name.to_string(), code: name.to_string(), virtual_key, text: None, shift: false });
    }
    NAMED.iter().find(|entry| entry.0 == name).map(|&(_, key, code, virtual_key, text)| KeyPress {
        key: key.to_string(),
        code: code.to_string(),
        virtual_key,
        text: text.map(str::to_string),
        shift: false,
    })
}

pub fn key_press(key: Key, modifiers: Modifiers) -> Option<KeyPress> {
    let mut press = match key {
        Key::Char(c) => {
            let typed = if modifiers.shift && c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c };
            char_press(typed)?
        }
        Key::Named(name) => named_press(name)?,
    };
    press.shift |= modifiers.shift;
    if primary(modifiers) || modifiers.alt {
        press.text = None;
    }
    Some(press)
}

pub fn primary(modifiers: Modifiers) -> bool {
    modifiers.control || modifiers.meta
}

pub fn modifier_mask(modifiers: Modifiers, shift: bool) -> u8 {
    let mut mask = 0;
    if modifiers.alt {
        mask |= MODIFIER_ALT;
    }
    if primary(modifiers) {
        mask |= MODIFIER_CONTROL;
    }
    if shift || modifiers.shift {
        mask |= MODIFIER_SHIFT;
    }
    mask
}

pub fn shortcut_virtual_key(key: &str) -> Option<u16> {
    if key == "Plus" {
        return Some(0xBB);
    }
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let c = c.to_ascii_lowercase();
        return char_press(c).map(|press| press.virtual_key);
    }
    named_press(key).map(|press| press.virtual_key)
}

pub fn shortcut_implies_shift(key: &str) -> bool {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_ascii_alphabetic() => char_press(c).is_some_and(|press| press.shift),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_symbols_have_dom_codes_and_virtual_keys() {
        let a = char_press('a').unwrap_or_else(|| panic!("a"));
        assert_eq!((a.key.as_str(), a.code.as_str(), a.virtual_key, a.shift), ("a", "KeyA", 0x41, false));
        let upper = char_press('X').unwrap_or_else(|| panic!("X"));
        assert_eq!((upper.code.as_str(), upper.virtual_key, upper.shift), ("KeyX", 0x58, true));
        let bang = char_press('!').unwrap_or_else(|| panic!("!"));
        assert_eq!((bang.code.as_str(), bang.virtual_key, bang.shift, bang.text.as_deref()), ("Digit1", 0x31, true, Some("!")));
        let question = char_press('?').unwrap_or_else(|| panic!("?"));
        assert_eq!((question.code.as_str(), question.virtual_key, question.shift), ("Slash", 0xBF, true));
        assert_eq!(char_press('\n').map(|p| (p.key, p.text)), Some(("Enter".to_string(), Some("\r".to_string()))));
        assert_eq!(char_press('é'), None);
    }

    #[test]
    fn named_keys_and_aliases() {
        assert_eq!(named_press("Backspace").map(|p| (p.virtual_key, p.text)), Some((0x08, None)));
        assert_eq!(named_press("Esc").map(|p| p.key), Some("Escape".to_string()));
        assert_eq!(named_press("Return").map(|p| p.virtual_key), Some(0x0D));
        assert_eq!(named_press("F1").map(|p| p.virtual_key), Some(0x70));
        assert_eq!(named_press("F12").map(|p| p.virtual_key), Some(0x7B));
        assert_eq!(named_press("F13"), None);
        assert_eq!(named_press("Space").map(|p| (p.key, p.text)), Some((" ".to_string(), Some(" ".to_string()))));
        assert_eq!(named_press("Nope"), None);
    }

    #[test]
    fn modifiers_drop_text_and_map_meta_to_control() {
        let meta = Modifiers { meta: true, ..Modifiers::default() };
        let press = key_press(Key::Char('a'), meta).unwrap_or_else(|| panic!("press"));
        assert_eq!(press.text, None);
        assert_eq!(modifier_mask(meta, press.shift), MODIFIER_CONTROL);
        let shifted = key_press(Key::Char('a'), Modifiers { shift: true, ..Modifiers::default() }).unwrap_or_else(|| panic!("shift"));
        assert_eq!((shifted.key.as_str(), shifted.text.as_deref(), shifted.shift), ("A", Some("A"), true));
        assert_eq!(modifier_mask(Modifiers { alt: true, ..Modifiers::default() }, true), MODIFIER_ALT | MODIFIER_SHIFT);
    }

    #[test]
    fn shortcut_keys_resolve_to_virtual_keys() {
        assert_eq!(shortcut_virtual_key("T"), Some(0x54));
        assert_eq!(shortcut_virtual_key("t"), Some(0x54));
        assert_eq!(shortcut_virtual_key(","), Some(0xBC));
        assert_eq!(shortcut_virtual_key("Plus"), Some(0xBB));
        assert_eq!(shortcut_virtual_key("ArrowLeft"), Some(0x25));
        assert_eq!(shortcut_virtual_key("F5"), Some(0x74));
        assert_eq!(shortcut_virtual_key("Unknown"), None);
        assert!(shortcut_implies_shift("?"));
        assert!(!shortcut_implies_shift("T"));
        assert!(!shortcut_implies_shift("Plus"));
    }
}
