use std::cell::Cell;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
use objc2_foundation::{NSPoint, NSProcessInfo};
use objc2_web_kit::WKWebView;

use super::strings::ns;
use super::window::primary_screen_height;
use crate::keymap::{char_key, key_stroke};
use crate::types::{Key, Modifiers};

const MIDDLE: i64 = 2;

thread_local! {
    static BORROWS: Cell<bool> = const { Cell::new(false) };
}

struct Target {
    window: Retained<NSWindow>,
    point: NSPoint,
}

fn target(view: &WKWebView, x: f64, y: f64) -> Option<Target> {
    let window = view.window()?;
    let local_y = if view.isFlipped() { y } else { view.bounds().size.height - y };
    let point = view.convertPoint_toView(NSPoint::new(x, local_y), None);
    Some(Target { window, point })
}

fn now() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

fn modifier_flags(modifiers: Modifiers) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    if modifiers.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    if modifiers.control {
        flags |= NSEventModifierFlags::Control;
    }
    if modifiers.alt {
        flags |= NSEventModifierFlags::Option;
    }
    if modifiers.meta {
        flags |= NSEventModifierFlags::Command;
    }
    flags
}

fn mouse_event(target: &Target, kind: NSEventType, clicks: isize, pressure: f32) -> Option<Retained<NSEvent>> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        target.point,
        NSEventModifierFlags::empty(),
        now(),
        target.window.windowNumber(),
        None,
        0,
        clicks,
        pressure,
    )
}

fn middle(event: &NSEvent) -> Option<Retained<NSEvent>> {
    let event = event.CGEvent()?;
    CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventButtonNumber, MIDDLE);
    NSEvent::eventWithCGEvent(&event)
}

pub(crate) fn click(view: &WKWebView, x: f64, y: f64, button: u8, count: u8) {
    let Some(target) = target(view, x, y) else {
        return;
    };
    if let Some(moved) = mouse_event(&target, NSEventType::MouseMoved, 0, 0.0) {
        view.mouseMoved(&moved);
    }
    let (down_kind, up_kind) = match button {
        0 => (NSEventType::LeftMouseDown, NSEventType::LeftMouseUp),
        2 => (NSEventType::RightMouseDown, NSEventType::RightMouseUp),
        _ => (NSEventType::OtherMouseDown, NSEventType::OtherMouseUp),
    };
    for clicks in 1..=isize::from(count.max(1)) {
        let (Some(down), Some(up)) = (mouse_event(&target, down_kind, clicks, 1.0), mouse_event(&target, up_kind, clicks, 0.0)) else {
            return;
        };
        match button {
            0 => {
                view.mouseDown(&down);
                view.mouseUp(&up);
            }
            2 => {
                view.rightMouseDown(&down);
                view.rightMouseUp(&up);
            }
            _ => {
                if let (Some(down), Some(up)) = (middle(&down), middle(&up)) {
                    view.otherMouseDown(&down);
                    view.otherMouseUp(&up);
                }
            }
        }
    }
}

pub(crate) fn borrows_keyboard() -> bool {
    BORROWS.get()
}

fn focus(view: &WKWebView) -> Option<Retained<NSWindow>> {
    let window = view.window()?;
    let focused =
        window.firstResponder().is_some_and(|responder| Retained::as_ptr(&responder).cast::<()>() == std::ptr::from_ref(view).cast::<()>());
    if !focused {
        BORROWS.set(true);
        window.makeFirstResponder(Some(view));
        BORROWS.set(false);
    }
    Some(window)
}

fn key_event(
    window: &NSWindow,
    kind: NSEventType,
    flags: NSEventModifierFlags,
    characters: &str,
    unmodified: &str,
    code: u16,
) -> Option<Retained<NSEvent>> {
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        kind,
        NSPoint::new(0.0, 0.0),
        flags,
        now(),
        window.windowNumber(),
        None,
        &ns(characters),
        &ns(unmodified),
        false,
        code,
    )
}

pub(crate) fn key(view: &WKWebView, key: Key, modifiers: Modifiers) {
    let Some(window) = focus(view) else {
        return;
    };
    let Some(stroke) = key_stroke(key, modifiers) else {
        return;
    };
    let mut flags = modifier_flags(modifiers);
    if stroke.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    let events = (
        key_event(&window, NSEventType::KeyDown, flags, &stroke.characters, &stroke.unmodified, stroke.code),
        key_event(&window, NSEventType::KeyUp, flags, &stroke.characters, &stroke.unmodified, stroke.code),
    );
    let (Some(down), Some(up)) = events else {
        return;
    };
    let handled = modifiers.meta && view.performKeyEquivalent(&down);
    if !handled {
        view.keyDown(&down);
    }
    view.keyUp(&up);
}

pub(crate) fn text(view: &WKWebView, text: &str) {
    if focus(view).is_none() {
        return;
    }
    for c in text.chars() {
        if char_key(c).is_some() {
            key(view, Key::Char(c), Modifiers::default());
        } else {
            let piece = ns(&c.to_string());
            unsafe {
                let _: () = msg_send![view, insertText: &*piece];
            }
        }
    }
}

fn clamp_delta(delta: f64) -> i32 {
    delta.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

pub(crate) fn scroll(mtm: MainThreadMarker, view: &WKWebView, x: f64, y: f64, dx: f64, dy: f64) {
    let Some(target) = target(view, x, y) else {
        return;
    };
    let Some(event) = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, clamp_delta(-dy), clamp_delta(-dx), 0) else {
        return;
    };
    let screen = target.window.convertPointToScreen(target.point);
    let location = CGPoint::new(screen.x, primary_screen_height(mtm) - screen.y);
    let number = i64::try_from(target.window.windowNumber()).unwrap_or(0);
    CGEvent::set_location(Some(&event), location);
    CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventWindowUnderMousePointer, number);
    CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent, number);
    if let Some(wheel) = NSEvent::eventWithCGEvent(&event) {
        view.scrollWheel(&wheel);
    }
}
