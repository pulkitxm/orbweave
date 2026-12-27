use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_int;

use super::accessible;
use super::address::headless;
use super::browse;
use super::ffi::{
    FALSE, Ptr, TRUE, connect, cstring, disconnect_data, g_object_ref, g_object_unref, gtk_widget_get_height, gtk_widget_get_width,
    gtk_widget_insert_after, gtk_widget_queue_allocate, gtk_widget_set_can_focus, gtk_widget_set_can_target, gtk_widget_set_opacity,
    gtk_widget_set_size_request, gtk_widget_set_visible, gtk_widget_unparent, gtk_window_destroy, gtk_window_get_focus,
    gtk_window_is_active, gtk_window_new, gtk_window_present, gtk_window_set_child, gtk_window_set_decorated, gtk_window_set_default_size,
    gtk_window_set_title,
};
use super::identity;
use super::layout::{self, pixels};
use super::registry;
use super::runtime;
use crate::slices::BrowseEvent;
use crate::types::{Event, Rect, WebViewId, WindowId, WindowOptions};

const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
const STAGE_OPACITY: f64 = 1.0 / 255.0;
pub(crate) const HEADLESS_VARIABLE: &str = "ORBWEAVE_HEADLESS";

thread_local! {
    static PAGES: RefCell<HashMap<WindowId, WebViewId>> = RefCell::new(HashMap::new());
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

unsafe extern "C" fn on_focus_moved(window: Ptr, _spec: Ptr, data: Ptr) {
    let page = registry::id_for(unsafe { gtk_window_get_focus(window) }).filter(|view| !registry::is_interface(*view));
    if let Some(page) = page {
        PAGES.with_borrow_mut(|pages| pages.insert(window_id(data), page));
        runtime::emit(Event::Browse(BrowseEvent::PageFocused(page)));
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
        gtk_widget_set_opacity(content, STAGE_OPACITY);
    }
    accessible::hide(content);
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
        gtk_window_set_child(window, content);
    }
    hide_stage(content);
    connect(window, c"close-request", on_host_close_request as Ptr, std::ptr::null_mut());
    let mode = if headless_hosts() { HostMode::Mapped } else { HostMode::Detached };
    let host = HostParts { window, content, size: (width, height), mode };
    if mode == HostMode::Mapped {
        unsafe { gtk_widget_set_visible(window, TRUE) };
    } else {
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
            gtk_widget_insert_after(self.content, stage, std::ptr::null_mut());
            g_object_unref(self.content);
        }
        layout::set_frame(self.content, Rect::new(0.0, 0.0, self.size.0, self.size.1));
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
