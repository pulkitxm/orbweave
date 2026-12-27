use std::ffi::{CStr, c_int};

use super::dispatch;
use super::ffi::{
    FALSE, GValue, Ptr, TRUE, connect, cstring, g_object_get_property, g_object_ref, g_object_set_property, g_object_unref,
    g_value_get_string, g_value_init, g_value_set_boolean, g_value_set_enum, g_value_set_string, g_value_unset,
    gtk_accessible_reset_relation, gtk_accessible_role_get_type, gtk_accessible_update_property_value, gtk_accessible_update_state_value,
    gtk_widget_action_set_enabled, gtk_widget_get_first_child, gtk_widget_get_next_sibling, gtk_widget_set_can_focus,
    gtk_widget_set_focusable,
};
use super::ffi_page::g_type_name_from_instance;

const TYPE_BOOLEAN: usize = 5 << 2;
const TYPE_STRING: usize = 16 << 2;
const PROPERTY_LABEL: c_int = 4;
const RELATION_LABELLED_BY: c_int = 10;
const ROLE_GROUP: c_int = 18;
const STATE_HIDDEN: c_int = 4;

fn hide_now(widget: Ptr) {
    let mut hidden = GValue::zeroed();
    unsafe {
        g_value_init(&mut hidden, TYPE_BOOLEAN);
        g_value_set_boolean(&mut hidden, TRUE);
        gtk_accessible_update_state_value(widget, 1, &STATE_HIDDEN, &hidden);
        g_value_unset(&mut hidden);
    }
}

unsafe extern "C" fn on_map(widget: Ptr, _data: Ptr) {
    let held = unsafe { g_object_ref(widget) } as usize;
    dispatch::idle(move || {
        hide_now(held as Ptr);
        unsafe { g_object_unref(held as Ptr) };
    });
}

pub(crate) fn name(widget: Ptr, name: &CStr) {
    let mut role = GValue::zeroed();
    unsafe {
        g_value_init(&mut role, gtk_accessible_role_get_type());
        g_value_set_enum(&mut role, ROLE_GROUP);
        g_object_set_property(widget, c"accessible-role".as_ptr(), &role);
        g_value_unset(&mut role);
    }
    label(widget, name);
}

pub(crate) fn name_menu_items(widget: Ptr) {
    if unsafe { CStr::from_ptr(g_type_name_from_instance(widget)) } == c"GtkModelButton" {
        let mut text = GValue::zeroed();
        unsafe {
            g_value_init(&mut text, TYPE_STRING);
            g_object_get_property(widget, c"text".as_ptr(), &mut text);
            let shown = g_value_get_string(&text);
            if !shown.is_null() {
                gtk_accessible_reset_relation(widget, RELATION_LABELLED_BY);
                label(widget, &cstring(&CStr::from_ptr(shown).to_string_lossy().replace("__", "_")));
            }
            g_value_unset(&mut text);
        }
    }
    let mut child = unsafe { gtk_widget_get_first_child(widget) };
    while !child.is_null() {
        name_menu_items(child);
        child = unsafe { gtk_widget_get_next_sibling(child) };
    }
}

fn label(widget: Ptr, name: &CStr) {
    let mut label = GValue::zeroed();
    unsafe {
        g_value_init(&mut label, TYPE_STRING);
        g_value_set_string(&mut label, name.as_ptr());
        gtk_accessible_update_property_value(widget, 1, &PROPERTY_LABEL, &label);
        g_value_unset(&mut label);
    }
}

pub(crate) fn hide(widget: Ptr) {
    hide_now(widget);
    connect(widget, c"map", on_map as Ptr, std::ptr::null_mut());
}

pub(crate) fn hide_key_translator(view: Ptr) {
    let translator = unsafe { gtk_widget_get_first_child(view) };
    if !translator.is_null() {
        hide(translator);
        unsafe {
            gtk_widget_set_can_focus(translator, FALSE);
            gtk_widget_action_set_enabled(translator, c"menu.popup".as_ptr(), FALSE);
        }
    }
}

pub(crate) fn publish(view: Ptr) {
    unsafe {
        gtk_widget_set_focusable(view, FALSE);
        gtk_widget_set_focusable(view, TRUE);
    }
}
