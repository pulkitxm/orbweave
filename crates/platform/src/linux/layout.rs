use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_int;

use super::dispatch;
use super::ffi::{
    GdkRectangle, Ptr, gtk_box_new, gtk_custom_layout_new, gtk_widget_allocate, gtk_widget_get_first_child, gtk_widget_get_next_sibling,
    gtk_widget_get_parent, gtk_widget_measure, gtk_widget_queue_allocate, gtk_widget_set_layout_manager, gtk_widget_size_allocate,
};
use super::runtime;
use crate::types::{Event, Rect, WindowId};

const HORIZONTAL: c_int = 0;
const VERTICAL: c_int = 1;

type Watched = HashMap<usize, (WindowId, (c_int, c_int))>;

thread_local! {
    static FRAMES: RefCell<HashMap<usize, Rect>> = RefCell::new(HashMap::new());
    static FILLED: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
    static WATCHED: RefCell<Watched> = RefCell::new(HashMap::new());
}

fn key(widget: Ptr) -> usize {
    widget as usize
}

pub(crate) fn container() -> Ptr {
    let widget = unsafe { gtk_box_new(VERTICAL, 0) };
    let manager = unsafe { gtk_custom_layout_new(std::ptr::null_mut(), measure, allocate) };
    unsafe { gtk_widget_set_layout_manager(widget, manager) };
    widget
}

pub(crate) fn watch(container: Ptr, window: WindowId, size: (f64, f64)) {
    WATCHED.with_borrow_mut(|watched| watched.insert(key(container), (window, (pixels(size.0), pixels(size.1)))));
}

pub(crate) fn unwatch(container: Ptr) {
    WATCHED.with_borrow_mut(|watched| watched.remove(&key(container)));
}

pub(crate) fn set_frame(widget: Ptr, frame: Rect) {
    FRAMES.with_borrow_mut(|frames| frames.insert(key(widget), frame));
    let parent = unsafe { gtk_widget_get_parent(widget) };
    if !parent.is_null() {
        unsafe { gtk_widget_queue_allocate(parent) };
    }
}

pub(crate) fn forget(widget: Ptr) {
    FRAMES.with_borrow_mut(|frames| frames.remove(&key(widget)));
    FILLED.with_borrow_mut(|filled| filled.remove(&key(widget)));
}

pub(crate) fn set_filled(widget: Ptr, filled: bool) {
    FILLED.with_borrow_mut(|set| {
        if filled {
            set.insert(key(widget));
        } else {
            set.remove(&key(widget));
        }
    });
}

pub(crate) fn allocate_detached(container: Ptr, width: f64, height: f64) {
    let (mut minimum, mut natural) = (0, 0);
    let null = std::ptr::null_mut();
    unsafe {
        gtk_widget_measure(container, HORIZONTAL, -1, &mut minimum, &mut natural, null, null);
        gtk_widget_measure(container, VERTICAL, -1, &mut minimum, &mut natural, null, null);
        gtk_widget_allocate(container, pixels(width), pixels(height), -1, std::ptr::null_mut());
    }
}

pub(crate) fn pixels(value: f64) -> c_int {
    value.round().clamp(0.0, f64::from(c_int::MAX)) as c_int
}

pub(crate) fn placement(frame: Option<Rect>, parent: (c_int, c_int), minimum: (c_int, c_int)) -> GdkRectangle {
    let frame = frame.unwrap_or_else(|| Rect::new(0.0, 0.0, f64::from(parent.0), f64::from(parent.1)));
    GdkRectangle {
        x: frame.x.round() as c_int,
        y: frame.y.round() as c_int,
        width: pixels(frame.width).max(minimum.0),
        height: pixels(frame.height).max(minimum.1),
    }
}

unsafe extern "C" fn measure(
    _widget: Ptr,
    _orientation: c_int,
    _for_size: c_int,
    minimum: *mut c_int,
    natural: *mut c_int,
    minimum_baseline: *mut c_int,
    natural_baseline: *mut c_int,
) {
    for (slot, value) in [(minimum, 0), (natural, 0), (minimum_baseline, -1), (natural_baseline, -1)] {
        if !slot.is_null() {
            unsafe { *slot = value };
        }
    }
}

fn child_minimum(child: Ptr) -> (c_int, c_int) {
    let (mut width, mut height, mut natural) = (0, 0, 0);
    let null = std::ptr::null_mut();
    unsafe {
        gtk_widget_measure(child, HORIZONTAL, -1, &mut width, &mut natural, null, null);
        gtk_widget_measure(child, VERTICAL, -1, &mut height, &mut natural, null, null);
    }
    (width, height)
}

unsafe extern "C" fn allocate(widget: Ptr, width: c_int, height: c_int, _baseline: c_int) {
    let mut child = unsafe { gtk_widget_get_first_child(widget) };
    while !child.is_null() {
        let filled = FILLED.with_borrow(|filled| filled.contains(&key(child)));
        let frame = if filled { None } else { FRAMES.with_borrow(|frames| frames.get(&key(child)).copied()) };
        let rectangle = placement(frame, (width, height), child_minimum(child));
        unsafe { gtk_widget_size_allocate(child, &rectangle, -1) };
        child = unsafe { gtk_widget_get_next_sibling(child) };
    }
    let resized = WATCHED.with_borrow_mut(|watched| {
        let (window, size) = watched.get_mut(&key(widget))?;
        if *size == (width, height) {
            return None;
        }
        *size = (width, height);
        Some(*window)
    });
    if let Some(window) = resized {
        dispatch::idle(move || {
            runtime::emit(Event::WindowResized { window, width: f64::from(width), height: f64::from(height) });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_and_respect_minimum_sizes() {
        let placed = placement(Some(Rect::new(10.4, 20.6, 300.2, 199.5)), (800, 600), (0, 0));
        assert_eq!((placed.x, placed.y, placed.width, placed.height), (10, 21, 300, 200));
        let clamped = placement(Some(Rect::new(0.0, 0.0, -5.0, 10.0)), (800, 600), (20, 30));
        assert_eq!((clamped.width, clamped.height), (20, 30));
    }

    #[test]
    fn children_without_frames_fill_the_parent() {
        let placed = placement(None, (640, 480), (0, 0));
        assert_eq!((placed.x, placed.y, placed.width, placed.height), (0, 0, 640, 480));
    }

    #[test]
    fn pixels_never_go_negative() {
        assert_eq!(pixels(-3.0), 0);
        assert_eq!(pixels(2.5), 3);
    }
}
