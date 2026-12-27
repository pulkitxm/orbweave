use std::cell::Cell;
use std::ffi::c_int;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use super::ffi::{
    FALSE, GError, GValue, Ptr, borrowed, cstring, g_app_info_launch_default_for_uri_async, g_app_info_launch_default_for_uri_finish,
    g_dbus_connection_call, g_dbus_connection_call_finish, g_error_free, g_file_get_uri, g_file_new_for_path, g_file_query_default_handler,
    g_main_context_iteration, g_object_unref, g_value_get_string, g_value_init, g_value_unset, g_variant_builder_add_value,
    g_variant_builder_end, g_variant_builder_new, g_variant_builder_unref, g_variant_new_string, g_variant_new_tuple, g_variant_type_free,
    g_variant_type_new, g_variant_unref, gdk_clipboard_get_content, gdk_clipboard_is_local, gdk_clipboard_read_text_async,
    gdk_clipboard_read_text_finish, gdk_clipboard_set_text, gdk_content_provider_get_value, gdk_display_get_clipboard,
    gdk_display_get_default, owned, take_error,
};
use super::{dispatch, session_bus};

const TYPE_STRING: usize = 16 << 2;
const CALL_TIMEOUT_MS: c_int = 5000;
const CLIPBOARD_WAIT: Duration = Duration::from_secs(2);

unsafe extern "C" fn on_launched(_source: Ptr, result: Ptr, _data: Ptr) {
    let mut error: *mut GError = std::ptr::null_mut();
    if unsafe { g_app_info_launch_default_for_uri_finish(result, &mut error) } == FALSE {
        eprintln!("orbweave-platform: no app opened the address: {}", take_error(error));
    }
}

pub(crate) fn launch(uri: &str) {
    let uri = cstring(uri);
    let null = std::ptr::null_mut();
    unsafe { g_app_info_launch_default_for_uri_async(uri.as_ptr(), null, null, Some(on_launched), null) };
}

fn portals_open_files() -> bool {
    Path::new("/.flatpak-info").exists() || std::env::var_os("SNAP").is_some()
}

pub(crate) fn has_app_for(path: &Path) -> bool {
    if !path.exists() || portals_open_files() {
        return path.exists();
    }
    let path = cstring(&path.to_string_lossy());
    let mut error: *mut GError = std::ptr::null_mut();
    unsafe {
        let file = g_file_new_for_path(path.as_ptr());
        let app = g_file_query_default_handler(file, std::ptr::null_mut(), &mut error);
        g_object_unref(file);
        if app.is_null() {
            take_error(error);
            return false;
        }
        g_object_unref(app);
    }
    true
}

pub(crate) fn open_external(url: &str) {
    launch(url);
}

pub(crate) fn file_uri(path: &Path) -> Option<String> {
    let path = cstring(&path.to_string_lossy());
    let file = unsafe { g_file_new_for_path(path.as_ptr()) };
    let uri = owned(unsafe { g_file_get_uri(file) });
    unsafe { g_object_unref(file) };
    uri
}

struct RevealJob {
    fallback: Option<String>,
}

unsafe extern "C" fn on_revealed(source: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<RevealJob>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let reply = unsafe { g_dbus_connection_call_finish(source, result, &mut error) };
    if !reply.is_null() {
        unsafe { g_variant_unref(reply) };
    }
    if !error.is_null() {
        unsafe { g_error_free(error) };
        if let Some(folder) = &job.fallback {
            launch(folder);
        }
    }
}

fn show_items_parameters(uri: &str) -> Ptr {
    let kind = cstring("as");
    let (uri, startup) = (cstring(uri), cstring(""));
    unsafe {
        let array_type = g_variant_type_new(kind.as_ptr());
        let builder = g_variant_builder_new(array_type);
        g_variant_type_free(array_type);
        g_variant_builder_add_value(builder, g_variant_new_string(uri.as_ptr()));
        let items = g_variant_builder_end(builder);
        g_variant_builder_unref(builder);
        let children = [items, g_variant_new_string(startup.as_ptr())];
        g_variant_new_tuple(children.as_ptr(), children.len())
    }
}

pub(crate) fn reveal_path(path: &Path) {
    let Some(uri) = file_uri(path) else {
        return;
    };
    let fallback = path.parent().and_then(file_uri);
    session_bus::with(move |bus| show_in_folder(bus, &uri, fallback));
}

fn show_in_folder(bus: Ptr, uri: &str, fallback: Option<String>) {
    if bus.is_null() {
        if let Some(folder) = fallback {
            launch(&folder);
        }
        return;
    }
    let (name, object, interface, method) = (
        cstring("org.freedesktop.FileManager1"),
        cstring("/org/freedesktop/FileManager1"),
        cstring("org.freedesktop.FileManager1"),
        cstring("ShowItems"),
    );
    let data = Box::into_raw(Box::new(RevealJob { fallback })).cast();
    unsafe {
        g_dbus_connection_call(
            bus,
            name.as_ptr(),
            object.as_ptr(),
            interface.as_ptr(),
            method.as_ptr(),
            show_items_parameters(uri),
            std::ptr::null_mut(),
            0,
            CALL_TIMEOUT_MS,
            std::ptr::null_mut(),
            Some(on_revealed),
            data,
        );
    }
}

fn clipboard() -> Ptr {
    let display = unsafe { gdk_display_get_default() };
    if display.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { gdk_display_get_clipboard(display) }
}

pub(crate) fn clipboard_set(text: &str) {
    let board = clipboard();
    if !board.is_null() {
        let text = cstring(text);
        unsafe { gdk_clipboard_set_text(board, text.as_ptr()) };
    }
}

fn local_text(board: Ptr) -> Option<String> {
    let provider = unsafe { gdk_clipboard_get_content(board) };
    if provider.is_null() {
        return None;
    }
    let mut value = GValue::zeroed();
    let mut error: *mut GError = std::ptr::null_mut();
    unsafe { g_value_init(&mut value, TYPE_STRING) };
    let read = unsafe { gdk_content_provider_get_value(provider, &mut value, &mut error) } != FALSE;
    let text = read.then(|| borrowed(unsafe { g_value_get_string(&value) }));
    unsafe { g_value_unset(&mut value) };
    if !error.is_null() {
        unsafe { g_error_free(error) };
    }
    text
}

struct ReadJob {
    done: Rc<Cell<bool>>,
    text: Rc<Cell<Option<String>>>,
}

unsafe extern "C" fn on_text_read(source: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<ReadJob>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let text = owned(unsafe { gdk_clipboard_read_text_finish(source, result, &mut error) });
    if !error.is_null() {
        unsafe { g_error_free(error) };
    }
    job.text.set(text);
    job.done.set(true);
}

pub(crate) fn clipboard_get() -> Option<String> {
    let board = clipboard();
    if board.is_null() {
        return None;
    }
    if unsafe { gdk_clipboard_is_local(board) } != FALSE {
        return local_text(board);
    }
    let done = Rc::new(Cell::new(false));
    let text = Rc::new(Cell::new(None));
    let job = Box::new(ReadJob { done: Rc::clone(&done), text: Rc::clone(&text) });
    unsafe { gdk_clipboard_read_text_async(board, std::ptr::null_mut(), Some(on_text_read), Box::into_raw(job).cast()) };
    let expired = Rc::new(Cell::new(false));
    let timer = Rc::clone(&expired);
    dispatch::after(CLIPBOARD_WAIT, move || timer.set(true));
    while !done.get() && !expired.get() {
        unsafe { g_main_context_iteration(std::ptr::null_mut(), 1) };
    }
    text.take()
}
