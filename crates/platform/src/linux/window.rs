use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_int, c_uint};

use super::accessible;
use super::address::headless;
use super::browse;
use super::ffi::{
    FALSE, Ptr, TRUE, connect, cstring, disconnect_data, g_object_ref, g_object_unref, gdk_event_get_event_type,
    gtk_event_controller_key_new, gtk_event_controller_legacy_new, gtk_event_controller_set_propagation_phase, gtk_widget_add_controller,
    gtk_widget_get_height, gtk_widget_get_parent, gtk_widget_get_width, gtk_widget_grab_focus, gtk_widget_insert_after,
    gtk_widget_queue_allocate, gtk_widget_set_can_focus, gtk_widget_set_can_target, gtk_widget_set_overflow, gtk_widget_set_size_request,
    gtk_widget_set_visible, gtk_widget_unparent, gtk_window_destroy, gtk_window_get_focus, gtk_window_is_active, gtk_window_new,
    gtk_window_present, gtk_window_set_child, gtk_window_set_decorated, gtk_window_set_default_size, gtk_window_set_title,
};
use super::identity;
use super::layout::{self, OVERFLOW_HIDDEN, pixels};
use super::menu::{ALT_MASK, CONTROL_MASK, PHASE_CAPTURE, SHIFT_MASK};
use super::registry;
use super::runtime;
use crate::slices::BrowseEvent;
use crate::types::{Event, Rect, WebViewId, WindowId, WindowOptions};

const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
const TAB: c_uint = 0xff09;
const BACK_TAB: c_uint = 0xfe20;
const MODIFIER_KEYS: std::ops::RangeInclusive<c_uint> = 0xffe1..=0xffee;
const BUTTON_PRESS: c_int = 2;
const TOUCH_BEGIN: c_int = 17;
const CLIPPED_AWAY: Rect = Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
pub(crate) const HEADLESS_VARIABLE: &str = "ORBWEAVE_HEADLESS";

thread_local! {
    static PAGES: RefCell<HashMap<WindowId, WebViewId>> = RefCell::new(HashMap::new());
    static POPUPS: RefCell<HashMap<WindowId, usize>> = RefCell::new(HashMap::new());
    static STEP: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) struct WindowParts {
    pub window: Ptr,
    pub content: Ptr,
    pub requested: (f64, f64),
    pub shortcuts: Option<[Ptr; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostMode {
    Detached,
    Mapped,
    Docked(WindowId),
}

pub(crate) struct HostParts {
    pub window: Ptr,
    pub content: Ptr,
    pub size: (f64, f64),
    pub mode: HostMode,
}

fn window_data(id: WindowId) -> Ptr {
    id.0 as usize as Ptr
}

fn window_id(data: Ptr) -> WindowId {
    WindowId(u32::try_from(data as usize).unwrap_or(0))
}

unsafe extern "C" fn on_close_request(_window: Ptr, data: Ptr) -> c_int {
    runtime::emit(Event::WindowCloseRequested(window_id(data)));
    TRUE
}

unsafe extern "C" fn on_active_changed(window: Ptr, _spec: Ptr, data: Ptr) {
    let focused = unsafe { gtk_window_is_active(window) } != FALSE;
    runtime::emit(Event::WindowFocusChanged { window: window_id(data), focused });
}

fn view_around(widget: Ptr) -> Option<Ptr> {
    let up = |inner: &Ptr| Some(unsafe { gtk_widget_get_parent(*inner) }).filter(|outer| !outer.is_null());
    std::iter::successors(up(&widget), up).find(|outer| registry::id_for(*outer).is_some())
}

unsafe extern "C" fn on_focus_moved(window: Ptr, _spec: Ptr, data: Ptr) {
    let focus = unsafe { gtk_window_get_focus(window) };
    let around = if focus.is_null() { None } else { view_around(focus) };
    let left = POPUPS.with_borrow_mut(|popups| match around {
        Some(view) => popups.insert(window_id(data), view as usize),
        None => popups.remove(&window_id(data)),
    });
    if let Some(left) = left.map(|left| left as Ptr).filter(|left| focus.is_null() && registry::id_for(*left).is_some()) {
        unsafe { gtk_widget_grab_focus(left) };
        return;
    }
    let Some(view) = registry::id_for(focus) else { return };
    if !registry::is_interface(view) {
        PAGES.with_borrow_mut(|pages| pages.insert(window_id(data), view));
        runtime::emit(Event::Browse(BrowseEvent::PageFocused(view)));
    }
    if let Some(backwards) = STEP.take() {
        runtime::emit(Event::Browse(BrowseEvent::SteppedInto { webview: view, backwards }));
    }
}

fn step(key: c_uint, state: c_uint) -> Option<bool> {
    let held = state & (CONTROL_MASK | ALT_MASK) != 0;
    (!held && [TAB, BACK_TAB].contains(&key)).then_some(key == BACK_TAB || state & SHIFT_MASK != 0)
}

unsafe extern "C" fn on_key(_controller: Ptr, key: c_uint, _code: c_uint, state: c_uint, _data: Ptr) -> c_int {
    if !MODIFIER_KEYS.contains(&key) {
        STEP.set(step(key, state));
    }
    FALSE
}

unsafe extern "C" fn on_event(_controller: Ptr, event: Ptr, _data: Ptr) -> c_int {
    if [BUTTON_PRESS, TOUCH_BEGIN].contains(&unsafe { gdk_event_get_event_type(event) }) {
        STEP.set(None);
    }
    FALSE
}

pub(crate) fn focus(view: Ptr) {
    STEP.set(None);
    unsafe { gtk_widget_grab_focus(view) };
}

fn watch_steps(window: Ptr) {
    unsafe {
        let keys = gtk_event_controller_key_new();
        gtk_event_controller_set_propagation_phase(keys, PHASE_CAPTURE);
        connect(keys, c"key-pressed", on_key as Ptr, std::ptr::null_mut());
        gtk_widget_add_controller(window, keys);
        let presses = gtk_event_controller_legacy_new();
        gtk_event_controller_set_propagation_phase(presses, PHASE_CAPTURE);
        connect(presses, c"event", on_event as Ptr, std::ptr::null_mut());
        gtk_widget_add_controller(window, presses);
    }
}

pub(crate) fn last_page(id: WindowId) -> Option<WebViewId> {
    PAGES.with_borrow(|pages| pages.get(&id).copied())
}

pub(crate) fn build_window(id: WindowId, options: &WindowOptions) -> WindowParts {
    let requested = options.frame.map_or(DEFAULT_SIZE, |frame| (frame.width, frame.height));
    let window = unsafe { gtk_window_new() };
    identity::mark(window);
    let content = layout::container();
    let title = cstring(&options.title);
    unsafe {
        gtk_window_set_title(window, title.as_ptr());
        gtk_window_set_default_size(window, pixels(requested.0), pixels(requested.1));
        gtk_widget_set_size_request(content, pixels(options.min_size.0), pixels(options.min_size.1));
        gtk_window_set_child(window, content);
    }
    layout::watch(content, id, requested);
    let data = window_data(id);
    connect(window, c"close-request", on_close_request as Ptr, data);
    connect(window, c"notify::is-active", on_active_changed as Ptr, data);
    connect(window, c"notify::focus-widget", on_focus_moved as Ptr, data);
    watch_steps(window);
    unsafe { gtk_window_present(window) };
    WindowParts { window, content, requested, shortcuts: None }
}

impl WindowParts {
    pub(crate) fn content_size(&self) -> (f64, f64) {
        let (width, height) = unsafe { (gtk_widget_get_width(self.content), gtk_widget_get_height(self.content)) };
        if width > 0 && height > 0 { (f64::from(width), f64::from(height)) } else { self.requested }
    }

    pub(crate) fn destroy(self, id: WindowId) {
        disconnect_data(self.window, window_data(id));
        layout::unwatch(self.content);
        PAGES.with_borrow_mut(|pages| pages.remove(&id));
        POPUPS.with_borrow_mut(|popups| popups.remove(&id));
        browse::dismiss_window(self.window);
        unsafe { gtk_window_destroy(self.window) };
    }
}

pub(crate) fn headless_hosts() -> bool {
    headless(std::env::var(HEADLESS_VARIABLE).ok().as_deref())
}

unsafe extern "C" fn on_host_close_request(_window: Ptr, _data: Ptr) -> c_int {
    TRUE
}

fn hide_stage(content: Ptr) {
    unsafe {
        gtk_widget_set_can_target(content, FALSE);
        gtk_widget_set_can_focus(content, FALSE);
        gtk_widget_set_overflow(content, OVERFLOW_HIDDEN);
    }
    accessible::hide(content);
}

fn set_stage(content: Ptr, stage: Ptr) {
    unsafe { gtk_widget_insert_after(content, stage, std::ptr::null_mut()) };
    layout::set_frame(content, CLIPPED_AWAY);
}

pub(crate) fn build_host(width: f64, height: f64) -> HostParts {
    let window = unsafe { gtk_window_new() };
    identity::mark(window);
    let content = layout::container();
    let title = cstring("orbweave background host");
    unsafe {
        gtk_window_set_title(window, title.as_ptr());
        gtk_window_set_decorated(window, FALSE);
        gtk_window_set_default_size(window, pixels(width), pixels(height));
    }
    hide_stage(content);
    connect(window, c"close-request", on_host_close_request as Ptr, std::ptr::null_mut());
    let mode = if headless_hosts() { HostMode::Mapped } else { HostMode::Detached };
    let host = HostParts { window, content, size: (width, height), mode };
    if mode == HostMode::Mapped {
        let stage = layout::container();
        unsafe { gtk_window_set_child(window, stage) };
        set_stage(content, stage);
        unsafe { gtk_widget_set_visible(window, TRUE) };
    } else {
        unsafe { gtk_window_set_child(window, content) };
        host.refresh();
    }
    host
}

impl HostParts {
    pub(crate) fn refresh(&self) {
        match self.mode {
            HostMode::Detached => layout::allocate_detached(self.content, self.size.0, self.size.1),
            HostMode::Docked(_) => unsafe { gtk_widget_queue_allocate(self.content) },
            HostMode::Mapped => {}
        }
    }

    pub(crate) fn dock(&mut self, window: WindowId, stage: Ptr) {
        if self.mode != HostMode::Detached {
            return;
        }
        unsafe {
            g_object_ref(self.content);
            gtk_window_set_child(self.window, std::ptr::null_mut());
            set_stage(self.content, stage);
            g_object_unref(self.content);
        }
        self.mode = HostMode::Docked(window);
    }

    pub(crate) fn undock(&mut self) {
        if !matches!(self.mode, HostMode::Docked(_)) {
            return;
        }
        layout::forget(self.content);
        unsafe {
            g_object_ref(self.content);
            gtk_widget_unparent(self.content);
            gtk_window_set_child(self.window, self.content);
            g_object_unref(self.content);
        }
        self.mode = HostMode::Detached;
        self.refresh();
    }
}
