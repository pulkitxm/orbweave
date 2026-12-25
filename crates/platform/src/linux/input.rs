use std::fmt::Write;

use crate::keymap::char_key;
use crate::script::js_string_literal;
use crate::types::{Key, Modifiers};

pub(crate) struct KeyInfo {
    pub key: String,
    pub code: String,
    pub key_code: u32,
    pub shift: bool,
}

fn symbol_code(base: char) -> Option<&'static str> {
    let name = match base {
        '-' => "Minus",
        '=' => "Equal",
        '[' => "BracketLeft",
        ']' => "BracketRight",
        '\\' => "Backslash",
        ';' => "Semicolon",
        '\'' => "Quote",
        ',' => "Comma",
        '.' => "Period",
        '/' => "Slash",
        '`' => "Backquote",
        ' ' => "Space",
        '\r' => "Enter",
        '\t' => "Tab",
        _ => return None,
    };
    Some(name)
}

fn symbol_key_code(base: char) -> u32 {
    match base {
        '-' => 189,
        '=' => 187,
        '[' => 219,
        ']' => 221,
        '\\' => 220,
        ';' => 186,
        '\'' => 222,
        ',' => 188,
        '.' => 190,
        '/' => 191,
        '`' => 192,
        ' ' => 32,
        '\r' => 13,
        '\t' => 9,
        _ => 0,
    }
}

pub(crate) fn char_info(c: char) -> Option<KeyInfo> {
    let (_, base, shift) = char_key(c)?;
    let key = match c {
        '\n' | '\r' => "Enter".to_string(),
        '\t' => "Tab".to_string(),
        c => c.to_string(),
    };
    let (code, key_code) = if base.is_ascii_lowercase() {
        (format!("Key{}", base.to_ascii_uppercase()), u32::from(base.to_ascii_uppercase()))
    } else if base.is_ascii_digit() {
        (format!("Digit{base}"), u32::from(base))
    } else {
        (symbol_code(base)?.to_string(), symbol_key_code(base))
    };
    Some(KeyInfo { key, code, key_code, shift })
}

pub(crate) fn named_info(name: &str) -> Option<KeyInfo> {
    let (key, code, key_code) = match name {
        "Enter" | "Return" => ("Enter", "Enter", 13),
        "Tab" => ("Tab", "Tab", 9),
        "Space" | " " => (" ", "Space", 32),
        "Backspace" => ("Backspace", "Backspace", 8),
        "Escape" | "Esc" => ("Escape", "Escape", 27),
        "Delete" => ("Delete", "Delete", 46),
        "Home" => ("Home", "Home", 36),
        "End" => ("End", "End", 35),
        "PageUp" => ("PageUp", "PageUp", 33),
        "PageDown" => ("PageDown", "PageDown", 34),
        "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37),
        "ArrowUp" => ("ArrowUp", "ArrowUp", 38),
        "ArrowRight" => ("ArrowRight", "ArrowRight", 39),
        "ArrowDown" => ("ArrowDown", "ArrowDown", 40),
        _ => {
            let number: u32 = name.strip_prefix('F')?.parse().ok()?;
            if !(1..=12).contains(&number) {
                return None;
            }
            return Some(KeyInfo { key: name.to_string(), code: name.to_string(), key_code: 111 + number, shift: false });
        }
    };
    Some(KeyInfo { key: key.to_string(), code: code.to_string(), key_code, shift: false })
}

pub(crate) fn key_info(key: Key) -> Option<KeyInfo> {
    match key {
        Key::Char(c) => char_info(c),
        Key::Named(name) => named_info(name),
    }
}

pub(crate) fn editing_command(key: Key, modifiers: Modifiers) -> Option<&'static str> {
    if !(modifiers.control || modifiers.meta) || modifiers.alt {
        return None;
    }
    let Key::Char(c) = key else {
        return None;
    };
    let command = match (c.to_ascii_lowercase(), modifiers.shift) {
        ('c', false) => "Copy",
        ('x', false) => "Cut",
        ('v', false) => "Paste",
        ('v', true) => "PasteAsPlainText",
        ('z', false) => "Undo",
        ('z', true) | ('y', false) => "Redo",
        _ => return None,
    };
    Some(command)
}

fn default_action(key: Key, info: &KeyInfo, modifiers: Modifiers) -> String {
    let command = modifiers.control || modifiers.meta;
    if command {
        return match key {
            Key::Char(c) if c.eq_ignore_ascii_case(&'a') => "document.execCommand(\"selectAll\");".to_string(),
            _ => String::new(),
        };
    }
    if modifiers.alt {
        return String::new();
    }
    let extend = if modifiers.shift { "extend" } else { "move" };
    match info.key.as_str() {
        "Backspace" => "document.execCommand(\"delete\");".to_string(),
        "Delete" => "document.execCommand(\"forwardDelete\");".to_string(),
        "Enter" => "const form = target.form; if (target.tagName === \"INPUT\" && form) { form.requestSubmit(); } else { document.execCommand(\"insertLineBreak\"); }".to_string(),
        "Tab" | "Escape" | "PageUp" | "PageDown" => String::new(),
        "ArrowLeft" => format!("getSelection().modify(\"{extend}\", \"backward\", \"character\");"),
        "ArrowRight" => format!("getSelection().modify(\"{extend}\", \"forward\", \"character\");"),
        "ArrowUp" => format!("getSelection().modify(\"{extend}\", \"backward\", \"line\");"),
        "ArrowDown" => format!("getSelection().modify(\"{extend}\", \"forward\", \"line\");"),
        "Home" => format!("getSelection().modify(\"{extend}\", \"backward\", \"lineboundary\");"),
        "End" => format!("getSelection().modify(\"{extend}\", \"forward\", \"lineboundary\");"),
        key if key.starts_with('F') && key.len() > 1 => String::new(),
        _ => format!(
            "if (target.dispatchEvent(new KeyboardEvent(\"keypress\", init))) {{ document.execCommand(\"insertText\", false, {}); }}",
            js_string_literal(&info.key)
        ),
    }
}

fn key_block(key: Key, info: &KeyInfo, modifiers: Modifiers) -> String {
    let shift = modifiers.shift || info.shift;
    let mut block = String::new();
    let _ = write!(
        block,
        "{{ const target = document.activeElement || document.body; if (target) {{ const init = {{ key: {}, code: {}, keyCode: {code}, which: {code}, shiftKey: {shift}, ctrlKey: {}, altKey: {}, metaKey: {}, bubbles: true, cancelable: true, composed: true }}; if (target.dispatchEvent(new KeyboardEvent(\"keydown\", init))) {{ {} }} target.dispatchEvent(new KeyboardEvent(\"keyup\", init)); }} }}",
        js_string_literal(&info.key),
        js_string_literal(&info.code),
        modifiers.control,
        modifiers.alt,
        modifiers.meta,
        default_action(key, info, modifiers),
        code = info.key_code,
    );
    block
}

pub(crate) fn key_script(key: Key, modifiers: Modifiers) -> Option<String> {
    let info = key_info(key)?;
    Some(format!("(() => {{ {} }})(); void 0;", key_block(key, &info, modifiers)))
}

pub(crate) fn text_script(text: &str) -> String {
    let mut body = String::new();
    for c in text.chars() {
        match char_info(c) {
            Some(info) => body.push_str(&key_block(Key::Char(c), &info, Modifiers::default())),
            None => {
                let _ = write!(body, "document.execCommand(\"insertText\", false, {});", js_string_literal(&c.to_string()));
            }
        }
    }
    format!("(() => {{ {body} }})(); void 0;")
}

fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

pub(crate) fn click_script(x: f64, y: f64, button: u8, count: u8) -> String {
    let (x, y) = (finite(x), finite(y));
    format!(
        "(() => {{ const x = {x}, y = {y}, button = {button}, count = {count}; \
const target = document.elementFromPoint(x, y) || document.body || document.documentElement; if (!target) return; \
const pressed = [1, 4, 2][button] ?? 0; \
const base = {{ bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, screenX: x, screenY: y, button, view: window }}; \
const pointer = (type, buttons, detail) => target.dispatchEvent(new PointerEvent(type, {{ ...base, buttons, detail, pointerId: 1, pointerType: \"mouse\", isPrimary: true }})); \
const mouse = (type, buttons, detail) => target.dispatchEvent(new MouseEvent(type, {{ ...base, buttons, detail }})); \
pointer(\"pointermove\", 0, 0); mouse(\"mousemove\", 0, 0); \
for (let detail = 1; detail <= Math.max(count, 1); detail += 1) {{ \
if (pointer(\"pointerdown\", pressed, detail)) mouse(\"mousedown\", pressed, detail); \
if (detail === 1 && button === 0) {{ const focusable = target.closest(\"input,textarea,select,button,a[href],[tabindex],[contenteditable]\"); if (focusable) focusable.focus({{ preventScroll: true }}); else if (document.activeElement && document.activeElement !== document.body) document.activeElement.blur(); }} \
pointer(\"pointerup\", 0, detail); mouse(\"mouseup\", 0, detail); \
if (button === 0) mouse(\"click\", 0, detail); else if (button === 1) mouse(\"auxclick\", 0, detail); }} \
if (button === 0 && count >= 2) mouse(\"dblclick\", 0, 2); \
if (button === 2) {{ window.__orbweaveInput = true; try {{ mouse(\"contextmenu\", 0, 1); }} finally {{ window.__orbweaveInput = false; }} }} }})(); void 0;"
    )
}

pub(crate) fn scroll_script(x: f64, y: f64, dx: f64, dy: f64) -> String {
    let (x, y, dx, dy) = (finite(x), finite(y), finite(dx), finite(dy));
    format!(
        "(() => {{ const x = {x}, y = {y}, dx = {dx}, dy = {dy}; \
const target = document.elementFromPoint(x, y) || document.scrollingElement || document.documentElement; if (!target) return; \
const wheel = new WheelEvent(\"wheel\", {{ bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, deltaX: dx, deltaY: dy, deltaMode: 0, view: window }}); \
if (!target.dispatchEvent(wheel)) return; \
for (let node = target; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {{ \
const style = getComputedStyle(node); \
const vertical = dy !== 0 && /(auto|scroll|overlay)/.test(style.overflowY) && node.scrollHeight > node.clientHeight; \
const horizontal = dx !== 0 && /(auto|scroll|overlay)/.test(style.overflowX) && node.scrollWidth > node.clientWidth; \
if (vertical || horizontal) {{ node.scrollBy(dx, dy); return; }} }} \
window.scrollBy(dx, dy); }})(); void 0;"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_map_to_dom_codes() {
        let a = char_info('A').map(|info| (info.key, info.code, info.key_code, info.shift));
        assert_eq!(a, Some(("A".to_string(), "KeyA".to_string(), 65, true)));
        let bang = char_info('!').map(|info| (info.code, info.key_code, info.shift));
        assert_eq!(bang, Some(("Digit1".to_string(), 49, true)));
        let slash = char_info('?').map(|info| (info.code, info.key_code));
        assert_eq!(slash, Some(("Slash".to_string(), 191)));
        assert_eq!(char_info('\n').map(|info| info.key), Some("Enter".to_string()));
        assert!(char_info('é').is_none());
    }

    #[test]
    fn named_keys_cover_navigation_and_function_keys() {
        assert_eq!(named_info("Backspace").map(|info| info.key_code), Some(8));
        assert_eq!(named_info("ArrowDown").map(|info| info.code), Some("ArrowDown".to_string()));
        assert_eq!(named_info("F5").map(|info| info.key_code), Some(116));
        assert!(named_info("F13").is_none());
        assert!(named_info("Hyper").is_none());
    }

    #[test]
    fn clipboard_shortcuts_use_editing_commands() {
        let control = Modifiers { control: true, ..Modifiers::default() };
        let meta_shift = Modifiers { meta: true, shift: true, ..Modifiers::default() };
        assert_eq!(editing_command(Key::Char('c'), control), Some("Copy"));
        assert_eq!(editing_command(Key::Char('Z'), meta_shift), Some("Redo"));
        assert_eq!(editing_command(Key::Char('c'), Modifiers::default()), None);
        assert_eq!(editing_command(Key::Named("Enter"), control), None);
    }

    #[test]
    fn scripts_dispatch_events_and_default_actions() {
        let backspace = key_script(Key::Named("Backspace"), Modifiers::default()).unwrap_or_default();
        assert!(backspace.contains("\"keydown\"") && backspace.contains("execCommand(\"delete\")"));
        let typed = text_script("hé");
        assert!(typed.contains("insertText\", false, \"h\""));
        assert!(typed.contains("insertText\", false, \"é\""));
        assert!(click_script(5.0, 6.0, 0, 2).contains("dblclick"));
        assert!(scroll_script(1.0, 2.0, 0.0, 400.0).contains("window.scrollBy(dx, dy)"));
        assert!(key_script(Key::Named("Nope"), Modifiers::default()).is_none());
    }

    #[test]
    fn non_finite_coordinates_become_zero() {
        let click = click_script(f64::NAN, f64::INFINITY, 0, 1);
        assert!(click.contains("const x = 0, y = 0,"));
        let scroll = scroll_script(1.0, 2.0, f64::NEG_INFINITY, f64::NAN);
        assert!(scroll.contains("dx = 0, dy = 0;"));
        assert!(!click.contains("NaN") && !scroll.contains("inf"));
    }
}
