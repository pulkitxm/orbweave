use std::ffi::{CStr, c_char, c_int, c_uint};
use std::sync::OnceLock;

use super::ffi::{AsyncReady, GError, Ptr};

const RTLD_NOW: c_int = 2;
const LIBRARIES: [&CStr; 2] = [c"libwebkitgtk-6.0.so.4", c"libwebkitgtk-6.0.so"];

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
}

fn symbol(name: &'static str) -> Ptr {
    let library = LIBRARIES.iter().map(|library| unsafe { dlopen(library.as_ptr(), RTLD_NOW) }).find(|handle| !handle.is_null());
    let pointer = library.map_or(std::ptr::null_mut(), |handle| unsafe { dlsym(handle, name.as_ptr().cast()) });
    if pointer.is_null() {
        eprintln!("orbweave-platform: the installed WebKitGTK has no symbol {}", name.trim_end_matches('\0'));
        std::process::abort()
    }
    pointer
}

macro_rules! api {
    ($(fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $(-> $ret:ty)?;)*) => {
        $(
            pub(crate) unsafe fn $name($($arg: $kind),*) $(-> $ret)? {
                type Function = unsafe extern "C" fn($($kind),*) $(-> $ret)?;
                static FUNCTION: OnceLock<Function> = OnceLock::new();
                let function = FUNCTION
                    .get_or_init(|| unsafe { std::mem::transmute::<Ptr, Function>(symbol(concat!(stringify!($name), "\0"))) });
                unsafe { function($($arg),*) }
            }
        )*
    };
}

api! {
    fn g_strfreev(strings: *mut *mut c_char);
    fn webkit_user_content_filter_store_new(path: *const c_char) -> Ptr;
    fn webkit_user_content_filter_store_load(
        store: Ptr,
        id: *const c_char,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_user_content_filter_store_load_finish(store: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn webkit_user_content_filter_store_save(
        store: Ptr,
        id: *const c_char,
        source: Ptr,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_user_content_filter_store_save_finish(store: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn webkit_user_content_filter_store_remove(
        store: Ptr,
        id: *const c_char,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_user_content_filter_store_fetch_identifiers(store: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_user_content_filter_store_fetch_identifiers_finish(store: Ptr, result: Ptr) -> *mut *mut c_char;
    fn webkit_user_content_filter_unref(filter: Ptr);
    fn webkit_user_content_manager_add_filter(manager: Ptr, filter: Ptr);
    fn webkit_user_content_manager_remove_filter_by_id(manager: Ptr, id: *const c_char);
    fn webkit_user_content_manager_remove_all_filters(manager: Ptr);
    fn webkit_user_content_manager_remove_script(manager: Ptr, script: Ptr);
    fn webkit_response_policy_decision_is_main_frame_main_resource(decision: Ptr) -> c_int;
    fn webkit_navigation_action_is_redirect(action: Ptr) -> c_int;
    fn webkit_uri_response_get_status_code(response: Ptr) -> c_uint;
    fn webkit_uri_request_get_http_method(request: Ptr) -> *const c_char;
    fn webkit_web_view_is_loading(view: Ptr) -> c_int;
    fn webkit_web_view_evaluate_javascript_finish(view: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn webkit_network_proxy_settings_new(proxy: *const c_char, direct: *const *const c_char) -> Ptr;
    fn webkit_network_proxy_settings_free(settings: Ptr);
    fn webkit_network_session_set_proxy_settings(session: Ptr, mode: c_int, settings: Ptr);
    fn webkit_network_session_allow_tls_certificate_for_host(session: Ptr, certificate: Ptr, host: *const c_char);
    fn g_tls_certificate_new_from_file(path: *const c_char, error: *mut *mut GError) -> Ptr;
    fn webkit_autoplay_policy_get_type() -> usize;
    fn webkit_website_policies_get_type() -> usize;
    fn webkit_policy_decision_use_with_policies(decision: Ptr, policies: Ptr);
    fn webkit_network_session_set_itp_enabled(session: Ptr, enabled: c_int);
    fn webkit_cookie_manager_set_accept_policy(manager: Ptr, policy: c_int);
    fn webkit_web_context_set_spell_checking_enabled(context: Ptr, enabled: c_int);
    fn webkit_web_context_set_spell_checking_languages(context: Ptr, languages: *const *const c_char);
    fn webkit_settings_get_all_features() -> Ptr;
    fn webkit_settings_set_feature_enabled(settings: Ptr, feature: Ptr, enabled: c_int);
    fn webkit_feature_list_get(list: Ptr, index: usize) -> Ptr;
    fn webkit_feature_list_get_length(list: Ptr) -> usize;
    fn webkit_feature_get_identifier(feature: Ptr) -> *const c_char;
    fn g_get_language_names() -> *const *const c_char;
}
