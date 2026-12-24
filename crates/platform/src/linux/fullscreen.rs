use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_int;

use super::ffi::{
    FALSE, Ptr, TRUE, connect, gtk_widget_get_first_child, gtk_widget_get_next_sibling, gtk_widget_get_parent, gtk_widget_insert_before,
    gtk_widget_queue_allocate,
};
use super::layout;
use super::registry::{self, id_from};

thread_local! {
    static RESTORE: RefCell<HashMap<usize, (usize, usize)>> = RefCell::new(HashMap::new());
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"enter-fullscreen", on_enter as Ptr, data);
    connect(view, c"leave-fullscreen", on_leave as Ptr, data);
}

fn has_child(parent: Ptr, wanted: Ptr) -> bool {
    let mut child = unsafe { gtk_widget_get_first_child(parent) };
    while !child.is_null() {
        if child == wanted {
            return true;
        }
        child = unsafe { gtk_widget_get_next_sibling(child) };
    }
    false
}

unsafe extern "C" fn on_enter(view: Ptr, data: Ptr) -> c_int {
    let parent = unsafe { gtk_widget_get_parent(view) };
    if parent.is_null() || registry::is_hosted(id_from(data)) {
        return TRUE;
    }
    let next = unsafe { gtk_widget_get_next_sibling(view) };
    RESTORE.with_borrow_mut(|restore| restore.insert(view as usize, (parent as usize, next as usize)));
    layout::set_filled(view, true);
    unsafe {
        gtk_widget_insert_before(view, parent, std::ptr::null_mut());
        gtk_widget_queue_allocate(parent);
    }
    FALSE
}

unsafe extern "C" fn on_leave(view: Ptr, _data: Ptr) -> c_int {
    restore(view);
    FALSE
}

pub(crate) fn restore(view: Ptr) {
    let Some((parent, next)) = RESTORE.with_borrow_mut(|restore| restore.remove(&(view as usize))) else {
        return;
    };
    layout::set_filled(view, false);
    let (parent, next) = (parent as Ptr, next as Ptr);
    let current = unsafe { gtk_widget_get_parent(view) };
    if current.is_null() {
        return;
    }
    if current == parent && !next.is_null() && next != view && has_child(parent, next) {
        unsafe { gtk_widget_insert_before(view, parent, next) };
    }
    unsafe { gtk_widget_queue_allocate(current) };
}
