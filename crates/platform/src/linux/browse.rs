use std::cell::RefCell;
use std::ffi::{CStr, c_int};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::desktop::file_uri;
use super::ffi::{
    FALSE, GError, Ptr, TRUE, connect, cstring, disconnect_data, g_app_info_launch_default_for_uri, g_error_free, g_file_new_for_path,
    g_object_ref, g_object_unref, gtk_widget_get_first_child, gtk_widget_get_native, gtk_widget_get_next_sibling, gtk_window_destroy,
    gtk_window_present, owned, take_error, webkit_print_operation_new, webkit_print_operation_print,
    webkit_print_operation_set_print_settings,
};
use super::ffi_page::{
    g_cancellable_cancel, g_cancellable_new, g_file_get_path, g_list_model_get_item, g_list_model_get_n_items, g_type_name_from_instance,
    gtk_dialog_error_quark, gtk_dialog_response, gtk_file_dialog_new, gtk_file_dialog_open, gtk_file_dialog_open_finish,
    gtk_file_dialog_open_multiple, gtk_file_dialog_open_multiple_finish, gtk_file_dialog_save, gtk_file_dialog_save_finish,
    gtk_file_dialog_set_initial_folder, gtk_file_dialog_set_initial_name, gtk_print_unix_dialog_get_page_setup,
    gtk_print_unix_dialog_get_settings, gtk_print_unix_dialog_new, gtk_print_unix_dialog_set_embed_page_setup,
    gtk_print_unix_dialog_set_manual_capabilities, gtk_window_get_toplevels, has_file_dialog, webkit_print_operation_set_page_setup,
    webkit_web_view_download_uri, webkit_web_view_reload_bypass_cache,
};
use super::navigation::error_text;
use super::registry::{id_from, is_hosted};
use super::window::headless_hosts;
use super::{dispatch, download, runtime, ui};
use crate::launch::has_scheme;
use crate::slices::browse::Destination;
use crate::types::{Reply, WebViewId, WindowId};

const RESPONSE_OK: c_int = -5;
const RESPONSE_CANCEL: c_int = -6;
const DIALOG_ERROR_FAILED: c_int = 0;
const PRINT_DIALOG: &CStr = c"GtkPrintUnixDialog";
const PATH_BAR: &CStr = c"GtkPathBar";
const PATH_BAR_BUTTONS: &CStr = c"GtkBox";
const PATH_BAR_LOOKUPS: Duration = Duration::from_secs(2);
const PRINT_PAGE_SET: c_int = 1;
const PRINT_COPIES: c_int = 1 << 1;
const PRINT_COLLATE: c_int = 1 << 2;
const PRINT_REVERSE: c_int = 1 << 3;
const PRINT_SCALE: c_int = 1 << 4;
const PRINT_NUMBER_UP: c_int = 1 << 8;
const PRINT_NUMBER_UP_LAYOUT: c_int = 1 << 9;
const WEBKIT_PRINT_CAPABILITIES: c_int =
    PRINT_PAGE_SET | PRINT_COPIES | PRINT_COLLATE | PRINT_REVERSE | PRINT_SCALE | PRINT_NUMBER_UP | PRINT_NUMBER_UP_LAYOUT;

#[derive(Clone, Copy)]
struct Owner {
    page: Option<WebViewId>,
    window: Ptr,
}

struct OpenDialog {
    dialog: Ptr,
    owner: Owner,
    cancellable: Ptr,
    path_bars: Vec<Ptr>,
}

struct PrintDialog {
    dialog: Ptr,
    owner: Owner,
}

thread_local! {
    static OPEN: RefCell<Vec<OpenDialog>> = const { RefCell::new(Vec::new()) };
    static PRINTING: RefCell<Vec<PrintDialog>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"print", on_print as Ptr, data);
}

pub(crate) fn dismiss_page(page: WebViewId) {
    dismiss(|owner| owner.page == Some(page));
}

pub(crate) fn dismiss_window(window: Ptr) {
    dismiss(|owner| owner.window == window);
}

pub(crate) fn dismiss_all() {
    dismiss(|_| true);
}

fn dismiss(owned_by: impl Fn(&Owner) -> bool) {
    let files =
        OPEN.with_borrow(|open| open.iter().filter(|entry| owned_by(&entry.owner)).map(|entry| entry.cancellable).collect::<Vec<_>>());
    for cancellable in files {
        unsafe { g_cancellable_cancel(cancellable) };
    }
    let prints =
        PRINTING.with_borrow(|open| open.iter().filter(|entry| owned_by(&entry.owner)).map(|entry| entry.dialog).collect::<Vec<_>>());
    for dialog in prints {
        unsafe { gtk_dialog_response(dialog, RESPONSE_CANCEL) };
    }
}

pub(crate) fn windows_stay_hidden() -> bool {
    crate::hidden::is_hidden() || headless_hosts()
}

unsafe extern "C" fn on_print_failed(_operation: Ptr, error: *mut GError, _data: Ptr) {
    eprintln!("orbweave-platform: printing failed: {}", error_text(error));
}

unsafe extern "C" fn on_print_finished(operation: Ptr, _data: Ptr) {
    unsafe { g_object_unref(operation) };
}

fn printing_in(window: Ptr) -> Option<Ptr> {
    PRINTING.with_borrow(|open| open.iter().find(|entry| entry.owner.window == window).map(|entry| entry.dialog))
}

fn track_print_dialog(dialog: Ptr, owner: Owner) {
    connect(dialog, c"close-request", on_print_close as Ptr, std::ptr::null_mut());
    connect(dialog, c"response", on_print_answered as Ptr, std::ptr::null_mut());
    PRINTING.with_borrow_mut(|open| open.push(PrintDialog { dialog, owner }));
}

unsafe extern "C" fn on_print_close(dialog: Ptr, _data: Ptr) -> c_int {
    unsafe { gtk_dialog_response(dialog, RESPONSE_CANCEL) };
    TRUE
}

unsafe extern "C" fn on_print_answered(dialog: Ptr, _response: c_int, _data: Ptr) {
    PRINTING.with_borrow_mut(|open| open.retain(|entry| entry.dialog != dialog));
}

unsafe extern "C" fn on_print(view: Ptr, _operation: Ptr, data: Ptr) -> c_int {
    let page = id_from(data);
    let window = unsafe { gtk_widget_get_native(view) };
    if windows_stay_hidden() || is_hosted(page) || printing_in(window).is_some() {
        return TRUE;
    }
    dispatch::idle(move || {
        let known = PRINTING.with_borrow(|open| open.iter().map(|entry| entry.dialog).collect::<Vec<_>>());
        let opened = toplevels().into_iter().find(|dialog| is(*dialog, PRINT_DIALOG) && !known.contains(dialog));
        if let Some(dialog) = opened {
            track_print_dialog(dialog, Owner { page: Some(page), window });
        }
    });
    FALSE
}

unsafe extern "C" fn on_print_response(dialog: Ptr, response: c_int, view: Ptr) {
    unsafe {
        if response == RESPONSE_OK {
            let operation = webkit_print_operation_new(view);
            let settings = gtk_print_unix_dialog_get_settings(dialog);
            webkit_print_operation_set_print_settings(operation, settings);
            g_object_unref(settings);
            webkit_print_operation_set_page_setup(operation, gtk_print_unix_dialog_get_page_setup(dialog));
            connect(operation, c"failed", on_print_failed as Ptr, std::ptr::null_mut());
            connect(operation, c"finished", on_print_finished as Ptr, std::ptr::null_mut());
            webkit_print_operation_print(operation);
        }
        disconnect_data(dialog, view);
        gtk_window_destroy(dialog);
        g_object_unref(view);
    }
}

fn children(widget: Ptr) -> impl Iterator<Item = Ptr> {
    let present = |widget: Ptr| (!widget.is_null()).then_some(widget);
    std::iter::successors(present(unsafe { gtk_widget_get_first_child(widget) }), move |child| {
        present(unsafe { gtk_widget_get_next_sibling(*child) })
    })
}

fn is(widget: Ptr, kind: &CStr) -> bool {
    unsafe { CStr::from_ptr(g_type_name_from_instance(widget)) == kind }
}

fn descendant(widget: Ptr, kind: &CStr) -> Option<Ptr> {
    if is(widget, kind) {
        return Some(widget);
    }
    children(widget).find_map(|child| descendant(child, kind))
}

fn toplevels() -> Vec<Ptr> {
    let windows = unsafe { gtk_window_get_toplevels() };
    (0..unsafe { g_list_model_get_n_items(windows) })
        .map(|index| unsafe {
            let window = g_list_model_get_item(windows, index);
            g_object_unref(window);
            window
        })
        .collect()
}

fn opened(dialog: Ptr, owner: Owner, cancellable: Ptr) {
    OPEN.with_borrow_mut(|open| {
        let mut path_bars: Vec<Ptr> = toplevels().into_iter().filter_map(|window| descendant(window, PATH_BAR)).collect();
        path_bars.retain(|bar| !open.iter().any(|other| other.path_bars.contains(bar)));
        for bar in &path_bars {
            unsafe { g_object_ref(*bar) };
        }
        open.push(OpenDialog { dialog, owner, cancellable, path_bars });
    });
}

fn closed(dialog: Ptr) {
    let finished = OPEN.with_borrow_mut(|open| {
        let position = open.iter().position(|entry| entry.dialog == dialog)?;
        Some(open.remove(position))
    });
    let Some(OpenDialog { path_bars, cancellable, .. }) = finished else {
        return;
    };
    unsafe { g_object_unref(cancellable) };
    dispatch::after(PATH_BAR_LOOKUPS, move || {
        for bar in path_bars {
            if descendant(bar, PATH_BAR_BUTTONS).is_some_and(|buttons| children(buttons).next().is_some()) {
                unsafe { g_object_unref(bar) };
            }
        }
    });
}

struct FileJob {
    multiple: bool,
    reply: Box<dyn FnOnce(Vec<PathBuf>)>,
}

fn take_path(file: Ptr) -> Option<PathBuf> {
    let path = owned(unsafe { g_file_get_path(file) });
    unsafe { g_object_unref(file) };
    path.map(PathBuf::from)
}

fn chosen_paths(dialog: Ptr, result: Ptr, multiple: bool) -> Vec<PathBuf> {
    let mut error: *mut GError = std::ptr::null_mut();
    let chosen = unsafe {
        if multiple {
            gtk_file_dialog_open_multiple_finish(dialog, result, &mut error)
        } else {
            gtk_file_dialog_open_finish(dialog, result, &mut error)
        }
    };
    if chosen.is_null() {
        if !error.is_null() {
            unsafe { g_error_free(error) };
        }
        return Vec::new();
    }
    if !multiple {
        return take_path(chosen).into_iter().collect();
    }
    let count = unsafe { g_list_model_get_n_items(chosen) };
    let paths = (0..count).filter_map(|index| take_path(unsafe { g_list_model_get_item(chosen, index) })).collect();
    unsafe { g_object_unref(chosen) };
    paths
}

unsafe extern "C" fn on_files_chosen(dialog: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<FileJob>()) };
    closed(dialog);
    (job.reply)(chosen_paths(dialog, result, job.multiple));
}

fn chosen_save_path(dialog: Ptr, result: Ptr) -> Result<Option<PathBuf>, String> {
    let mut error: *mut GError = std::ptr::null_mut();
    let file = unsafe { gtk_file_dialog_save_finish(dialog, result, &mut error) };
    if !file.is_null() {
        return take_path(file).map(Some).ok_or_else(|| "the chosen place is not a local folder".to_string());
    }
    if error.is_null() {
        return Ok(None);
    }
    let dismissed = unsafe { (*error).domain == gtk_dialog_error_quark() && (*error).code != DIALOG_ERROR_FAILED };
    let message = take_error(error);
    if dismissed { Ok(None) } else { Err(message) }
}

unsafe extern "C" fn on_save_path_chosen(dialog: Ptr, result: Ptr, data: Ptr) {
    let reply = *unsafe { Box::from_raw(data.cast::<Reply<Option<PathBuf>>>()) };
    let chosen = chosen_save_path(dialog, result);
    closed(dialog);
    runtime::schedule(move |app| reply(app, chosen));
}

fn open_in(dialog: Ptr, folder: &Path) {
    unsafe {
        let folder = g_file_new_for_path(cstring(&folder.to_string_lossy()).as_ptr());
        gtk_file_dialog_set_initial_folder(dialog, folder);
        g_object_unref(folder);
    }
}

impl super::App {
    fn dialog_parent(&self, window: Option<WindowId>) -> Ptr {
        window.and_then(|window| self.windows.get(&window)).map_or(std::ptr::null_mut(), |parts| parts.window)
    }

    pub fn open_path(&mut self, path: &Path) -> bool {
        if windows_stay_hidden() {
            return false;
        }
        let Some(uri) = file_uri(path) else {
            return false;
        };
        let uri = cstring(&uri);
        let mut error: *mut GError = std::ptr::null_mut();
        let opened = unsafe { g_app_info_launch_default_for_uri(uri.as_ptr(), std::ptr::null_mut(), &mut error) } != FALSE;
        if !error.is_null() {
            eprintln!("orbweave-platform: {} was not opened: {}", path.display(), take_error(error));
        }
        opened
    }

    pub fn hard_reload(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id) {
            unsafe { webkit_web_view_reload_bypass_cache(view) };
        }
    }

    pub fn print(&mut self, id: WebViewId, window: Option<WindowId>, reply: Reply<()>) {
        if windows_stay_hidden() {
            dispatch::fail_later(reply, "printing needs a visible window");
            return;
        }
        let Some(view) = self.view(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let owner = Owner { page: Some(id), window: self.dialog_parent(window) };
        if let Some(dialog) = printing_in(owner.window) {
            unsafe { gtk_window_present(dialog) };
            runtime::schedule(move |app| reply(app, Ok(())));
            return;
        }
        unsafe {
            let dialog = gtk_print_unix_dialog_new(std::ptr::null(), owner.window);
            gtk_print_unix_dialog_set_manual_capabilities(dialog, WEBKIT_PRINT_CAPABILITIES);
            gtk_print_unix_dialog_set_embed_page_setup(dialog, TRUE);
            track_print_dialog(dialog, owner);
            connect(dialog, c"response", on_print_response as Ptr, g_object_ref(view));
            gtk_window_present(dialog);
        }
        runtime::schedule(move |app| reply(app, Ok(())));
    }

    pub fn start_download(&mut self, id: WebViewId, url: &str) -> bool {
        self.start_download_to(id, url, None)
    }

    pub fn start_download_to(&mut self, id: WebViewId, url: &str, decided: Option<Destination>) -> bool {
        let Some(view) = self.view(id).filter(|_| has_scheme(url)) else {
            return false;
        };
        let url = cstring(url);
        let started = unsafe { webkit_web_view_download_uri(view, url.as_ptr()) };
        if let Some(destination) = decided {
            download::decide(started, destination);
        }
        unsafe { g_object_unref(started) };
        true
    }

    pub fn choose_save_path(&mut self, window: Option<WindowId>, suggested: &Path, reply: Reply<Option<PathBuf>>) {
        if windows_stay_hidden() {
            dispatch::fail_later(reply, "choosing where to save needs a visible window");
            return;
        }
        if !has_file_dialog() {
            dispatch::fail_later(reply, "choosing where to save needs GTK 4.10 or newer");
            return;
        }
        let owner = Owner { page: None, window: self.dialog_parent(window) };
        let data = Box::into_raw(Box::new(reply)).cast();
        unsafe {
            let cancellable = g_cancellable_new();
            let dialog = gtk_file_dialog_new();
            if let Some(dir) = suggested.parent() {
                open_in(dialog, dir);
            }
            if let Some(name) = suggested.file_name() {
                gtk_file_dialog_set_initial_name(dialog, cstring(&name.to_string_lossy()).as_ptr());
            }
            gtk_file_dialog_save(dialog, owner.window, cancellable, Some(on_save_path_chosen), data);
            opened(dialog, owner, cancellable);
            g_object_unref(dialog);
        }
    }

    pub fn choose_files(&mut self, window: Option<WindowId>, multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
        let page = ui::take_asking_page();
        let refusal = if windows_stay_hidden() {
            Some("choosing files needs a visible window")
        } else if !has_file_dialog() {
            Some("choosing files needs GTK 4.10 or newer")
        } else {
            None
        };
        if let Some(refusal) = refusal {
            eprintln!("orbweave-platform: {refusal}");
            reply(Vec::new());
            return;
        }
        let owner = Owner { page, window: self.dialog_parent(window) };
        let data = Box::into_raw(Box::new(FileJob { multiple, reply })).cast();
        unsafe {
            let cancellable = g_cancellable_new();
            let dialog = gtk_file_dialog_new();
            if let Some(home) = std::env::home_dir() {
                open_in(dialog, &home);
            }
            if multiple {
                gtk_file_dialog_open_multiple(dialog, owner.window, cancellable, Some(on_files_chosen), data);
            } else {
                gtk_file_dialog_open(dialog, owner.window, cancellable, Some(on_files_chosen), data);
            }
            opened(dialog, owner, cancellable);
            g_object_unref(dialog);
        }
    }
}
