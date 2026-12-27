use std::cell::Cell;
use std::ffi::{c_int, c_uint};

use super::dispatch;
use super::ffi::{
    FALSE, GdkKeymapKey, GdkRectangle, GraphenePoint, Ptr, TRUE, connect, cstring, disconnect_data, g_action_map_add_action, g_free,
    g_menu_append, g_menu_append_section, g_menu_append_submenu, g_menu_new, g_object_ref, g_object_unref, g_signal_connect_data,
    g_simple_action_group_new, g_simple_action_new, g_simple_action_set_enabled, gbool, gdk_display_get_default,
    gdk_display_get_default_seat, gdk_display_map_keyval, gdk_display_translate_key, gdk_seat_get_pointer, gdk_surface_get_device_position,
    gtk_callback_action_new, gtk_event_controller_set_propagation_phase, gtk_keyval_trigger_new, gtk_native_get_surface,
    gtk_native_get_surface_transform, gtk_popover_menu_new_from_model_full, gtk_popover_popup, gtk_popover_set_has_arrow,
    gtk_popover_set_pointing_to, gtk_shortcut_controller_add_shortcut, gtk_shortcut_controller_new, gtk_shortcut_controller_set_scope,
    gtk_shortcut_new, gtk_widget_add_controller, gtk_widget_compute_point, gtk_widget_get_height, gtk_widget_get_mapped,
    gtk_widget_get_native, gtk_widget_get_width, gtk_widget_insert_action_group, gtk_widget_set_halign, gtk_widget_set_parent,
    gtk_widget_set_sensitive, gtk_widget_unparent, gtk_window_fullscreen, gtk_window_is_fullscreen, gtk_window_minimize,
    gtk_window_unfullscreen,
};
use super::{accessible, runtime};
use crate::types::{Event, Menu, MenuEntry, Modifiers, Shortcut, StandardItem, WebViewId};

const PAD_ADD: u32 = 0xffab;
const PAD_SUBTRACT: u32 = 0xffad;
const PAD_ZERO: u32 = 0xffb0;
pub(crate) const SHIFT_MASK: c_uint = 1;
pub(crate) const CONTROL_MASK: c_uint = 1 << 2;
pub(crate) const ALT_MASK: c_uint = 1 << 3;
pub(crate) const PHASE_CAPTURE: c_int = 1;
const PHASE_BUBBLE: c_int = 2;
const SCOPE_LOCAL: c_int = 0;
const UNICODE_KEYVAL: u32 = 0x0100_0000;
const ESCAPE_KEYVAL: u32 = 0xff1b;

const STANDARD_QUIT: usize = 1;
const STANDARD_MINIMIZE: usize = 2;
const STANDARD_FULLSCREEN: usize = 3;

const POPOVER_NESTED: c_int = 1;
const ALIGN_START: c_int = 1;
const ACTION_GROUP: &str = "context";

thread_local! {
    static OPEN: Cell<Option<(WebViewId, Ptr)>> = const { Cell::new(None) };
}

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
        "Escape" | "Esc" => ESCAPE_KEYVAL,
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

fn typed_with_shift(key: &str, modifiers: Modifiers) -> bool {
    let mut chars = key.chars();
    let symbol = matches!((chars.next(), chars.next()), (Some(c), None) if !c.is_alphabetic() && !c.is_whitespace());
    modifiers.shift && (symbol || matches!(key, "Plus" | "Minus"))
}

fn shifted_keyvals(keyval: u32) -> Vec<u32> {
    let display = unsafe { gdk_display_get_default() };
    let (mut keys, mut count) = (std::ptr::null_mut::<GdkKeymapKey>(), 0);
    if display.is_null() || unsafe { gdk_display_map_keyval(display, keyval, &mut keys, &mut count) } == FALSE {
        return Vec::new();
    }
    let found = unsafe { std::slice::from_raw_parts(keys, usize::try_from(count).unwrap_or(0)) }.to_vec();
    unsafe { g_free(keys.cast()) };
    let mut shifted: Vec<u32> = found
        .into_iter()
        .filter(|key| key.level == 0)
        .filter_map(|key| {
            let (mut typed, mut group, mut level, mut consumed) = (0, 0, 0, 0);
            let known = unsafe {
                gdk_display_translate_key(display, key.keycode, SHIFT_MASK, key.group, &mut typed, &mut group, &mut level, &mut consumed)
            };
            (known != FALSE && typed != keyval).then_some(typed)
        })
        .collect();
    shifted.sort_unstable();
    shifted.dedup();
    shifted
}

fn keyvals(shortcut: &Shortcut) -> Vec<u32> {
    let Some(key) = keyval(&shortcut.key) else {
        return Vec::new();
    };
    let mut all = vec![key];
    if typed_with_shift(&shortcut.key, shortcut.modifiers) {
        all.extend(shifted_keyvals(key));
    } else if !shortcut.modifiers.shift {
        all.extend(pad_keyval(key));
    }
    all
}

fn pad_keyval(key: u32) -> Option<u32> {
    match char::from_u32(key)? {
        '=' => Some(PAD_ADD),
        '-' => Some(PAD_SUBTRACT),
        digit => digit.to_digit(10).map(|digit| PAD_ZERO + digit),
    }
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
        Binding::Standard(standard) => perform_standard(widget, standard),
    }
    TRUE
}

pub(crate) fn perform_standard(window: Ptr, standard: usize) {
    match standard {
        STANDARD_QUIT => runtime::emit(Event::QuitRequested),
        STANDARD_MINIMIZE => unsafe { gtk_window_minimize(window) },
        STANDARD_FULLSCREEN => unsafe {
            if gtk_window_is_fullscreen(window) != FALSE {
                gtk_window_unfullscreen(window);
            } else {
                gtk_window_fullscreen(window);
            }
        },
        _ => {}
    }
}

fn yields_to_page(shortcut: &Shortcut) -> bool {
    shortcut.key == "Escape" && shortcut.modifiers == Modifiers::default()
}

fn controller(window: Ptr, phase: c_int, bindings: &[(Shortcut, Binding)]) -> Ptr {
    let controller = unsafe { gtk_shortcut_controller_new() };
    unsafe {
        gtk_shortcut_controller_set_scope(controller, SCOPE_LOCAL);
        gtk_event_controller_set_propagation_phase(controller, phase);
    }
    for (shortcut, binding) in bindings {
        for key in keyvals(shortcut) {
            unsafe {
                let trigger = gtk_keyval_trigger_new(key, modifier_mask(shortcut.modifiers));
                let action = gtk_callback_action_new(on_shortcut, encode(*binding), std::ptr::null_mut());
                gtk_shortcut_controller_add_shortcut(controller, gtk_shortcut_new(trigger, action));
            }
        }
    }
    unsafe { gtk_widget_add_controller(window, controller) };
    controller
}

pub(crate) fn install(window: Ptr, menus: &[Menu]) -> [Ptr; 2] {
    let (after, before): (Vec<_>, Vec<_>) = bindings(menus).into_iter().partition(|(shortcut, _)| yields_to_page(shortcut));
    [controller(window, PHASE_CAPTURE, &before), controller(window, PHASE_BUBBLE, &after)]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Command(u32),
    Edit(&'static str),
    Standard(usize),
}

struct Picked {
    webview: WebViewId,
    choice: Choice,
}

fn standard_choice(item: StandardItem) -> Option<(&'static str, Choice)> {
    Some(match item {
        StandardItem::Undo => ("Undo", Choice::Edit("Undo")),
        StandardItem::Redo => ("Redo", Choice::Edit("Redo")),
        StandardItem::Cut => ("Cut", Choice::Edit("Cut")),
        StandardItem::Copy => ("Copy", Choice::Edit("Copy")),
        StandardItem::Paste => ("Paste", Choice::Edit("Paste")),
        StandardItem::PasteAndMatchStyle => ("Paste as plain text", Choice::Edit("PasteAsPlainText")),
        StandardItem::SelectAll => ("Select all", Choice::Edit("SelectAll")),
        StandardItem::Minimize => ("Minimize", Choice::Standard(STANDARD_MINIMIZE)),
        StandardItem::Fullscreen => ("Full screen", Choice::Standard(STANDARD_FULLSCREEN)),
        StandardItem::Quit => ("Quit", Choice::Standard(STANDARD_QUIT)),
        StandardItem::Zoom | StandardItem::Hide | StandardItem::HideOthers | StandardItem::ShowAll => return None,
    })
}

fn literal_label(title: &str) -> String {
    title.replace('_', "__")
}

unsafe extern "C" fn on_picked(_action: Ptr, _parameter: Ptr, data: Ptr) {
    let Picked { webview, choice } = unsafe { &*data.cast::<Picked>() };
    let (webview, choice) = (*webview, *choice);
    dispatch::idle(move || runtime::schedule(move |app| app.perform_choice(webview, choice)));
}

unsafe extern "C" fn drop_picked(data: Ptr, _closure: Ptr) {
    drop(unsafe { Box::from_raw(data.cast::<Picked>()) });
}

struct Builder {
    webview: WebViewId,
    actions: Ptr,
    count: usize,
}

impl Builder {
    fn item(&mut self, model: Ptr, title: &str, choice: Choice, enabled: bool) {
        let name = format!("item{}", self.count);
        self.count += 1;
        let (label, detailed) = (cstring(&literal_label(title)), cstring(&format!("{ACTION_GROUP}.{name}")));
        let name = cstring(&name);
        let picked = Box::into_raw(Box::new(Picked { webview: self.webview, choice }));
        unsafe {
            let action = g_simple_action_new(name.as_ptr(), std::ptr::null_mut());
            g_simple_action_set_enabled(action, gbool(enabled));
            g_signal_connect_data(action, c"activate".as_ptr(), on_picked as Ptr, picked.cast(), drop_picked as Ptr, 0);
            g_action_map_add_action(self.actions, action);
            g_object_unref(action);
            g_menu_append(model, label.as_ptr(), detailed.as_ptr());
        }
    }

    fn model(&mut self, entries: &[MenuEntry]) -> Ptr {
        let model = unsafe { g_menu_new() };
        for group in entries.split(|entry| matches!(entry, MenuEntry::Separator)) {
            let section = unsafe { g_menu_new() };
            for entry in group {
                match entry {
                    MenuEntry::Item(item) => self.item(section, &item.title, Choice::Command(item.id), item.enabled),
                    MenuEntry::Standard(standard) => {
                        if let Some((title, choice)) = standard_choice(*standard) {
                            self.item(section, title, choice, true);
                        }
                    }
                    MenuEntry::Submenu(menu) => {
                        let (label, nested) = (cstring(&literal_label(&menu.title)), self.model(&menu.items));
                        unsafe {
                            g_menu_append_submenu(section, label.as_ptr(), nested);
                            g_object_unref(nested);
                        }
                    }
                    MenuEntry::Separator => {}
                }
            }
            unsafe {
                g_menu_append_section(model, std::ptr::null(), section);
                g_object_unref(section);
            }
        }
        model
    }
}

fn place_in(view: Ptr, (across, down): (f64, f64)) -> GdkRectangle {
    let along = |share: f64, length: c_int| (share.clamp(0.0, 1.0) * f64::from(length.max(0))).round() as c_int;
    unsafe {
        GdkRectangle { x: along(across, gtk_widget_get_width(view)), y: along(down, gtk_widget_get_height(view)), width: 1, height: 1 }
    }
}

fn pointer_in(view: Ptr) -> GdkRectangle {
    let (mut x, mut y, mut mask) = (0.0, 0.0, 0);
    let (mut left, mut top) = (0.0, 0.0);
    let mut point = GraphenePoint::default();
    unsafe {
        let native = gtk_widget_get_native(view);
        let seat = gdk_display_get_default_seat(gdk_display_get_default());
        let device = if seat.is_null() { seat } else { gdk_seat_get_pointer(seat) };
        if !device.is_null() {
            gdk_surface_get_device_position(gtk_native_get_surface(native), device, &mut x, &mut y, &mut mask);
            gtk_native_get_surface_transform(native, &mut left, &mut top);
            let from = GraphenePoint { x: (x - left) as f32, y: (y - top) as f32 };
            gtk_widget_compute_point(native, view, &from, &mut point);
        }
        GdkRectangle {
            x: (point.x as c_int).clamp(0, gtk_widget_get_width(view).max(0)),
            y: (point.y as c_int).clamp(0, gtk_widget_get_height(view).max(0)),
            width: 1,
            height: 1,
        }
    }
}

unsafe extern "C" fn on_closed(popover: Ptr, _data: Ptr) {
    unsafe { g_object_ref(popover) };
    dispatch::idle(move || {
        if OPEN.get().is_some_and(|(_, open)| open == popover) {
            close_open();
        }
        unsafe { g_object_unref(popover) };
    });
}

fn close_open() {
    if let Some((_, popover)) = OPEN.take() {
        disconnect_data(popover, popover);
        unsafe {
            gtk_widget_set_sensitive(popover, FALSE);
            gtk_widget_unparent(popover);
            g_object_unref(popover);
        }
    }
}

pub(crate) fn dismiss(webview: WebViewId) {
    if OPEN.get().is_some_and(|(owner, _)| owner == webview) {
        close_open();
    }
}

pub(crate) fn popup(webview: WebViewId, view: Ptr, menu: &Menu, place: Option<(f64, f64)>) -> bool {
    if unsafe { gtk_widget_get_mapped(view) } == FALSE {
        return false;
    }
    close_open();
    let group = cstring(ACTION_GROUP);
    let mut builder = Builder { webview, actions: unsafe { g_simple_action_group_new() }, count: 0 };
    let model = builder.model(&menu.items);
    let popover = unsafe {
        let popover = gtk_popover_menu_new_from_model_full(model, POPOVER_NESTED);
        g_object_unref(model);
        gtk_widget_insert_action_group(popover, group.as_ptr(), builder.actions);
        g_object_unref(builder.actions);
        gtk_popover_set_has_arrow(popover, FALSE);
        gtk_widget_set_halign(popover, ALIGN_START);
        gtk_widget_set_parent(popover, view);
        gtk_popover_set_pointing_to(popover, &place.map_or_else(|| pointer_in(view), |place| place_in(view, place)));
        g_object_ref(popover)
    };
    accessible::name_menu_items(popover);
    OPEN.set(Some((webview, popover)));
    connect(popover, c"closed", on_closed as Ptr, popover);
    unsafe { gtk_popover_popup(popover) };
    true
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
    fn the_number_pad_types_the_same_shortcuts() {
        assert_eq!(
            ["=", "-", "0", "9", "T"].map(|key| pad_keyval(keyval(key).unwrap())),
            [Some(0xffab), Some(0xffad), Some(0xffb0), Some(0xffb9), None]
        );
    }

    #[test]
    fn only_symbols_and_digits_change_with_shift() {
        let shift = Modifiers { shift: true, control: true, ..Modifiers::default() };
        assert!(["=", "-", "]", "1", "Plus", "Minus"].iter().all(|key| typed_with_shift(key, shift)));
        assert!(!["T", "Tab", "ArrowUp", " "].iter().any(|key| typed_with_shift(key, shift)));
        assert!(!typed_with_shift("=", Modifiers { control: true, ..Modifiers::default() }));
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
    fn only_a_plain_escape_waits_for_the_page() {
        let shortcut = |key: &str, modifiers| Shortcut { key: key.into(), modifiers };
        assert!(yields_to_page(&shortcut("Escape", Modifiers::default())));
        assert!(!yields_to_page(&shortcut("Escape", Modifiers { shift: true, ..Modifiers::default() })));
        assert!(!yields_to_page(&shortcut("F5", Modifiers::default())));
    }

    #[test]
    fn edit_items_name_webkit_editing_commands() {
        assert_eq!(standard_choice(StandardItem::Paste), Some(("Paste", Choice::Edit("Paste"))));
        assert_eq!(standard_choice(StandardItem::PasteAndMatchStyle).map(|(_, choice)| choice), Some(Choice::Edit("PasteAsPlainText")));
        assert_eq!(standard_choice(StandardItem::Quit).map(|(_, choice)| choice), Some(Choice::Standard(STANDARD_QUIT)));
        assert_eq!(standard_choice(StandardItem::HideOthers), None);
    }

    #[test]
    fn labels_never_turn_underscores_into_mnemonics() {
        assert_eq!(literal_label("Search for snake_case"), "Search for snake__case");
    }

    #[test]
    fn bindings_survive_pointer_encoding() {
        for binding in [Binding::Command(0), Binding::Command(77), Binding::Standard(STANDARD_FULLSCREEN)] {
            assert_eq!(decode(encode(binding)), binding);
        }
    }
}
