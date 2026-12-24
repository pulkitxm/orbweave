use std::ffi::c_int;

use super::address::headless;
use super::ffi::{
    FALSE, Ptr, TRUE, connect, cstring, disconnect_data, gtk_widget_get_height, gtk_widget_get_width, gtk_widget_set_size_request,
    gtk_widget_set_visible, gtk_window_destroy, gtk_window_is_active, gtk_window_new, gtk_window_present, gtk_window_set_child,
    gtk_window_set_decorated, gtk_window_set_default_size, gtk_window_set_title,
};
use super::layout::{self, pixels};
use super::runtime;
use crate::types::{Event, WindowId, WindowOptions};

const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
pub(crate) const HEADLESS_VARIABLE: &str = "ORBWEAVE_HEADLESS";

pub(crate) struct WindowParts {
    pub window: Ptr,
    pub content: Ptr,
    pub requested: (f64, f64),
    pub shortcuts: Option<Ptr>,
}

pub(crate) struct HostParts {
    pub _window: Ptr,
    pub content: Ptr,
    pub size: (f64, f64),
    pub mapped: bool,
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

pub(crate) fn build_window(id: WindowId, options: &WindowOptions) -> WindowParts {
    let requested = options.frame.map_or(DEFAULT_SIZE, |frame| (frame.width, frame.height));
    let window = unsafe { gtk_window_new() };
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
        unsafe { gtk_window_destroy(self.window) };
    }
}

pub(crate) fn headless_hosts() -> bool {
    headless(std::env::var(HEADLESS_VARIABLE).ok().as_deref())
}

pub(crate) fn build_host(width: f64, height: f64) -> HostParts {
    let window = unsafe { gtk_window_new() };
    let content = layout::container();
    let title = cstring("orbweave background host");
    unsafe {
        gtk_window_set_title(window, title.as_ptr());
        gtk_window_set_decorated(window, FALSE);
        gtk_window_set_default_size(window, pixels(width), pixels(height));
        gtk_window_set_child(window, content);
    }
    let mapped = headless_hosts();
    let host = HostParts { _window: window, content, size: (width, height), mapped };
    if mapped {
        unsafe { gtk_widget_set_visible(window, TRUE) };
    } else {
        host.refresh();
    }
    host
}

impl HostParts {
    pub(crate) fn refresh(&self) {
        if !self.mapped {
            layout::allocate_detached(self.content, self.size.0, self.size.1);
        }
    }
}
