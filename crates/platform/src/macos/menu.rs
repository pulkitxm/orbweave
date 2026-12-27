use std::cell::RefCell;
use std::collections::HashSet;

use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSProcessInfo};

use super::runtime;
use super::strings::ns;
use crate::keymap::menu_key_equivalent;
use crate::types::{Event, Menu, MenuEntry, MenuItem, Modifiers, StandardItem};

thread_local! {
    static DISABLED: RefCell<HashSet<u32>> = RefCell::new(HashSet::new());
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveMenuTarget"]
    pub(crate) struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(performCommand:))]
        fn perform_command(&self, sender: &NSMenuItem) {
            if let Ok(id) = u32::try_from(sender.tag()) {
                runtime::emit(Event::MenuCommand(id));
            }
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            match u32::try_from(item.tag()) {
                Ok(id) => !DISABLED.with_borrow(|disabled| disabled.contains(&id)),
                Err(_) => true,
            }
        }
    }
);

impl MenuTarget {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

struct StandardSpec {
    title: String,
    action: Sel,
    key: &'static str,
    modifiers: NSEventModifierFlags,
}

fn standard_spec(item: StandardItem, app_name: &str) -> StandardSpec {
    let command = NSEventModifierFlags::Command;
    let (title, action, key, modifiers) = match item {
        StandardItem::Undo => ("Undo".to_string(), sel!(undo:), "z", command),
        StandardItem::Redo => ("Redo".to_string(), sel!(redo:), "z", command | NSEventModifierFlags::Shift),
        StandardItem::Cut => ("Cut".to_string(), sel!(cut:), "x", command),
        StandardItem::Copy => ("Copy".to_string(), sel!(copy:), "c", command),
        StandardItem::Paste => ("Paste".to_string(), sel!(paste:), "v", command),
        StandardItem::PasteAndMatchStyle => (
            "Paste and Match Style".to_string(),
            sel!(pasteAsPlainText:),
            "v",
            command | NSEventModifierFlags::Option | NSEventModifierFlags::Shift,
        ),
        StandardItem::SelectAll => ("Select All".to_string(), sel!(selectAll:), "a", command),
        StandardItem::Minimize => ("Minimize".to_string(), sel!(performMiniaturize:), "m", command),
        StandardItem::Zoom => ("Zoom".to_string(), sel!(performZoom:), "", NSEventModifierFlags::empty()),
        StandardItem::Fullscreen => {
            ("Enter Full Screen".to_string(), sel!(toggleFullScreen:), "f", command | NSEventModifierFlags::Control)
        }
        StandardItem::Hide => (format!("Hide {app_name}"), sel!(hide:), "h", command),
        StandardItem::HideOthers => ("Hide Others".to_string(), sel!(hideOtherApplications:), "h", command | NSEventModifierFlags::Option),
        StandardItem::ShowAll => ("Show All".to_string(), sel!(unhideAllApplications:), "", NSEventModifierFlags::empty()),
        StandardItem::Quit => (format!("Quit {app_name}"), sel!(terminate:), "q", command),
    };
    StandardSpec { title, action, key, modifiers }
}

fn modifier_flags(modifiers: Modifiers) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    if modifiers.meta {
        flags |= NSEventModifierFlags::Command;
    }
    if modifiers.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    if modifiers.alt {
        flags |= NSEventModifierFlags::Option;
    }
    if modifiers.control {
        flags |= NSEventModifierFlags::Control;
    }
    flags
}

fn new_item(mtm: MainThreadMarker, title: &str, action: Option<Sel>, key: &str) -> Retained<NSMenuItem> {
    unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), action, &ns(key)) }
}

fn command_item(mtm: MainThreadMarker, item: &MenuItem, target: &MenuTarget) -> Retained<NSMenuItem> {
    let key = item.shortcut.as_ref().and_then(|shortcut| menu_key_equivalent(&shortcut.key)).unwrap_or_default();
    let entry = new_item(mtm, &item.title, Some(sel!(performCommand:)), &key);
    if let Some(shortcut) = &item.shortcut {
        entry.setKeyEquivalentModifierMask(modifier_flags(shortcut.modifiers));
    }
    unsafe { entry.setTarget(Some(target)) };
    entry.setTag(item.id as isize);
    entry
}

fn standard_item(mtm: MainThreadMarker, item: StandardItem, app_name: &str) -> Retained<NSMenuItem> {
    let spec = standard_spec(item, app_name);
    let entry = new_item(mtm, &spec.title, Some(spec.action), spec.key);
    entry.setKeyEquivalentModifierMask(spec.modifiers);
    entry
}

fn build_menu(mtm: MainThreadMarker, menu: &Menu, target: &MenuTarget, app_name: &str, disabled: &mut HashSet<u32>) -> Retained<NSMenu> {
    let submenu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(&menu.title));
    for entry in &menu.items {
        let item = match entry {
            MenuEntry::Item(item) => {
                if !item.enabled {
                    disabled.insert(item.id);
                }
                command_item(mtm, item, target)
            }
            MenuEntry::Standard(standard) => standard_item(mtm, *standard, app_name),
            MenuEntry::Separator => NSMenuItem::separatorItem(mtm),
            MenuEntry::Submenu(nested) => {
                let holder = new_item(mtm, &nested.title, None, "");
                let child = build_menu(mtm, nested, target, app_name, disabled);
                holder.setSubmenu(Some(&child));
                holder
            }
        };
        submenu.addItem(&item);
    }
    submenu
}

pub(crate) fn install(mtm: MainThreadMarker, menus: &[Menu], target: &MenuTarget) {
    let app = NSApplication::sharedApplication(mtm);
    let app_name = NSProcessInfo::processInfo().processName().to_string();
    let main = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(""));
    let mut disabled = HashSet::new();
    for menu in menus {
        let holder = new_item(mtm, &menu.title, None, "");
        let submenu = build_menu(mtm, menu, target, &app_name, &mut disabled);
        holder.setSubmenu(Some(&submenu));
        main.addItem(&holder);
        match menu.title.as_str() {
            "Window" => app.setWindowsMenu(Some(&submenu)),
            "Help" => app.setHelpMenu(Some(&submenu)),
            _ => {}
        }
    }
    DISABLED.set(disabled);
    app.setMainMenu(Some(&main));
}

fn place_in(view: &NSView, (across, down): (f64, f64)) -> NSPoint {
    let size = view.bounds().size;
    let down = if view.isFlipped() { down } else { 1.0 - down };
    view.convertPoint_toView(NSPoint::new(across.clamp(0.0, 1.0) * size.width, down.clamp(0.0, 1.0) * size.height), None)
}

pub(crate) fn popup(mtm: MainThreadMarker, menu: &Menu, target: &MenuTarget, view: &NSView, place: Option<(f64, f64)>) {
    let Some(window) = view.window() else {
        return;
    };
    let app_name = NSProcessInfo::processInfo().processName().to_string();
    let mut disabled = HashSet::new();
    let built = build_menu(mtm, menu, target, &app_name, &mut disabled);
    built.setAutoenablesItems(false);
    for index in 0..built.numberOfItems() {
        if let Some(item) = built.itemAtIndex(index)
            && u32::try_from(item.tag()).is_ok_and(|id| disabled.contains(&id))
        {
            item.setEnabled(false);
        }
    }
    let Some(event) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::RightMouseDown,
        place.map_or_else(|| window.mouseLocationOutsideOfEventStream(), |place| place_in(view, place)),
        NSEventModifierFlags::empty(),
        NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    ) else {
        return;
    };
    NSMenu::popUpContextMenu_withEvent_forView(&built, &event, view);
}
