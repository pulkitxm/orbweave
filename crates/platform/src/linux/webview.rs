use std::ffi::{CStr, CString, c_char, c_int};
use std::sync::Once;

use super::accessible;
use super::capture;
use super::env;
use super::ffi::{
    FALSE, GValue, GdkRgba, Ptr, borrowed, cstring, disconnect_data, g_object_new_with_properties, g_object_ref, g_object_ref_sink,
    g_object_unref, g_value_init, g_value_set_object, g_value_unset, gbool, gtk_widget_set_parent, gtk_widget_unparent,
    webkit_network_session_get_cookie_manager, webkit_network_session_get_type, webkit_settings_get_type, webkit_settings_new,
    webkit_settings_set_enable_back_forward_navigation_gestures, webkit_settings_set_enable_developer_extras,
    webkit_settings_set_hardware_acceleration_policy, webkit_settings_set_user_agent, webkit_user_content_manager_add_script,
    webkit_user_content_manager_get_type, webkit_user_content_manager_new, webkit_user_content_manager_register_script_message_handler,
    webkit_user_content_manager_register_script_message_handler_with_reply, webkit_user_content_manager_remove_all_scripts,
    webkit_user_content_manager_unregister_script_message_handler, webkit_user_script_new, webkit_user_script_new_for_world,
    webkit_user_script_unref, webkit_web_context_get_default, webkit_web_view_get_find_controller, webkit_web_view_get_type,
    webkit_web_view_set_background_color, webkit_web_view_stop_loading,
};
use super::ffi_filters::{
    g_get_language_names, webkit_cookie_manager_set_accept_policy, webkit_feature_get_identifier, webkit_feature_list_get,
    webkit_feature_list_get_length, webkit_network_session_set_itp_enabled, webkit_settings_get_all_features,
    webkit_settings_set_feature_enabled, webkit_web_context_set_spell_checking_enabled, webkit_web_context_set_spell_checking_languages,
};
use super::filters;
use super::fullscreen;
use super::layout;
use super::messages;
use super::navigation;
use super::page;
use super::page_process;
use super::registry;
use super::runtime;
use super::theme;
use super::ui;
use super::upgrade;
use crate::chrome_url::chrome_url;
use crate::dangerous_sites;
use crate::launch::has_scheme;
use crate::script::{AGENT_HANDLER, AGENT_WORLD, CHROME_HANDLER};
use crate::types::{Content, Event, Parent, UserScript, WebViewId, WebViewOptions, World};

const INJECT_ALL_FRAMES: c_int = 0;
const INJECT_TOP_FRAME: c_int = 1;
const AT_DOCUMENT_START: c_int = 0;
const ACCEPT_ALWAYS: c_int = 0;
const ACCEPT_NO_THIRD_PARTY: c_int = 2;
const AD_CLICK_REPORTS: &CStr = c"PrivateClickMeasurement";
const FALLBACK_LANGUAGE: &str = "en_US";

pub(crate) struct WebViewEntry {
    pub view: Ptr,
    pub manager: Ptr,
    pub find: Ptr,
    pub parent: Parent,
    pub chrome: bool,
}

pub(crate) fn world_name(world: World) -> Option<CString> {
    match world {
        World::Page => None,
        World::Agent => Some(cstring(AGENT_WORLD)),
    }
}

pub(crate) fn world_ptr(name: &Option<CString>) -> *const c_char {
    name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr())
}

pub(crate) fn add_user_script(manager: Ptr, script: &UserScript) -> Ptr {
    let source = cstring(&script.source);
    let frames = if script.all_frames { INJECT_ALL_FRAMES } else { INJECT_TOP_FRAME };
    let null = std::ptr::null_mut();
    let native = match world_name(script.world) {
        Some(world) => unsafe { webkit_user_script_new_for_world(source.as_ptr(), frames, AT_DOCUMENT_START, world.as_ptr(), null, null) },
        None => unsafe { webkit_user_script_new(source.as_ptr(), frames, AT_DOCUMENT_START, null, null) },
    };
    unsafe { webkit_user_content_manager_add_script(manager, native) };
    native
}

pub(crate) fn add_user_scripts(manager: Ptr, scripts: &[UserScript]) {
    for script in scripts {
        let native = add_user_script(manager, script);
        unsafe { webkit_user_script_unref(native) };
    }
}

pub(crate) fn replace_scripts(manager: Ptr, scripts: &[UserScript]) {
    unsafe { webkit_user_content_manager_remove_all_scripts(manager) };
    add_user_scripts(manager, &[upgrade::script()]);
    add_user_scripts(manager, scripts);
}

fn spelling_language(names: impl IntoIterator<Item = String>) -> String {
    let mut names = names.into_iter().filter(|name| name != "C" && name != "POSIX");
    let plain = |name: &String| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphabetic() || byte == b'_');
    names.find(plain).unwrap_or_else(|| FALLBACK_LANGUAGE.to_owned())
}

fn locale_names() -> Vec<String> {
    let names = unsafe { g_get_language_names() };
    (0..).map(|index| unsafe { *names.add(index) }).take_while(|name| !name.is_null()).map(borrowed).collect()
}

fn choose_spelling_language(context: Ptr) {
    let language = cstring(&spelling_language(locale_names()));
    let languages = [language.as_ptr(), std::ptr::null()];
    unsafe { webkit_web_context_set_spell_checking_languages(context, languages.as_ptr()) };
}

fn check_spelling(enabled: bool) {
    static CHOSEN: Once = Once::new();
    let context = unsafe { webkit_web_context_get_default() };
    CHOSEN.call_once(|| choose_spelling_language(context));
    unsafe { webkit_web_context_set_spell_checking_enabled(context, gbool(enabled)) };
}

pub(crate) fn protect(session: Ptr) {
    let protections = crate::protections();
    let block = protections.block_third_party_cookies;
    unsafe {
        webkit_network_session_set_itp_enabled(session, gbool(block));
        let cookies = webkit_network_session_get_cookie_manager(session);
        webkit_cookie_manager_set_accept_policy(cookies, if block { ACCEPT_NO_THIRD_PARTY } else { ACCEPT_ALWAYS });
    }
    check_spelling(protections.spell_check);
    page_process::protect_requests();
}

pub(crate) fn trim_document_referrer(webview: WebViewId, policy: &str) {
    if !crate::protections().trim_referrer || !crate::protections::lax_referrer_policy(policy) {
        filters::set_referrer_script(webview, None);
        return;
    }
    let source = format!(
        "(() => {{ const meta = document.createElement(\"meta\"); meta.name = \"referrer\"; meta.content = \"{}\"; document.documentElement?.append(meta); meta.remove(); }})();",
        crate::TRIMMED_POLICY
    );
    filters::set_referrer_script(webview, Some(&UserScript { source, world: World::Agent, all_frames: false }));
}

fn register_handlers(manager: Ptr, chrome: bool, data: Ptr) {
    if chrome {
        let name = cstring(CHROME_HANDLER);
        unsafe { webkit_user_content_manager_register_script_message_handler(manager, name.as_ptr(), std::ptr::null()) };
        messages::connect_chrome(manager, data);
    } else {
        let (name, world) = (cstring(AGENT_HANDLER), cstring(AGENT_WORLD));
        unsafe { webkit_user_content_manager_register_script_message_handler_with_reply(manager, name.as_ptr(), world.as_ptr()) };
        messages::connect_agent(manager, data);
    }
}

const HARDWARE_ACCELERATION_NEVER: c_int = 1;

fn stop_ad_click_reports(settings: Ptr) {
    thread_local! {
        static REPORTS: Option<Ptr> = unsafe {
            let features = webkit_settings_get_all_features();
            (0..webkit_feature_list_get_length(features))
                .map(|index| webkit_feature_list_get(features, index))
                .find(|feature| CStr::from_ptr(webkit_feature_get_identifier(*feature)) == AD_CLICK_REPORTS)
        };
    }
    if let Some(reports) = REPORTS.with(|reports| *reports) {
        unsafe { webkit_settings_set_feature_enabled(settings, reports, FALSE) };
    }
}

fn settings(options: &WebViewOptions, chrome: bool) -> Ptr {
    let settings = unsafe { webkit_settings_new() };
    unsafe {
        if options.transparent {
            webkit_settings_set_hardware_acceleration_policy(settings, HARDWARE_ACCELERATION_NEVER);
        }
        webkit_settings_set_enable_developer_extras(settings, gbool(cfg!(debug_assertions)));
        webkit_settings_set_enable_back_forward_navigation_gestures(settings, gbool(!chrome));
        if let Some(agent) = &options.user_agent {
            let agent = cstring(agent);
            webkit_settings_set_user_agent(settings, agent.as_ptr());
        }
    }
    stop_ad_click_reports(settings);
    settings
}

fn new_view(session: Ptr, manager: Ptr, settings: Ptr) -> Ptr {
    let names = [c"network-session".as_ptr(), c"user-content-manager".as_ptr(), c"settings".as_ptr()];
    let objects = [
        (unsafe { webkit_network_session_get_type() }, session),
        (unsafe { webkit_user_content_manager_get_type() }, manager),
        (unsafe { webkit_settings_get_type() }, settings),
    ];
    let mut values = [GValue::zeroed(), GValue::zeroed(), GValue::zeroed()];
    for (value, (kind, object)) in values.iter_mut().zip(objects) {
        unsafe {
            g_value_init(value, kind);
            g_value_set_object(value, object);
        }
    }
    let view = unsafe { g_object_new_with_properties(webkit_web_view_get_type(), 3, names.as_ptr(), values.as_ptr()) };
    for value in &mut values {
        unsafe { g_value_unset(value) };
    }
    unsafe { g_object_ref_sink(view) }
}

pub(crate) struct Build<'a> {
    pub id: WebViewId,
    pub options: &'a WebViewOptions,
    pub session: Ptr,
    pub container: Ptr,
}

pub(crate) fn build(build: Build<'_>) -> (WebViewEntry, bool) {
    let options = build.options;
    let chrome = matches!(options.content, Content::Chrome { .. });
    let data = registry::data(build.id);
    let manager = unsafe { webkit_user_content_manager_new() };
    if !chrome {
        add_user_scripts(manager, &[upgrade::script()]);
    }
    add_user_scripts(manager, &options.user_scripts);
    register_handlers(manager, chrome, data);
    filters::attach(build.id, manager, build.session);
    protect(build.session);
    let settings = settings(options, chrome);
    let view = new_view(build.session, manager, settings);
    unsafe { g_object_unref(settings) };
    if options.transparent {
        let clear = GdkRgba { red: 0.0, green: 0.0, blue: 0.0, alpha: 0.0 };
        unsafe { webkit_web_view_set_background_color(view, &clear) };
    }
    let interface = options.content.is_interface();
    accessible::name(view, if interface { c"orbweave" } else { c"Page" });
    let hosted = matches!(options.parent, Parent::Host(_));
    if !options.transparent && !hosted {
        theme::color_new(view);
    }
    registry::register(view, build.id, chrome, interface, hosted);
    dangerous_sites::opened(build.id, options.store);
    env::connect_view(view, data);
    navigation::connect_view(view, data);
    ui::connect_view(view, data);
    page::connect_view(view, data);
    page_process::connect_view(view, data);
    fullscreen::connect_view(view, data);
    let find = unsafe { webkit_web_view_get_find_controller(view) };
    capture::connect_find(find, data);
    layout::set_frame(view, options.frame);
    layout::set_painted(view, !hosted);
    unsafe { gtk_widget_set_parent(view, build.container) };
    accessible::hide_key_translator(view);
    accessible::publish(view);
    let entry = WebViewEntry { view, manager, find, parent: options.parent, chrome };
    let loaded = options.session.is_some() || load_address(view, &content_address(&options.content));
    (entry, loaded)
}

pub(crate) fn content_address(content: &Content) -> String {
    match content {
        Content::Url(url) => url.clone(),
        Content::Chrome { path } => chrome_url(path),
    }
}

pub(crate) fn cleaned(address: &str) -> String {
    let clean = if crate::link_cleaning() { crate::clean_url(address) } else { None };
    clean.unwrap_or_else(|| address.to_owned())
}

pub(crate) fn warned(webview: WebViewId, address: &str) -> bool {
    let blocked = dangerous_sites::opens_dangerous_site(webview, address);
    if blocked {
        upgrade::warn(webview, address);
    }
    blocked
}

pub(crate) fn open_address(view: Ptr, id: WebViewId, address: &str) {
    if !load_address(view, address) {
        runtime::emit(Event::LoadFailed { webview: id, url: address.to_string(), error: "invalid URL".to_string() });
    }
}

pub(crate) fn load_address(view: Ptr, address: &str) -> bool {
    if !has_scheme(address) {
        return false;
    }
    let clean = cleaned(address);
    if !registry::id_for(view).is_some_and(|webview| warned(webview, address) || warned(webview, &clean)) {
        upgrade::open(view, &clean);
    }
    true
}

pub(crate) fn move_to(view: Ptr, container: Ptr) {
    fullscreen::restore(view);
    unsafe {
        g_object_ref(view);
        gtk_widget_unparent(view);
        gtk_widget_set_parent(view, container);
        g_object_unref(view);
    }
    accessible::publish(view);
}

impl WebViewEntry {
    pub(crate) fn teardown(self, id: WebViewId) {
        let data = registry::data(id);
        disconnect_data(self.view, data);
        disconnect_data(self.manager, data);
        disconnect_data(self.find, data);
        registry::unregister(id);
        page_process::forget(id);
        filters::detach(id);
        unsafe {
            webkit_web_view_stop_loading(self.view);
            if self.chrome {
                let name = cstring(CHROME_HANDLER);
                webkit_user_content_manager_unregister_script_message_handler(self.manager, name.as_ptr(), std::ptr::null());
            } else {
                let (name, world) = (cstring(AGENT_HANDLER), cstring(AGENT_WORLD));
                webkit_user_content_manager_unregister_script_message_handler(self.manager, name.as_ptr(), world.as_ptr());
            }
            webkit_user_content_manager_remove_all_scripts(self.manager);
        }
        fullscreen::restore(self.view);
        unsafe { gtk_widget_unparent(self.view) };
        layout::forget(self.view);
        unsafe {
            g_object_unref(self.view);
            g_object_unref(self.manager);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_follows_the_first_plain_locale_name() {
        let pick = |names: &[&str]| spelling_language(names.iter().map(|name| (*name).to_owned()));
        assert_eq!(pick(&["de_AT.UTF-8", "de_AT", "de.UTF-8", "de", "C"]), "de_AT");
        assert_eq!(pick(&["ca_ES@valencia", "ca_ES", "ca", "C"]), "ca_ES");
        assert_eq!(pick(&["fr", "C"]), "fr");
        assert_eq!(pick(&["C.UTF-8", "C"]), "en_US");
        assert_eq!(pick(&["POSIX", ""]), "en_US");
    }
}
