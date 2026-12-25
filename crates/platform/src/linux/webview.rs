use std::ffi::{CString, c_char, c_int};

use super::capture;
use super::ffi::{
    GValue, GdkRgba, Ptr, TRUE, cstring, disconnect_data, g_object_new_with_properties, g_object_ref, g_object_ref_sink, g_object_unref,
    g_value_init, g_value_set_object, g_value_unset, gbool, gtk_widget_set_parent, gtk_widget_unparent, webkit_network_session_get_type,
    webkit_settings_get_type, webkit_settings_new, webkit_settings_set_enable_back_forward_navigation_gestures,
    webkit_settings_set_enable_developer_extras, webkit_settings_set_user_agent, webkit_user_content_manager_add_script,
    webkit_user_content_manager_get_type, webkit_user_content_manager_new, webkit_user_content_manager_register_script_message_handler,
    webkit_user_content_manager_register_script_message_handler_with_reply, webkit_user_content_manager_remove_all_scripts,
    webkit_user_content_manager_unregister_script_message_handler, webkit_user_script_new, webkit_user_script_new_for_world,
    webkit_user_script_unref, webkit_web_view_get_find_controller, webkit_web_view_get_type, webkit_web_view_load_uri,
    webkit_web_view_set_background_color, webkit_web_view_stop_loading,
};
use super::ffi_filters::webkit_network_session_set_itp_enabled;
use super::filters;
use super::fullscreen;
use super::layout;
use super::messages;
use super::navigation;
use super::page;
use super::registry;
use super::ui;
use crate::chrome_url::chrome_url;
use crate::launch::has_scheme;
use crate::script::{AGENT_HANDLER, AGENT_WORLD, CHROME_HANDLER};
use crate::types::{Content, Parent, UserScript, WebViewId, WebViewOptions, World};

const INJECT_ALL_FRAMES: c_int = 0;
const INJECT_TOP_FRAME: c_int = 1;
const AT_DOCUMENT_START: c_int = 0;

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

pub(crate) fn add_user_script(manager: Ptr, script: &UserScript) {
    let source = cstring(&script.source);
    let frames = if script.all_frames { INJECT_ALL_FRAMES } else { INJECT_TOP_FRAME };
    let null = std::ptr::null_mut();
    let native = match world_name(script.world) {
        Some(world) => unsafe { webkit_user_script_new_for_world(source.as_ptr(), frames, AT_DOCUMENT_START, world.as_ptr(), null, null) },
        None => unsafe { webkit_user_script_new(source.as_ptr(), frames, AT_DOCUMENT_START, null, null) },
    };
    unsafe {
        webkit_user_content_manager_add_script(manager, native);
        webkit_user_script_unref(native);
    }
}

pub(crate) fn replace_scripts(manager: Ptr, scripts: &[UserScript]) {
    unsafe { webkit_user_content_manager_remove_all_scripts(manager) };
    for script in scripts {
        add_user_script(manager, script);
    }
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

fn settings(options: &WebViewOptions, chrome: bool) -> Ptr {
    let settings = unsafe { webkit_settings_new() };
    unsafe {
        webkit_settings_set_enable_developer_extras(settings, gbool(cfg!(debug_assertions)));
        webkit_settings_set_enable_back_forward_navigation_gestures(settings, gbool(!chrome));
        if let Some(agent) = &options.user_agent {
            let agent = cstring(agent);
            webkit_settings_set_user_agent(settings, agent.as_ptr());
        }
    }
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
    for script in &options.user_scripts {
        add_user_script(manager, script);
    }
    register_handlers(manager, chrome, data);
    filters::attach(build.id, manager);
    unsafe { webkit_network_session_set_itp_enabled(build.session, TRUE) };
    let settings = settings(options, chrome);
    let view = new_view(build.session, manager, settings);
    unsafe { g_object_unref(settings) };
    if options.transparent {
        let clear = GdkRgba { red: 0.0, green: 0.0, blue: 0.0, alpha: 0.0 };
        unsafe { webkit_web_view_set_background_color(view, &clear) };
    }
    registry::register(view, build.id, chrome, matches!(options.parent, Parent::Host(_)));
    navigation::connect_view(view, data);
    ui::connect_view(view, data);
    page::connect_view(view, data);
    fullscreen::connect_view(view, data);
    let find = unsafe { webkit_web_view_get_find_controller(view) };
    capture::connect_find(find, data);
    layout::set_frame(view, options.frame);
    unsafe { gtk_widget_set_parent(view, build.container) };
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

pub(crate) fn load_address(view: Ptr, address: &str) -> bool {
    if !has_scheme(address) {
        return false;
    }
    let address = cstring(&cleaned(address));
    unsafe { webkit_web_view_load_uri(view, address.as_ptr()) };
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
}

impl WebViewEntry {
    pub(crate) fn teardown(self, id: WebViewId) {
        let data = registry::data(id);
        disconnect_data(self.view, data);
        disconnect_data(self.manager, data);
        disconnect_data(self.find, data);
        registry::unregister(id);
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
