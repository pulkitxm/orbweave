use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_int};
use std::path::PathBuf;
use std::rc::Rc;

use super::address::origin_of;
use super::ffi::{
    FALSE, GType, Ptr, TRUE, borrowed, connect, cstring, g_object_ref, g_object_unref, instance_is,
    webkit_device_info_permission_request_get_type, webkit_file_chooser_request_cancel, webkit_file_chooser_request_get_select_multiple,
    webkit_file_chooser_request_select_files, webkit_geolocation_permission_request_get_type,
    webkit_media_key_system_permission_request_get_type, webkit_notification_permission_request_get_type, webkit_permission_request_allow,
    webkit_permission_request_deny, webkit_pointer_lock_permission_request_get_type, webkit_script_dialog_close,
    webkit_script_dialog_confirm_set_confirmed, webkit_script_dialog_get_dialog_type, webkit_script_dialog_get_message,
    webkit_script_dialog_prompt_get_default_text, webkit_script_dialog_prompt_set_text, webkit_script_dialog_ref,
    webkit_script_dialog_unref, webkit_user_media_permission_is_for_audio_device, webkit_user_media_permission_is_for_display_device,
    webkit_user_media_permission_is_for_video_device, webkit_user_media_permission_request_get_type,
    webkit_website_data_access_permission_request_get_type,
};
use super::navigation::current_url;
use super::registry::id_from;
use super::settle::Settle;
use super::{browse, dispatch, runtime};
use crate::types::{DialogKind, Event, WebViewId};

type TypeGetter = unsafe fn() -> GType;

const ALERT: c_int = 0;
const CONFIRM: c_int = 1;
const PROMPT: c_int = 2;
const LOAD_COMMITTED: c_int = 2;

thread_local! {
    static ASKING: RefCell<Vec<WebViewId>> = const { RefCell::new(Vec::new()) };
    static IN_PAGE: Cell<Option<WebViewId>> = const { Cell::new(None) };
}

pub(crate) fn take_asking_page() -> Option<WebViewId> {
    ASKING.with_borrow_mut(|asking| if asking.is_empty() { None } else { Some(asking.remove(0)) })
}

fn stop_asking(page: WebViewId) {
    ASKING.with_borrow_mut(|asking| {
        if let Some(position) = asking.iter().position(|asked| *asked == page) {
            asking.remove(position);
        }
    });
}

impl super::App {
    pub fn show_dialog_in_page(&mut self, page: WebViewId) -> bool {
        IN_PAGE.set(Some(page));
        true
    }
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"script-dialog", on_script_dialog as Ptr, data);
    connect(view, c"permission-request", on_permission_request as Ptr, data);
    connect(view, c"run-file-chooser", on_file_chooser as Ptr, data);
    connect(view, c"load-changed", on_load_changed as Ptr, data);
    browse::connect_view(view, data);
}

unsafe extern "C" fn on_load_changed(_view: Ptr, event: c_int, data: Ptr) {
    if event == LOAD_COMMITTED {
        browse::dismiss_page(id_from(data));
    }
}

pub(crate) fn dialog_kind(kind: c_int) -> DialogKind {
    match kind {
        ALERT => DialogKind::Alert,
        CONFIRM => DialogKind::Confirm,
        PROMPT => DialogKind::Prompt,
        _ => DialogKind::BeforeUnload,
    }
}

fn answer_dialog(dialog: Ptr, kind: DialogKind, answer: Option<String>) {
    unsafe {
        match kind {
            DialogKind::Alert => {}
            DialogKind::Confirm | DialogKind::BeforeUnload => {
                webkit_script_dialog_confirm_set_confirmed(dialog, i32::from(answer.is_some()))
            }
            DialogKind::Prompt => match answer {
                Some(text) => {
                    let text = cstring(&text);
                    webkit_script_dialog_prompt_set_text(dialog, text.as_ptr());
                }
                None => webkit_script_dialog_prompt_set_text(dialog, std::ptr::null()),
            },
        }
        webkit_script_dialog_close(dialog);
        webkit_script_dialog_unref(dialog);
    }
}

unsafe extern "C" fn on_script_dialog(_view: Ptr, dialog: Ptr, data: Ptr) -> c_int {
    let kind = dialog_kind(unsafe { webkit_script_dialog_get_dialog_type(dialog) });
    let message = borrowed(unsafe { webkit_script_dialog_get_message(dialog) });
    let default = (kind == DialogKind::Prompt).then(|| borrowed(unsafe { webkit_script_dialog_prompt_get_default_text(dialog) }));
    let held = unsafe { webkit_script_dialog_ref(dialog) } as usize;
    let fallback = (kind == DialogKind::BeforeUnload).then(String::new);
    let in_page = Rc::new(Cell::new(false));
    let shown = Rc::clone(&in_page);
    let complete = move |answer: Option<String>| {
        dispatch::idle(move || {
            if shown.get() {
                unsafe { webkit_script_dialog_unref(held as Ptr) };
            } else {
                answer_dialog(held as Ptr, kind, answer);
            }
        });
    };
    let settle = Settle::new(complete, fallback);
    let webview = id_from(data);
    runtime::emit(Event::Dialog { webview, kind, message, default, reply: Box::new(move |answer| settle.finish(answer)) });
    in_page.set(IN_PAGE.take() == Some(webview));
    c_int::from(!in_page.get())
}

fn media_kind(request: Ptr) -> &'static str {
    let (audio, video, display) = unsafe {
        (
            webkit_user_media_permission_is_for_audio_device(request) != FALSE,
            webkit_user_media_permission_is_for_video_device(request) != FALSE,
            webkit_user_media_permission_is_for_display_device(request) != FALSE,
        )
    };
    capture_kind(audio, video, display)
}

pub(crate) fn capture_kind(audio: bool, video: bool, display: bool) -> &'static str {
    match (audio, video, display) {
        (_, _, true) => "screen",
        (true, true, false) => "camera_and_microphone",
        (true, false, false) => "microphone",
        _ => "camera",
    }
}

fn permission_kind(request: Ptr) -> &'static str {
    let simple: [(TypeGetter, &'static str); 6] = [
        (webkit_geolocation_permission_request_get_type, "geolocation"),
        (webkit_notification_permission_request_get_type, "notifications"),
        (webkit_pointer_lock_permission_request_get_type, "pointer_lock"),
        (webkit_device_info_permission_request_get_type, "device_info"),
        (webkit_media_key_system_permission_request_get_type, "media_key_system"),
        (webkit_website_data_access_permission_request_get_type, "storage_access"),
    ];
    if instance_is(request, unsafe { webkit_user_media_permission_request_get_type() }) {
        return media_kind(request);
    }
    simple.iter().find(|(kind, _)| instance_is(request, unsafe { kind() })).map_or("other", |(_, name)| name)
}

unsafe extern "C" fn on_permission_request(view: Ptr, request: Ptr, data: Ptr) -> c_int {
    let kind = permission_kind(request).to_string();
    let origin = origin_of(&current_url(view));
    let held = unsafe { g_object_ref(request) } as usize;
    let settle = Settle::new(
        move |granted: bool| unsafe {
            let request = held as Ptr;
            if granted {
                webkit_permission_request_allow(request);
            } else {
                webkit_permission_request_deny(request);
            }
            g_object_unref(request);
        },
        false,
    );
    runtime::emit(Event::PermissionRequested {
        webview: id_from(data),
        origin,
        kind,
        reply: Box::new(move |granted| settle.finish(granted)),
    });
    TRUE
}

fn finish_file_chooser(request: Ptr, paths: Vec<PathBuf>) {
    unsafe {
        if paths.is_empty() {
            webkit_file_chooser_request_cancel(request);
        } else {
            let owned: Vec<CString> = paths.iter().map(|path| cstring(&path.to_string_lossy())).collect();
            let mut pointers: Vec<*const c_char> = owned.iter().map(|path| path.as_ptr()).collect();
            pointers.push(std::ptr::null());
            webkit_file_chooser_request_select_files(request, pointers.as_ptr());
        }
        g_object_unref(request);
    }
}

unsafe extern "C" fn on_file_chooser(_view: Ptr, request: Ptr, data: Ptr) -> c_int {
    let multiple = unsafe { webkit_file_chooser_request_get_select_multiple(request) } != FALSE;
    let held = unsafe { g_object_ref(request) } as usize;
    let settle = Settle::new(move |paths: Vec<PathBuf>| finish_file_chooser(held as Ptr, paths), Vec::new());
    let webview = id_from(data);
    browse::dismiss_page(webview);
    ASKING.with_borrow_mut(|asking| asking.push(webview));
    let reply = Box::new(move |paths| settle.finish(paths));
    runtime::emit(Event::FileChooser { webview, multiple, reply });
    dispatch::idle(move || stop_asking(webview));
    TRUE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_types_map_to_kinds() {
        assert_eq!(dialog_kind(0), DialogKind::Alert);
        assert_eq!(dialog_kind(1), DialogKind::Confirm);
        assert_eq!(dialog_kind(2), DialogKind::Prompt);
        assert_eq!(dialog_kind(3), DialogKind::BeforeUnload);
    }

    #[test]
    fn capture_kinds_follow_the_devices() {
        assert_eq!(capture_kind(true, false, false), "microphone");
        assert_eq!(capture_kind(false, true, false), "camera");
        assert_eq!(capture_kind(true, true, false), "camera_and_microphone");
        assert_eq!(capture_kind(false, false, true), "screen");
    }
}
