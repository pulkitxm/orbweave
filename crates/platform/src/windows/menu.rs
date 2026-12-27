use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, GetSystemMenu, GetWindowRect, HMENU, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, SW_MINIMIZE,
    ShowWindow,
};
use windows::core::PCWSTR;

use super::runtime;
use super::strings::wide;
use super::window;
use crate::types::{Event, Menu, MenuEntry, Modifiers, StandardItem};
use crate::vkeys::{primary, shortcut_implies_shift, shortcut_virtual_key};

const COMMAND_BASE: usize = 0x1000;
const COMMAND_LIMIT: usize = 0xF000;
const STANDARD_ITEMS: [StandardItem; 14] = [
    StandardItem::Undo,
    StandardItem::Redo,
    StandardItem::Cut,
    StandardItem::Copy,
    StandardItem::Paste,
    StandardItem::PasteAndMatchStyle,
    StandardItem::SelectAll,
    StandardItem::Minimize,
    StandardItem::Zoom,
    StandardItem::Fullscreen,
    StandardItem::Hide,
    StandardItem::HideOthers,
    StandardItem::ShowAll,
    StandardItem::Quit,
];
const FULLSCREEN_KEY: u16 = 0x7A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Command(u32),
    Standard(StandardItem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    virtual_key: u16,
    control: bool,
    shift: bool,
    alt: bool,
    action: Action,
}

thread_local! {
    static MENUS: RefCell<Vec<Menu>> = const { RefCell::new(Vec::new()) };
    static BINDINGS: RefCell<Vec<Binding>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn command_id(id: u32) -> Option<usize> {
    let encoded = COMMAND_BASE + usize::try_from(id).ok()?.checked_mul(16)?;
    (encoded < COMMAND_LIMIT).then_some(encoded)
}

pub(crate) fn standard_id(item: StandardItem) -> usize {
    16 * (STANDARD_ITEMS.iter().position(|candidate| *candidate == item).unwrap_or(0) + 1)
}

pub(crate) fn decode(wparam: usize) -> Option<Action> {
    let code = wparam & 0xFFF0;
    if (COMMAND_BASE..COMMAND_LIMIT).contains(&code) {
        return u32::try_from((code - COMMAND_BASE) / 16).ok().map(Action::Command);
    }
    let index = code / 16;
    (index >= 1 && code.is_multiple_of(16)).then(|| STANDARD_ITEMS.get(index - 1).copied().map(Action::Standard)).flatten()
}

fn standard_title(item: StandardItem) -> Option<&'static str> {
    let title = match item {
        StandardItem::Undo => "Undo\tCtrl+Z",
        StandardItem::Redo => "Redo\tCtrl+Y",
        StandardItem::Cut => "Cut\tCtrl+X",
        StandardItem::Copy => "Copy\tCtrl+C",
        StandardItem::Paste => "Paste\tCtrl+V",
        StandardItem::PasteAndMatchStyle => "Paste as Plain Text\tCtrl+Shift+V",
        StandardItem::SelectAll => "Select All\tCtrl+A",
        StandardItem::Minimize => "Minimize",
        StandardItem::Zoom => "Maximize",
        StandardItem::Fullscreen => "Full Screen\tF11",
        StandardItem::Quit => "Exit",
        StandardItem::Hide | StandardItem::HideOthers | StandardItem::ShowAll => return None,
    };
    Some(title)
}

fn shortcut_label(key: &str, modifiers: Modifiers) -> String {
    let mut parts = Vec::new();
    if primary(modifiers) {
        parts.push("Ctrl");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift {
        parts.push("Shift");
    }
    let key = match key {
        "Plus" => "+",
        other => other,
    };
    let mut label = parts.join("+");
    if !label.is_empty() {
        label.push('+');
    }
    label.push_str(&key.to_uppercase());
    label
}

fn collect(entries: &[MenuEntry], bindings: &mut Vec<Binding>) {
    for entry in entries {
        match entry {
            MenuEntry::Item(item) if item.enabled => {
                let Some(shortcut) = &item.shortcut else {
                    continue;
                };
                let Some(virtual_key) = shortcut_virtual_key(&shortcut.key) else {
                    continue;
                };
                bindings.push(Binding {
                    virtual_key,
                    control: primary(shortcut.modifiers),
                    shift: shortcut.modifiers.shift || shortcut_implies_shift(&shortcut.key),
                    alt: shortcut.modifiers.alt,
                    action: Action::Command(item.id),
                });
            }
            MenuEntry::Standard(StandardItem::Fullscreen) => bindings.push(Binding {
                virtual_key: FULLSCREEN_KEY,
                control: false,
                shift: false,
                alt: false,
                action: Action::Standard(StandardItem::Fullscreen),
            }),
            MenuEntry::Submenu(menu) => collect(&menu.items, bindings),
            _ => {}
        }
    }
}

pub(crate) fn install(menus: Vec<Menu>) {
    let mut bindings = Vec::new();
    for menu in &menus {
        collect(&menu.items, &mut bindings);
    }
    BINDINGS.set(bindings);
    MENUS.set(menus);
}

fn append(menu: HMENU, flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS, id: usize, title: &str) {
    let text = wide(title);
    let _ = unsafe { AppendMenuW(menu, flags, id, PCWSTR(text.as_ptr())) };
}

pub(crate) fn build(entries: &[MenuEntry]) -> Option<HMENU> {
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    for entry in entries {
        match entry {
            MenuEntry::Item(item) => {
                let Some(id) = command_id(item.id) else {
                    continue;
                };
                let title = match &item.shortcut {
                    Some(shortcut) => format!("{}\t{}", item.title, shortcut_label(&shortcut.key, shortcut.modifiers)),
                    None => item.title.clone(),
                };
                let flags = if item.enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
                append(menu, flags, id, &title);
            }
            MenuEntry::Standard(item) => {
                if let Some(title) = standard_title(*item) {
                    append(menu, MF_STRING, standard_id(*item), title);
                }
            }
            MenuEntry::Separator => append(menu, MF_SEPARATOR, 0, ""),
            MenuEntry::Submenu(nested) => {
                if let Some(child) = build(&nested.items) {
                    append(menu, MF_STRING | MF_POPUP, child.0 as usize, &nested.title);
                }
            }
        }
    }
    Some(menu)
}

fn place_in(view: HWND, (across, down): (f64, f64)) -> Option<POINT> {
    let mut frame = RECT::default();
    unsafe { GetWindowRect(view, &mut frame) }.ok()?;
    let along = |share: f64, start: i32, end: i32| start + (share.clamp(0.0, 1.0) * f64::from(end - start)).round() as i32;
    Some(POINT { x: along(across, frame.left, frame.right), y: along(down, frame.top, frame.bottom) })
}

pub(crate) fn popup(hwnd: HWND, entries: &[MenuEntry], place: Option<((f64, f64), HWND)>) -> Option<Action> {
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyMenu, GetCursorPos, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    };
    let menu = build(entries)?;
    let point = place.and_then(|(place, view)| place_in(view, place)).unwrap_or_else(|| {
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        cursor
    });
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let chosen = unsafe { TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, Some(0), hwnd, None) };
    let _ = unsafe { DestroyMenu(menu) };
    usize::try_from(chosen.0).ok().filter(|code| *code != 0).and_then(decode)
}

pub(crate) fn attach(hwnd: HWND) {
    unsafe { GetSystemMenu(hwnd, true) };
    let system = unsafe { GetSystemMenu(hwnd, false) };
    if system.is_invalid() {
        return;
    }
    MENUS.with_borrow(|menus| {
        if menus.is_empty() {
            return;
        }
        append(system, MF_SEPARATOR, 0, "");
        for menu in menus {
            if let Some(child) = build(&menu.items) {
                append(system, MF_STRING | MF_POPUP, child.0 as usize, &menu.title);
            }
        }
    });
}

pub(crate) fn find(virtual_key: u16, control: bool, shift: bool, alt: bool) -> Option<Action> {
    BINDINGS.with_borrow(|bindings| {
        bindings
            .iter()
            .find(|binding| {
                binding.virtual_key == virtual_key && binding.control == control && binding.shift == shift && binding.alt == alt
            })
            .map(|binding| binding.action)
    })
}

fn pressed(key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    (unsafe { GetKeyState(i32::from(key.0)) }) < 0
}

pub(crate) fn find_pressed(virtual_key: u16) -> Option<Action> {
    find(virtual_key, pressed(VK_CONTROL), pressed(VK_SHIFT), pressed(VK_MENU))
}

fn yields_to_page(virtual_key: u16, modified: bool) -> bool {
    virtual_key == VK_ESCAPE.0 && !modified
}

pub(crate) fn find_before_page(virtual_key: u16) -> Option<Action> {
    let modified = [VK_CONTROL, VK_SHIFT, VK_MENU].into_iter().any(pressed);
    find_pressed(virtual_key).filter(|_| !yields_to_page(virtual_key, modified))
}

pub(crate) fn perform(hwnd: HWND, action: Action) {
    match action {
        Action::Command(id) => runtime::emit(Event::MenuCommand(id)),
        Action::Standard(item) => standard(hwnd, item),
    }
}

fn standard(hwnd: HWND, item: StandardItem) {
    match item {
        StandardItem::Minimize | StandardItem::Hide => {
            let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
        }
        StandardItem::Zoom => window::toggle_maximized(hwnd),
        StandardItem::Fullscreen => window::set_fullscreen(hwnd, !window::is_fullscreen(hwnd)),
        StandardItem::Quit => runtime::emit(Event::QuitRequested),
        StandardItem::HideOthers | StandardItem::ShowAll => {}
        edit => {
            let raw = hwnd.0 as isize;
            runtime::schedule(move |app| app.edit_command(raw, edit));
        }
    }
}

pub(crate) fn system_command(hwnd: HWND, wparam: usize) -> bool {
    match decode(wparam) {
        Some(action) => {
            perform(hwnd, action);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{MenuItem, Shortcut};

    #[test]
    fn command_ids_round_trip_through_system_commands() {
        let encoded = command_id(7).unwrap_or_else(|| panic!("id"));
        assert_eq!(decode(encoded), Some(Action::Command(7)));
        assert_eq!(decode(encoded | 3), Some(Action::Command(7)));
        assert_eq!(command_id(5000), None);
        assert_eq!(decode(standard_id(StandardItem::Quit)), Some(Action::Standard(StandardItem::Quit)));
        assert_eq!(decode(0xF060), None);
    }

    #[test]
    fn a_page_gets_a_plain_escape_first() {
        assert!(yields_to_page(VK_ESCAPE.0, false));
        assert!(!yields_to_page(VK_ESCAPE.0, true));
        assert!(!yields_to_page(FULLSCREEN_KEY, false));
    }

    #[test]
    fn shortcuts_bind_primary_to_control() {
        let item = MenuItem {
            id: 3,
            title: "New Tab".into(),
            shortcut: Some(Shortcut { key: "T".into(), modifiers: Modifiers { meta: true, ..Modifiers::default() } }),
            enabled: true,
        };
        let disabled = MenuItem { id: 4, enabled: false, ..item.clone() };
        install(vec![Menu {
            title: "File".into(),
            items: vec![MenuEntry::Item(item), MenuEntry::Item(disabled), MenuEntry::Standard(StandardItem::Fullscreen)],
        }]);
        assert_eq!(find(0x54, true, false, false), Some(Action::Command(3)));
        assert_eq!(find(0x54, false, false, false), None);
        assert_eq!(find(FULLSCREEN_KEY, false, false, false), Some(Action::Standard(StandardItem::Fullscreen)));
        assert_eq!(shortcut_label("t", Modifiers { meta: true, shift: true, ..Modifiers::default() }), "Ctrl+Shift+T");
    }
}
