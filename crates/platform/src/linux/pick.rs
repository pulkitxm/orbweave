use std::cell::RefCell;
use std::ffi::{CStr, c_int};
use std::path::PathBuf;
use std::time::Duration;

use super::browse::{Owner, children, descendant, toplevels, windows_stay_hidden};
use super::ffi::{GError, Ptr, cstring, g_file_new_for_path, g_object_ref, g_object_unref, owned, take_error};
use super::ffi_page::{
    g_cancellable_cancel, g_cancellable_new, g_file_get_path, g_list_model_get_item, g_list_model_get_n_items, g_list_store_append,
    g_list_store_new, gtk_dialog_error_quark, gtk_file_dialog_new, gtk_file_dialog_open, gtk_file_dialog_open_finish,
    gtk_file_dialog_open_multiple, gtk_file_dialog_open_multiple_finish, gtk_file_dialog_save, gtk_file_dialog_save_finish,
    gtk_file_dialog_select_folder, gtk_file_dialog_select_folder_finish, gtk_file_dialog_set_filters, gtk_file_dialog_set_initial_folder,
    gtk_file_dialog_set_initial_name, gtk_file_filter_add_suffix, gtk_file_filter_get_type, gtk_file_filter_new, gtk_file_filter_set_name,
    has_file_dialog,
};
use super::{dispatch, runtime, ui};
use crate::pick::{FileType, Pick};
use crate::types::{Reply, WindowId};

const DIALOG_ERROR_FAILED: c_int = 0;
const PATH_BAR: &CStr = c"GtkPathBar";
const PATH_BAR_BUTTONS: &CStr = c"GtkBox";
const PATH_BAR_LOOKUPS: Duration = Duration::from_secs(2);

struct OpenDialog {
    dialog: Ptr,
    owner: Owner,
    cancellable: Ptr,
    path_bars: Vec<Ptr>,
}

struct Job {
    pick: Pick,
    reply: Reply<Vec<PathBuf>>,
}

thread_local! {
    static OPEN: RefCell<Vec<OpenDialog>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn dismiss(owned_by: impl Fn(&Owner) -> bool) {
    let open =
        OPEN.with_borrow(|open| open.iter().filter(|entry| owned_by(&entry.owner)).map(|entry| entry.cancellable).collect::<Vec<_>>());
    for cancellable in open {
        unsafe { g_cancellable_cancel(cancellable) };
    }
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

fn take_path(file: Ptr) -> Option<PathBuf> {
    let path = owned(unsafe { g_file_get_path(file) });
    unsafe { g_object_unref(file) };
    path.map(PathBuf::from)
}

fn take_paths(chosen: Ptr, several: bool) -> Vec<Option<PathBuf>> {
    if !several {
        return vec![take_path(chosen)];
    }
    let count = unsafe { g_list_model_get_n_items(chosen) };
    let paths = (0..count).map(|index| take_path(unsafe { g_list_model_get_item(chosen, index) })).collect();
    unsafe { g_object_unref(chosen) };
    paths
}

fn picked(dialog: Ptr, result: Ptr, pick: &Pick) -> Result<Vec<PathBuf>, String> {
    let mut error: *mut GError = std::ptr::null_mut();
    let chosen = unsafe {
        match pick {
            Pick::Folder { .. } => gtk_file_dialog_select_folder_finish(dialog, result, &mut error),
            Pick::Files { multiple: true, .. } => gtk_file_dialog_open_multiple_finish(dialog, result, &mut error),
            Pick::Files { multiple: false, .. } => gtk_file_dialog_open_finish(dialog, result, &mut error),
            Pick::Save { .. } => gtk_file_dialog_save_finish(dialog, result, &mut error),
        }
    };
    if !chosen.is_null() {
        let several = matches!(pick, Pick::Files { multiple: true, .. });
        let paths: Option<Vec<PathBuf>> = take_paths(chosen, several).into_iter().collect();
        return paths.ok_or_else(|| "the chosen place is not on this computer".to_string());
    }
    if error.is_null() {
        return Ok(Vec::new());
    }
    let dismissed = unsafe { (*error).domain == gtk_dialog_error_quark() && (*error).code != DIALOG_ERROR_FAILED };
    let message = take_error(error);
    if dismissed { Ok(Vec::new()) } else { Err(message) }
}

unsafe extern "C" fn on_picked(dialog: Ptr, result: Ptr, data: Ptr) {
    let Job { pick, reply } = *unsafe { Box::from_raw(data.cast::<Job>()) };
    let paths = picked(dialog, result, &pick);
    closed(dialog);
    runtime::schedule(move |app| reply(app, paths));
}

fn offer_types(dialog: Ptr, types: &[FileType]) {
    if types.is_empty() {
        return;
    }
    unsafe {
        let filters = g_list_store_new(gtk_file_filter_get_type());
        for kind in types {
            let filter = gtk_file_filter_new();
            gtk_file_filter_set_name(filter, cstring(&kind.name).as_ptr());
            for extension in &kind.extensions {
                gtk_file_filter_add_suffix(filter, cstring(extension).as_ptr());
            }
            g_list_store_append(filters, filter);
            g_object_unref(filter);
        }
        gtk_file_dialog_set_filters(dialog, filters);
        g_object_unref(filters);
    }
}

impl super::App {
    pub fn pick(&mut self, window: Option<WindowId>, pick: Pick, reply: Reply<Vec<PathBuf>>) {
        let page = if matches!(pick, Pick::Files { .. }) { ui::take_asking_page() } else { None };
        if windows_stay_hidden() {
            return dispatch::fail_later(reply, pick.needs("a visible window"));
        }
        if !has_file_dialog() {
            return dispatch::fail_later(reply, pick.needs("GTK 4.10 or newer"));
        }
        let owner = Owner { page, window: self.dialog_parent(window) };
        unsafe {
            let cancellable = g_cancellable_new();
            let dialog = gtk_file_dialog_new();
            if let Some(folder) = pick.start().map(PathBuf::from).or_else(std::env::home_dir) {
                let folder = g_file_new_for_path(cstring(&folder.to_string_lossy()).as_ptr());
                gtk_file_dialog_set_initial_folder(dialog, folder);
                g_object_unref(folder);
            }
            if let Some(name) = pick.name() {
                gtk_file_dialog_set_initial_name(dialog, cstring(&name).as_ptr());
            }
            offer_types(dialog, pick.types());
            let show = match &pick {
                Pick::Folder { .. } => gtk_file_dialog_select_folder,
                Pick::Files { multiple: true, .. } => gtk_file_dialog_open_multiple,
                Pick::Files { multiple: false, .. } => gtk_file_dialog_open,
                Pick::Save { .. } => gtk_file_dialog_save,
            };
            let data = Box::into_raw(Box::new(Job { pick, reply })).cast();
            show(dialog, owner.window, cancellable, Some(on_picked), data);
            opened(dialog, owner, cancellable);
            g_object_unref(dialog);
        }
    }
}
