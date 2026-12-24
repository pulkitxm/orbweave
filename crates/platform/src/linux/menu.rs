use std::ffi::{c_int, c_uint};

use super::ffi::{
    FALSE, Ptr, TRUE, gtk_callback_action_new, gtk_event_controller_set_propagation_phase, gtk_keyval_trigger_new,
    gtk_shortcut_controller_add_shortcut, gtk_shortcut_controller_new, gtk_shortcut_controller_set_scope, gtk_shortcut_new,
    gtk_widget_add_controller, gtk_window_fullscreen, gtk_window_is_fullscreen, gtk_window_minimize, gtk_window_unfullscreen,
};
use super::runtime;
use crate::types::{Event, Menu, MenuEntry, Modifiers, Shortcut, StandardItem};

const SHIFT_MASK: c_uint = 1;
const CONTROL_MASK: c_uint = 1 << 2;
const ALT_MASK: c_uint = 1 << 3;
const PHASE_CAPTURE: c_int = 1;
const SCOPE_LOCAL: c_int = 0;
const UNICODE_KEYVAL: u32 = 0x0100_0000;

const STANDARD_QUIT: usize = 1;
const STANDARD_MINIMIZE: usize = 2;
const STANDARD_FULLSCREEN: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    Command(u32),
    Standard(usize),
}

pub(crate) fn keyval(key: &str) -> Option<u32> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let code = u32::from(lower);
        return Some(if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) { code } else { UNICODE_KEYVAL | code });
    }
    let value = match key {
        "Enter" | "Return" => 0xff0d,
        "Tab" => 0xff09,
        "Space" => 0x20,
        "Backspace" => 0xff08,
        "Escape" | "Esc" => 0xff1b,
        "Delete" => 0xffff,
        "Home" => 0xff50,
        "End" => 0xff57,
        "PageUp" => 0xff55,
        "PageDown" => 0xff56,
        "ArrowLeft" => 0xff51,
        "ArrowUp" => 0xff52,
        "ArrowRight" => 0xff53,
        "ArrowDown" => 0xff54,
        "Plus" => 0x2b,
        "Minus" => 0x2d,
        _ => {
            let number: u32 = key.strip_prefix('F')?.parse().ok()?;
            if !(1..=12).contains(&number) {
                return None;
            }
            0xffbe + number - 1
        }
    };
    Some(value)
}

pub(crate) fn modifier_mask(modifiers: Modifiers) -> c_uint {
    let mut mask = 0;
    if modifiers.shift {
        mask |= SHIFT_MASK;
    }
    if modifiers.control || modifiers.meta {
        mask |= CONTROL_MASK;
    }
    if modifiers.alt {
        mask |= ALT_MASK;
    }
    mask
}

fn standard_binding(item: StandardItem) -> Option<(Shortcut, usize)> {
    let control = Modifiers { control: true, ..Modifiers::default() };
    let (key, modifiers, standard) = match item {
        StandardItem::Quit => ("q", control, STANDARD_QUIT),
        StandardItem::Minimize => ("m", control, STANDARD_MINIMIZE),
        StandardItem::Fullscreen => ("F11", Modifiers::default(), STANDARD_FULLSCREEN),
        _ => return None,
    };
    Some((Shortcut { key: key.to_string(), modifiers }, standard))
}

pub(crate) fn bindings(menus: &[Menu]) -> Vec<(Shortcut, Binding)> {
    let mut out = Vec::new();
    for menu in menus {
        collect(&menu.items, &mut out);
    }
    out
}

fn collect(entries: &[MenuEntry], out: &mut Vec<(Shortcut, Binding)>) {
    for entry in entries {
        match entry {
            MenuEntry::Item(item) if item.enabled => {
                if let Some(shortcut) = &item.shortcut {
                    out.push((shortcut.clone(), Binding::Command(item.id)));
                }
            }
            MenuEntry::Standard(standard) => {
                if let Some((shortcut, id)) = standard_binding(*standard) {
                    out.push((shortcut, Binding::Standard(id)));
                }
            }
            MenuEntry::Submenu(menu) => collect(&menu.items, out),
            MenuEntry::Item(_) | MenuEntry::Separator => {}
        }
    }
}

fn encode(binding: Binding) -> Ptr {
    match binding {
        Binding::Command(id) => ((id as usize) << 1) as Ptr,
        Binding::Standard(standard) => ((standard << 1) | 1) as Ptr,
    }
}

fn decode(data: Ptr) -> Binding {
    let raw = data as usize;
    if raw & 1 == 1 { Binding::Standard(raw >> 1) } else { Binding::Command(u32::try_from(raw >> 1).unwrap_or(0)) }
}

unsafe extern "C" fn on_shortcut(widget: Ptr, _arguments: Ptr, data: Ptr) -> c_int {
    match decode(data) {
        Binding::Command(id) => runtime::emit(Event::MenuCommand(id)),
        Binding::Standard(STANDARD_QUIT) => runtime::emit(Event::QuitRequested),
        Binding::Standard(STANDARD_MINIMIZE) => unsafe { gtk_window_minimize(widget) },
        Binding::Standard(STANDARD_FULLSCREEN) => unsafe {
            if gtk_window_is_fullscreen(widget) != FALSE {
                gtk_window_unfullscreen(widget);
            } else {
                gtk_window_fullscreen(widget);
            }
        },
        Binding::Standard(_) => return FALSE,
    }
    TRUE
}

pub(crate) fn install(window: Ptr, menus: &[Menu]) -> Ptr {
    let controller = unsafe { gtk_shortcut_controller_new() };
    unsafe {
        gtk_shortcut_controller_set_scope(controller, SCOPE_LOCAL);
        gtk_event_controller_set_propagation_phase(controller, PHASE_CAPTURE);
    }
    for (shortcut, binding) in bindings(menus) {
        let Some(key) = keyval(&shortcut.key) else {
            continue;
        };
        unsafe {
            let trigger = gtk_keyval_trigger_new(key, modifier_mask(shortcut.modifiers));
            let action = gtk_callback_action_new(on_shortcut, encode(binding), std::ptr::null_mut());
            gtk_shortcut_controller_add_shortcut(controller, gtk_shortcut_new(trigger, action));
        }
    }
    unsafe { gtk_widget_add_controller(window, controller) };
    controller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MenuItem;

    #[test]
    fn keys_map_to_gdk_keyvals() {
        assert_eq!(keyval("T"), Some(u32::from('t')));
        assert_eq!(keyval(","), Some(0x2c));
        assert_eq!(keyval("ArrowLeft"), Some(0xff51));
        assert_eq!(keyval("F1"), Some(0xffbe));
        assert_eq!(keyval("F12"), Some(0xffc9));
        assert_eq!(keyval("Plus"), Some(0x2b));
        assert_eq!(keyval("\u{3b1}"), Some(UNICODE_KEYVAL | 0x3b1));
        assert_eq!(keyval("Nope"), None);
    }

    #[test]
    fn command_modifiers_become_control() {
        let meta = Modifiers { meta: true, shift: true, ..Modifiers::default() };
        assert_eq!(modifier_mask(meta), CONTROL_MASK | SHIFT_MASK);
        let alt = Modifiers { alt: true, ..Modifiers::default() };
        assert_eq!(modifier_mask(alt), ALT_MASK);
    }

    #[test]
    fn bindings_skip_disabled_items_and_keep_standard_ones() {
        let item = |id, enabled| {
            MenuEntry::Item(MenuItem {
                id,
                title: format!("item {id}"),
                shortcut: Some(Shortcut { key: "T".into(), modifiers: Modifiers { meta: true, ..Modifiers::default() } }),
                enabled,
            })
        };
        let menus = vec![Menu {
            title: "File".into(),
            items: vec![
                item(1, true),
                item(2, false),
                MenuEntry::Separator,
                MenuEntry::Standard(StandardItem::Copy),
                MenuEntry::Standard(StandardItem::Quit),
                MenuEntry::Submenu(Menu { title: "More".into(), items: vec![item(3, true)] }),
            ],
        }];
        let found: Vec<Binding> = bindings(&menus).into_iter().map(|(_, binding)| binding).collect();
        assert_eq!(found, vec![Binding::Command(1), Binding::Standard(STANDARD_QUIT), Binding::Command(3)]);
    }

    #[test]
    fn bindings_survive_pointer_encoding() {
        for binding in [Binding::Command(0), Binding::Command(77), Binding::Standard(STANDARD_FULLSCREEN)] {
            assert_eq!(decode(encode(binding)), binding);
        }
    }
}
