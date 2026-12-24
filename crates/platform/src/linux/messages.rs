use std::ffi::c_int;

use super::ffi::{
    FALSE, Ptr, TRUE, connect, g_object_unref, jsc_value_get_context, jsc_value_is_string, jsc_value_new_null, jsc_value_to_json,
    jsc_value_to_string, owned, webkit_script_message_reply_return_value,
};
use super::registry::id_from;
use super::runtime;
use crate::types::Event;

pub(crate) fn value_json(value: Ptr) -> String {
    if value.is_null() {
        return "null".to_string();
    }
    if unsafe { jsc_value_is_string(value) } != FALSE {
        return owned(unsafe { jsc_value_to_string(value) }).unwrap_or_default();
    }
    owned(unsafe { jsc_value_to_json(value, 0) }).unwrap_or_else(|| "null".to_string())
}

unsafe extern "C" fn on_chrome_message(_manager: Ptr, value: Ptr, data: Ptr) {
    runtime::emit(Event::ChromeMessage { webview: id_from(data), json: value_json(value) });
}

unsafe extern "C" fn on_agent_message(_manager: Ptr, value: Ptr, reply: Ptr, data: Ptr) -> c_int {
    let json = value_json(value);
    if !value.is_null() {
        let null = unsafe { jsc_value_new_null(jsc_value_get_context(value)) };
        unsafe { webkit_script_message_reply_return_value(reply, null) };
        if !null.is_null() {
            unsafe { g_object_unref(null) };
        }
    }
    runtime::emit(Event::AgentMessage { webview: id_from(data), json });
    TRUE
}

pub(crate) fn connect_chrome(manager: Ptr, data: Ptr) {
    connect(manager, c"script-message-received::chrome", on_chrome_message as Ptr, data);
}

pub(crate) fn connect_agent(manager: Ptr, data: Ptr) {
    connect(manager, c"script-message-with-reply-received::agent", on_agent_message as Ptr, data);
}
