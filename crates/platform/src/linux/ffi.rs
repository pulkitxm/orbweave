use std::ffi::{CStr, CString, c_char, c_double, c_int, c_uint, c_ulong, c_void};
use std::sync::OnceLock;

pub(crate) type Ptr = *mut c_void;
pub(crate) type GType = usize;
pub(crate) type SourceFunc = unsafe extern "C" fn(Ptr) -> c_int;
pub(crate) type AsyncReady = unsafe extern "C" fn(Ptr, Ptr, Ptr);
pub(crate) type SchemeFunc = unsafe extern "C" fn(Ptr, Ptr);
pub(crate) type MeasureFunc = unsafe extern "C" fn(Ptr, c_int, c_int, *mut c_int, *mut c_int, *mut c_int, *mut c_int);
pub(crate) type AllocateFunc = unsafe extern "C" fn(Ptr, c_int, c_int, c_int);
pub(crate) type ShortcutFunc = unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int;
pub(crate) type PrinterFunc = unsafe extern "C" fn(Ptr, Ptr) -> c_int;
pub(crate) type DbusSignalFunc = unsafe extern "C" fn(Ptr, *const c_char, *const c_char, *const c_char, *const c_char, Ptr, Ptr);

pub(crate) const FALSE: c_int = 0;
pub(crate) const TRUE: c_int = 1;

#[repr(C)]
pub(crate) struct GError {
    pub domain: u32,
    pub code: c_int,
    pub message: *mut c_char,
}

#[repr(C)]
pub(crate) struct GList {
    pub data: Ptr,
    pub next: *mut GList,
    pub prev: *mut GList,
}

#[repr(C)]
pub(crate) struct GValue {
    pub g_type: GType,
    pub data: [u64; 2],
}

impl GValue {
    pub(crate) fn zeroed() -> Self {
        Self { g_type: 0, data: [0; 2] }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct GdkKeymapKey {
    pub keycode: c_uint,
    pub group: c_int,
    pub level: c_int,
}

#[repr(C)]
pub(crate) struct GdkRectangle {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
}

#[repr(C)]
pub(crate) struct GdkRgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

#[repr(C)]
pub(crate) struct GParamSpec {
    pub instance: Ptr,
    pub name: *const c_char,
    pub flags: c_uint,
    pub value_type: GType,
}

const RTLD_NOW: c_int = 2;
const LIBRARIES: [&CStr; 2] = [c"libwebkitgtk-6.0.so.4", c"libwebkitgtk-6.0.so"];

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
}

struct Library(Ptr);

impl Library {
    fn open() -> Result<Self, String> {
        for name in LIBRARIES {
            let handle = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
            if !handle.is_null() {
                return Ok(Self(handle));
            }
        }
        Err("WebKitGTK 6.0 is not installed: libwebkitgtk-6.0.so.4 could not be loaded".to_string())
    }

    fn symbol(&self, name: &'static str) -> Result<Ptr, String> {
        let symbol = CStr::from_bytes_with_nul(name.as_bytes()).map_err(|error| error.to_string())?;
        let pointer = unsafe { dlsym(self.0, symbol.as_ptr()) };
        if pointer.is_null() {
            return Err(format!("the installed GTK or WebKitGTK has no symbol {}", name.trim_end_matches('\0')));
        }
        Ok(pointer)
    }
}

macro_rules! api {
    ($(fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: unsafe extern "C" fn($($kind),*) $(-> $ret)?,)*
        }

        impl Api {
            fn load(library: &Library) -> Result<Self, String> {
                Ok(Self {
                    $($name: unsafe {
                        std::mem::transmute::<Ptr, unsafe extern "C" fn($($kind),*) $(-> $ret)?>(
                            library.symbol(concat!(stringify!($name), "\0"))?,
                        )
                    },)*
                })
            }
        }

        $(
            #[allow(clippy::too_many_arguments, dead_code)]
            pub(crate) unsafe fn $name($($arg: $kind),*) $(-> $ret)? {
                unsafe { (api().$name)($($arg),*) }
            }
        )*
    };
}

unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

pub(crate) fn load() -> Result<(), String> {
    API.get_or_init(|| Library::open().and_then(|library| Api::load(&library))).as_ref().map(|_| ()).map_err(Clone::clone)
}

fn api() -> &'static Api {
    match API.get() {
        Some(Ok(api)) => api,
        _ => {
            eprintln!("orbweave-platform: GTK was used before it was loaded");
            std::process::abort()
        }
    }
}

api! {
    fn g_free(memory: Ptr);
    fn g_set_prgname(name: *const c_char);
    fn g_set_application_name(name: *const c_char);
    fn gtk_window_set_default_icon_name(name: *const c_char);
    fn g_error_free(error: *mut GError);
    fn g_quark_to_string(quark: u32) -> *const c_char;
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut GError;
    fn g_object_ref(object: Ptr) -> Ptr;
    fn g_object_ref_sink(object: Ptr) -> Ptr;
    fn g_object_unref(object: Ptr);
    fn g_object_new_with_properties(object_type: GType, count: c_uint, names: *const *const c_char, values: *const GValue) -> Ptr;
    fn g_object_get_property(object: Ptr, name: *const c_char, value: *mut GValue);
    fn g_object_set_property(object: Ptr, name: *const c_char, value: *const GValue);
    fn g_value_set_string(value: *mut GValue, text: *const c_char);
    fn g_object_class_find_property(class: Ptr, name: *const c_char) -> *mut GParamSpec;
    fn g_value_init(value: *mut GValue, kind: GType) -> *mut GValue;
    fn g_value_unset(value: *mut GValue);
    fn g_value_set_object(value: *mut GValue, object: Ptr);
    fn g_value_set_boolean(value: *mut GValue, flag: c_int);
    fn g_value_get_boolean(value: *const GValue) -> c_int;
    fn g_value_get_enum(value: *const GValue) -> c_int;
    fn g_value_set_enum(value: *mut GValue, number: c_int);
    fn g_value_get_string(value: *const GValue) -> *const c_char;
    fn g_signal_connect_data(instance: Ptr, signal: *const c_char, handler: Ptr, data: Ptr, destroy: Ptr, flags: c_int) -> c_ulong;
    fn g_signal_handler_disconnect(instance: Ptr, handler: c_ulong);
    fn g_signal_handlers_disconnect_matched(
        instance: Ptr,
        mask: c_int,
        signal: c_uint,
        detail: u32,
        closure: Ptr,
        function: Ptr,
        data: Ptr,
    ) -> c_uint;
    fn g_type_check_instance_is_a(instance: Ptr, kind: GType) -> c_int;
    fn g_main_context_invoke(context: Ptr, function: SourceFunc, data: Ptr);
    fn g_main_context_iteration(context: Ptr, may_block: c_int) -> c_int;
    fn g_main_context_set_poll_func(context: Ptr, function: Ptr);
    fn g_main_loop_new(context: Ptr, running: c_int) -> Ptr;
    fn g_main_loop_run(main_loop: Ptr);
    fn g_main_loop_quit(main_loop: Ptr);
    fn g_timeout_add_full(priority: c_int, interval: c_uint, function: SourceFunc, data: Ptr, notify: Ptr) -> c_uint;
    fn g_source_remove(id: c_uint) -> c_int;
    fn g_idle_add_full(priority: c_int, function: SourceFunc, data: Ptr, notify: Ptr) -> c_uint;
    fn g_unix_signal_add(signal: c_int, function: SourceFunc, data: Ptr) -> c_uint;
    fn g_bytes_new(data: *const c_void, size: usize) -> Ptr;
    fn g_bytes_get_data(bytes: Ptr, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: Ptr);
    fn g_list_free(list: *mut GList);
    fn g_date_time_new_from_unix_utc(seconds: i64) -> Ptr;
    fn g_date_time_to_unix(date: Ptr) -> i64;
    fn g_date_time_unref(date: Ptr);
    fn g_variant_type_new(text: *const c_char) -> Ptr;
    fn g_variant_type_free(kind: Ptr);
    fn g_variant_builder_new(kind: Ptr) -> Ptr;
    fn g_variant_builder_add_value(builder: Ptr, value: Ptr);
    fn g_variant_builder_end(builder: Ptr) -> Ptr;
    fn g_variant_builder_unref(builder: Ptr);
    fn g_variant_new_string(text: *const c_char) -> Ptr;
    fn g_variant_new_tuple(children: *const Ptr, count: usize) -> Ptr;
    fn g_variant_unref(value: Ptr);
    fn g_variant_is_of_type(value: Ptr, kind: *const c_char) -> c_int;
    fn g_variant_get_child_value(value: Ptr, index: usize) -> Ptr;
    fn g_variant_get_variant(value: Ptr) -> Ptr;
    fn g_variant_get_uint32(value: Ptr) -> u32;
    fn g_variant_get_string(value: Ptr, length: *mut usize) -> *const c_char;
    fn g_get_user_special_dir(directory: c_int) -> *const c_char;
    fn g_memory_input_stream_new_from_bytes(bytes: Ptr) -> Ptr;
    fn g_bus_get(bus: c_int, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn g_bus_get_finish(result: Ptr, error: *mut *mut GError) -> Ptr;
    fn g_dbus_connection_call(
        connection: Ptr,
        name: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        method: *const c_char,
        parameters: Ptr,
        reply_type: Ptr,
        flags: c_int,
        timeout: c_int,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn g_dbus_connection_new_for_address(
        address: *const c_char,
        flags: c_int,
        observer: Ptr,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn g_dbus_connection_new_for_address_finish(result: Ptr, error: *mut *mut GError) -> Ptr;
    fn g_dbus_connection_call_finish(connection: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn g_dbus_connection_signal_subscribe(
        connection: Ptr,
        sender: *const c_char,
        interface: *const c_char,
        member: *const c_char,
        path: *const c_char,
        first_argument: *const c_char,
        flags: c_int,
        callback: DbusSignalFunc,
        data: Ptr,
        destroy: Ptr,
    ) -> c_uint;
    fn g_app_info_launch_default_for_uri_async(
        uri: *const c_char,
        context: Ptr,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn g_app_info_launch_default_for_uri_finish(result: Ptr, error: *mut *mut GError) -> c_int;
    fn g_file_query_default_handler(file: Ptr, cancellable: Ptr, error: *mut *mut GError) -> Ptr;
    fn g_file_new_for_path(path: *const c_char) -> Ptr;
    fn g_file_get_uri(file: Ptr) -> *mut c_char;

    fn gtk_init_check() -> c_int;
    fn gtk_window_new() -> Ptr;
    fn gtk_window_set_title(window: Ptr, title: *const c_char);
    fn gtk_window_set_default_size(window: Ptr, width: c_int, height: c_int);
    fn gtk_window_set_child(window: Ptr, child: Ptr);
    fn gtk_window_set_decorated(window: Ptr, decorated: c_int);
    fn gtk_window_present(window: Ptr);
    fn gtk_window_destroy(window: Ptr);
    fn gtk_window_fullscreen(window: Ptr);
    fn gtk_window_unfullscreen(window: Ptr);
    fn gtk_window_is_fullscreen(window: Ptr) -> c_int;
    fn gtk_window_minimize(window: Ptr);
    fn gtk_window_is_active(window: Ptr) -> c_int;
    fn gtk_window_get_focus(window: Ptr) -> Ptr;
    fn gtk_widget_set_visible(widget: Ptr, visible: c_int);
    fn gtk_widget_get_visible(widget: Ptr) -> c_int;
    fn gtk_widget_set_parent(widget: Ptr, parent: Ptr);
    fn gtk_widget_unparent(widget: Ptr);
    fn gtk_widget_get_parent(widget: Ptr) -> Ptr;
    fn gtk_widget_insert_before(widget: Ptr, parent: Ptr, next: Ptr);
    fn gtk_widget_get_first_child(widget: Ptr) -> Ptr;
    fn gtk_widget_get_next_sibling(widget: Ptr) -> Ptr;
    fn gtk_widget_measure(
        widget: Ptr,
        orientation: c_int,
        for_size: c_int,
        minimum: *mut c_int,
        natural: *mut c_int,
        minimum_baseline: *mut c_int,
        natural_baseline: *mut c_int,
    );
    fn gtk_widget_size_allocate(widget: Ptr, allocation: *const GdkRectangle, baseline: c_int);
    fn gtk_widget_allocate(widget: Ptr, width: c_int, height: c_int, baseline: c_int, transform: Ptr);
    fn gtk_widget_queue_allocate(widget: Ptr);
    fn gtk_widget_get_width(widget: Ptr) -> c_int;
    fn gtk_widget_get_height(widget: Ptr) -> c_int;
    fn gtk_widget_set_size_request(widget: Ptr, width: c_int, height: c_int);
    fn gtk_widget_set_layout_manager(widget: Ptr, manager: Ptr);
    fn gtk_widget_grab_focus(widget: Ptr) -> c_int;
    fn gtk_widget_set_can_target(widget: Ptr, can_target: c_int);
    fn gtk_widget_set_can_focus(widget: Ptr, can_focus: c_int);
    fn gtk_widget_set_focusable(widget: Ptr, focusable: c_int);
    fn gtk_widget_set_sensitive(widget: Ptr, sensitive: c_int);
    fn gtk_widget_set_opacity(widget: Ptr, opacity: c_double);
    fn gtk_widget_set_overflow(widget: Ptr, overflow: c_int);
    fn gtk_widget_add_css_class(widget: Ptr, class: *const c_char);
    fn gtk_widget_remove_css_class(widget: Ptr, class: *const c_char);
    fn gtk_css_provider_new() -> Ptr;
    fn gtk_css_provider_load_from_data(provider: Ptr, data: *const c_char, length: isize);
    fn gtk_style_context_add_provider_for_display(display: Ptr, provider: Ptr, priority: c_uint);
    fn gtk_widget_insert_after(widget: Ptr, parent: Ptr, previous: Ptr);
    fn gtk_accessible_update_state_value(accessible: Ptr, count: c_int, states: *const c_int, values: *const GValue);
    fn gtk_accessible_reset_relation(accessible: Ptr, relation: c_int);
    fn gtk_widget_action_set_enabled(widget: Ptr, action: *const c_char, enabled: c_int);
    fn gtk_accessible_role_get_type() -> GType;
    fn gtk_accessible_update_property_value(accessible: Ptr, count: c_int, names: *const c_int, values: *const GValue);
    fn gtk_widget_add_controller(widget: Ptr, controller: Ptr);
    fn gtk_widget_remove_controller(widget: Ptr, controller: Ptr);
    fn gtk_box_new(orientation: c_int, spacing: c_int) -> Ptr;
    fn gtk_custom_layout_new(request_mode: Ptr, measure: MeasureFunc, allocate: AllocateFunc) -> Ptr;
    fn gtk_native_get_surface(native: Ptr) -> Ptr;
    fn gtk_settings_get_default() -> Ptr;
    fn gtk_settings_reset_property(settings: Ptr, name: *const c_char);
    fn gtk_event_controller_key_new() -> Ptr;
    fn gtk_event_controller_legacy_new() -> Ptr;
    fn gdk_event_get_event_type(event: Ptr) -> c_int;
    fn gtk_shortcut_controller_new() -> Ptr;
    fn gtk_shortcut_controller_add_shortcut(controller: Ptr, shortcut: Ptr);
    fn gtk_shortcut_controller_set_scope(controller: Ptr, scope: c_int);
    fn gtk_event_controller_set_propagation_phase(controller: Ptr, phase: c_int);
    fn gtk_shortcut_new(trigger: Ptr, action: Ptr) -> Ptr;
    fn gtk_keyval_trigger_new(keyval: c_uint, modifiers: c_uint) -> Ptr;
    fn gtk_callback_action_new(callback: ShortcutFunc, data: Ptr, destroy: Ptr) -> Ptr;
    fn gtk_print_settings_new() -> Ptr;
    fn gtk_print_settings_set(settings: Ptr, key: *const c_char, value: *const c_char);
    fn gtk_enumerate_printers(function: PrinterFunc, data: Ptr, destroy: Ptr, wait: c_int);
    fn gtk_printer_get_name(printer: Ptr) -> *const c_char;
    fn gtk_printer_is_virtual(printer: Ptr) -> c_int;
    fn gtk_printer_accepts_pdf(printer: Ptr) -> c_int;
    fn gdk_display_get_default() -> Ptr;
    fn gdk_display_map_keyval(display: Ptr, keyval: c_uint, keys: *mut *mut GdkKeymapKey, count: *mut c_int) -> c_int;
    fn gdk_display_translate_key(display: Ptr, keycode: c_uint, state: c_uint, group: c_int, keyval: *mut c_uint, group_used: *mut c_int, level: *mut c_int, consumed: *mut c_uint) -> c_int;
    fn gdk_display_get_clipboard(display: Ptr) -> Ptr;
    fn gdk_display_get_default_seat(display: Ptr) -> Ptr;
    fn gdk_seat_get_pointer(seat: Ptr) -> Ptr;
    fn gdk_surface_get_device_position(surface: Ptr, device: Ptr, x: *mut c_double, y: *mut c_double, mask: *mut c_uint) -> c_int;
    fn gdk_toplevel_begin_move(toplevel: Ptr, device: Ptr, button: c_int, x: c_double, y: c_double, timestamp: u32);
    fn gdk_clipboard_set_text(clipboard: Ptr, text: *const c_char);
    fn gdk_clipboard_is_local(clipboard: Ptr) -> c_int;
    fn gdk_clipboard_get_content(clipboard: Ptr) -> Ptr;
    fn gdk_content_provider_get_value(provider: Ptr, value: *mut GValue, error: *mut *mut GError) -> c_int;
    fn gdk_clipboard_read_text_async(clipboard: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn gdk_clipboard_read_text_finish(clipboard: Ptr, result: Ptr, error: *mut *mut GError) -> *mut c_char;
    fn gdk_texture_get_width(texture: Ptr) -> c_int;
    fn gdk_texture_get_height(texture: Ptr) -> c_int;
    fn gdk_texture_download(texture: Ptr, data: *mut u8, stride: usize);
    fn gdk_memory_texture_new(width: c_int, height: c_int, format: c_int, bytes: Ptr, stride: usize) -> Ptr;
    fn gdk_texture_save_to_png_bytes(texture: Ptr) -> Ptr;

    fn webkit_web_view_get_type() -> GType;
    fn webkit_network_session_get_type() -> GType;
    fn webkit_user_content_manager_get_type() -> GType;
    fn webkit_settings_get_type() -> GType;
    fn webkit_user_media_permission_request_get_type() -> GType;
    fn webkit_geolocation_permission_request_get_type() -> GType;
    fn webkit_notification_permission_request_get_type() -> GType;
    fn webkit_pointer_lock_permission_request_get_type() -> GType;
    fn webkit_device_info_permission_request_get_type() -> GType;
    fn webkit_media_key_system_permission_request_get_type() -> GType;
    fn webkit_website_data_access_permission_request_get_type() -> GType;
    fn webkit_network_error_quark() -> u32;
    fn webkit_policy_error_quark() -> u32;
    fn webkit_web_context_get_default() -> Ptr;
    fn webkit_web_context_register_uri_scheme(context: Ptr, scheme: *const c_char, callback: SchemeFunc, data: Ptr, destroy: Ptr);
    fn webkit_web_context_get_security_manager(context: Ptr) -> Ptr;
    fn webkit_security_manager_register_uri_scheme_as_secure(manager: Ptr, scheme: *const c_char);
    fn webkit_uri_scheme_request_get_uri(request: Ptr) -> *const c_char;
    fn webkit_uri_scheme_request_get_web_view(request: Ptr) -> Ptr;
    fn webkit_uri_scheme_request_finish_with_response(request: Ptr, response: Ptr);
    fn webkit_uri_scheme_request_finish_error(request: Ptr, error: *mut GError);
    fn webkit_uri_scheme_response_new(stream: Ptr, length: i64) -> Ptr;
    fn webkit_uri_scheme_response_set_status(response: Ptr, status: c_uint, reason: *const c_char);
    fn webkit_uri_scheme_response_set_content_type(response: Ptr, content_type: *const c_char);
    fn webkit_uri_scheme_response_set_http_headers(response: Ptr, headers: Ptr);
    fn soup_message_headers_new(kind: c_int) -> Ptr;
    fn soup_message_headers_append(headers: Ptr, name: *const c_char, value: *const c_char);
    fn soup_message_headers_get_one(headers: Ptr, name: *const c_char) -> *const c_char;
    fn webkit_network_session_new(data: *const c_char, cache: *const c_char) -> Ptr;
    fn webkit_network_session_new_ephemeral() -> Ptr;
    fn webkit_network_session_get_cookie_manager(session: Ptr) -> Ptr;
    fn webkit_cookie_manager_set_persistent_storage(manager: Ptr, filename: *const c_char, storage: c_int);
    fn webkit_network_session_get_website_data_manager(session: Ptr) -> Ptr;
    fn webkit_user_content_manager_new() -> Ptr;
    fn webkit_user_content_manager_add_script(manager: Ptr, script: Ptr);
    fn webkit_user_content_manager_remove_all_scripts(manager: Ptr);
    fn webkit_user_content_manager_register_script_message_handler(manager: Ptr, name: *const c_char, world: *const c_char) -> c_int;
    fn webkit_user_content_manager_register_script_message_handler_with_reply(
        manager: Ptr,
        name: *const c_char,
        world: *const c_char,
    ) -> c_int;
    fn webkit_user_content_manager_unregister_script_message_handler(manager: Ptr, name: *const c_char, world: *const c_char);
    fn webkit_user_script_new(source: *const c_char, frames: c_int, time: c_int, allow: Ptr, block: Ptr) -> Ptr;
    fn webkit_user_script_new_for_world(
        source: *const c_char,
        frames: c_int,
        time: c_int,
        world: *const c_char,
        allow: Ptr,
        block: Ptr,
    ) -> Ptr;
    fn webkit_user_script_unref(script: Ptr);
    fn webkit_script_message_reply_return_value(reply: Ptr, value: Ptr);
    fn jsc_value_get_context(value: Ptr) -> Ptr;
    fn jsc_value_new_null(context: Ptr) -> Ptr;
    fn jsc_value_is_string(value: Ptr) -> c_int;
    fn jsc_value_to_string(value: Ptr) -> *mut c_char;
    fn jsc_value_to_json(value: Ptr, indent: c_uint) -> *mut c_char;
    fn webkit_settings_new() -> Ptr;
    fn webkit_settings_set_user_agent(settings: Ptr, agent: *const c_char);
    fn webkit_settings_set_hardware_acceleration_policy(settings: Ptr, policy: c_int);
    fn webkit_settings_set_enable_developer_extras(settings: Ptr, enabled: c_int);
    fn webkit_settings_set_enable_back_forward_navigation_gestures(settings: Ptr, enabled: c_int);
    fn webkit_web_view_load_uri(view: Ptr, uri: *const c_char);
    fn webkit_web_view_load_alternate_html(view: Ptr, content: *const c_char, content_uri: *const c_char, base_uri: *const c_char);
    fn webkit_web_view_reload(view: Ptr);
    fn webkit_web_view_stop_loading(view: Ptr);
    fn webkit_web_view_set_zoom_level(view: Ptr, zoom: c_double);
    fn webkit_web_view_set_is_muted(view: Ptr, muted: c_int);
    fn webkit_web_view_get_uri(view: Ptr) -> *const c_char;
    fn webkit_web_view_get_title(view: Ptr) -> *const c_char;
    fn webkit_web_view_can_go_back(view: Ptr) -> c_int;
    fn webkit_web_view_can_go_forward(view: Ptr) -> c_int;
    fn webkit_web_view_get_estimated_load_progress(view: Ptr) -> c_double;
    fn webkit_web_view_is_playing_audio(view: Ptr) -> c_int;
    fn webkit_web_view_get_is_web_process_responsive(view: Ptr) -> c_int;
    fn webkit_web_view_set_background_color(view: Ptr, color: *const GdkRgba);
    fn webkit_web_view_execute_editing_command(view: Ptr, command: *const c_char);
    fn webkit_web_view_evaluate_javascript(
        view: Ptr,
        script: *const c_char,
        length: isize,
        world: *const c_char,
        source: *const c_char,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_web_view_call_async_javascript_function(
        view: Ptr,
        body: *const c_char,
        length: isize,
        arguments: Ptr,
        world: *const c_char,
        source: *const c_char,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_web_view_call_async_javascript_function_finish(view: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn webkit_web_view_get_snapshot(view: Ptr, region: c_int, options: c_int, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_web_view_get_snapshot_finish(view: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn webkit_web_view_get_find_controller(view: Ptr) -> Ptr;
    fn webkit_find_controller_search(controller: Ptr, text: *const c_char, options: u32, max: c_uint);
    fn webkit_find_controller_search_finish(controller: Ptr);
    fn webkit_find_controller_search_next(controller: Ptr);
    fn webkit_find_controller_search_previous(controller: Ptr);
    fn webkit_web_view_get_session_state(view: Ptr) -> Ptr;
    fn webkit_web_view_session_state_serialize(state: Ptr) -> Ptr;
    fn webkit_web_view_session_state_new(bytes: Ptr) -> Ptr;
    fn webkit_web_view_session_state_unref(state: Ptr);
    fn webkit_web_view_restore_session_state(view: Ptr, state: Ptr);
    fn webkit_web_view_get_back_forward_list(view: Ptr) -> Ptr;
    fn webkit_back_forward_list_get_current_item(list: Ptr) -> Ptr;
    fn webkit_back_forward_list_get_back_item(list: Ptr) -> Ptr;
    fn webkit_back_forward_list_get_forward_item(list: Ptr) -> Ptr;
    fn webkit_back_forward_list_item_get_uri(item: Ptr) -> *const c_char;
    fn webkit_web_view_go_to_back_forward_list_item(view: Ptr, item: Ptr);
    fn webkit_print_operation_new(view: Ptr) -> Ptr;
    fn webkit_print_operation_set_print_settings(operation: Ptr, settings: Ptr);
    fn webkit_print_operation_print(operation: Ptr);
    fn webkit_cookie_manager_get_all_cookies(manager: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_get_all_cookies_finish(manager: Ptr, result: Ptr, error: *mut *mut GError) -> *mut GList;
    fn webkit_cookie_manager_add_cookie(manager: Ptr, cookie: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_add_cookie_finish(manager: Ptr, result: Ptr, error: *mut *mut GError) -> c_int;
    fn webkit_website_data_manager_clear(
        manager: Ptr,
        types: c_uint,
        timespan: i64,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_website_data_manager_clear_finish(manager: Ptr, result: Ptr, error: *mut *mut GError) -> c_int;
    fn soup_cookie_new(name: *const c_char, value: *const c_char, domain: *const c_char, path: *const c_char, max_age: c_int) -> Ptr;
    fn soup_cookie_free(cookie: Ptr);
    fn soup_cookie_get_name(cookie: Ptr) -> *const c_char;
    fn soup_cookie_get_value(cookie: Ptr) -> *const c_char;
    fn soup_cookie_get_domain(cookie: Ptr) -> *const c_char;
    fn soup_cookie_get_path(cookie: Ptr) -> *const c_char;
    fn soup_cookie_get_expires(cookie: Ptr) -> Ptr;
    fn soup_cookie_get_secure(cookie: Ptr) -> c_int;
    fn soup_cookie_get_http_only(cookie: Ptr) -> c_int;
    fn soup_cookie_get_same_site_policy(cookie: Ptr) -> c_int;
    fn soup_cookie_set_expires(cookie: Ptr, expires: Ptr);
    fn soup_cookie_set_secure(cookie: Ptr, secure: c_int);
    fn soup_cookie_set_http_only(cookie: Ptr, http_only: c_int);
    fn soup_cookie_set_same_site_policy(cookie: Ptr, policy: c_int);
    fn webkit_navigation_policy_decision_get_navigation_action(decision: Ptr) -> Ptr;
    fn webkit_navigation_action_get_navigation_type(action: Ptr) -> c_int;
    fn webkit_navigation_action_get_mouse_button(action: Ptr) -> c_uint;
    fn webkit_navigation_action_get_modifiers(action: Ptr) -> c_uint;
    fn webkit_navigation_action_get_request(action: Ptr) -> Ptr;
    fn webkit_navigation_action_is_user_gesture(action: Ptr) -> c_int;
    fn webkit_navigation_action_get_frame_name(action: Ptr) -> *const c_char;
    fn webkit_uri_request_get_uri(request: Ptr) -> *const c_char;
    fn webkit_policy_decision_ignore(decision: Ptr);
    fn webkit_policy_decision_download(decision: Ptr);
    fn webkit_response_policy_decision_is_mime_type_supported(decision: Ptr) -> c_int;
    fn webkit_response_policy_decision_get_response(decision: Ptr) -> Ptr;
    fn webkit_uri_response_get_http_headers(response: Ptr) -> Ptr;
    fn webkit_uri_response_get_content_length(response: Ptr) -> u64;
    fn webkit_script_dialog_get_dialog_type(dialog: Ptr) -> c_int;
    fn webkit_script_dialog_get_message(dialog: Ptr) -> *const c_char;
    fn webkit_script_dialog_prompt_get_default_text(dialog: Ptr) -> *const c_char;
    fn webkit_script_dialog_prompt_set_text(dialog: Ptr, text: *const c_char);
    fn webkit_script_dialog_confirm_set_confirmed(dialog: Ptr, confirmed: c_int);
    fn webkit_script_dialog_ref(dialog: Ptr) -> Ptr;
    fn webkit_script_dialog_unref(dialog: Ptr);
    fn webkit_script_dialog_close(dialog: Ptr);
    fn webkit_permission_request_allow(request: Ptr);
    fn webkit_permission_request_deny(request: Ptr);
    fn webkit_user_media_permission_is_for_audio_device(request: Ptr) -> c_int;
    fn webkit_user_media_permission_is_for_video_device(request: Ptr) -> c_int;
    fn webkit_user_media_permission_is_for_display_device(request: Ptr) -> c_int;
    fn webkit_file_chooser_request_get_select_multiple(request: Ptr) -> c_int;
    fn webkit_file_chooser_request_select_files(request: Ptr, files: *const *const c_char);
    fn webkit_file_chooser_request_cancel(request: Ptr);
    fn webkit_download_get_request(download: Ptr) -> Ptr;
    fn webkit_download_get_response(download: Ptr) -> Ptr;
    fn webkit_download_set_destination(download: Ptr, path: *const c_char);
    fn webkit_download_get_received_data_length(download: Ptr) -> u64;
    fn webkit_download_get_web_view(download: Ptr) -> Ptr;
    fn webkit_download_cancel(download: Ptr);

    fn g_menu_new() -> Ptr;
    fn g_menu_append(menu: Ptr, label: *const c_char, action: *const c_char);
    fn g_menu_append_section(menu: Ptr, label: *const c_char, section: Ptr);
    fn g_menu_append_submenu(menu: Ptr, label: *const c_char, submenu: Ptr);
    fn g_simple_action_new(name: *const c_char, parameter: Ptr) -> Ptr;
    fn g_simple_action_set_enabled(action: Ptr, enabled: c_int);
    fn g_simple_action_group_new() -> Ptr;
    fn g_action_map_add_action(map: Ptr, action: Ptr);
    fn gtk_widget_insert_action_group(widget: Ptr, name: *const c_char, group: Ptr);
    fn gtk_widget_get_mapped(widget: Ptr) -> c_int;
    fn gtk_widget_get_native(widget: Ptr) -> Ptr;
    fn gtk_widget_set_halign(widget: Ptr, align: c_int);
    fn gtk_widget_compute_point(widget: Ptr, target: Ptr, point: *const GraphenePoint, out: *mut GraphenePoint) -> c_int;
    fn gtk_native_get_surface_transform(native: Ptr, x: *mut c_double, y: *mut c_double);
    fn gtk_popover_menu_new_from_model_full(model: Ptr, flags: c_int) -> Ptr;
    fn gtk_popover_set_has_arrow(popover: Ptr, arrow: c_int);
    fn gtk_popover_set_pointing_to(popover: Ptr, rectangle: *const GdkRectangle);
    fn gtk_popover_popup(popover: Ptr);
}

pub(crate) fn cstring(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

pub(crate) fn borrowed(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

pub(crate) fn owned(text: *mut c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let value = borrowed(text);
    unsafe { g_free(text.cast()) };
    Some(value)
}

pub(crate) fn take_error(error: *mut GError) -> String {
    if error.is_null() {
        return "unknown error".to_string();
    }
    let message = borrowed(unsafe { (*error).message });
    unsafe { g_error_free(error) };
    message
}

pub(crate) fn error_matches(error: *const GError, domain: u32, code: c_int) -> bool {
    !error.is_null() && unsafe { (*error).domain == domain && (*error).code == code }
}

pub(crate) fn gbool(value: bool) -> c_int {
    if value { TRUE } else { FALSE }
}

pub(crate) fn connect(instance: Ptr, signal: &CStr, handler: Ptr, data: Ptr) -> c_ulong {
    unsafe { g_signal_connect_data(instance, signal.as_ptr(), handler, data, std::ptr::null_mut(), 0) }
}

pub(crate) fn disconnect_data(instance: Ptr, data: Ptr) {
    const MATCH_DATA: c_int = 16;
    unsafe {
        g_signal_handlers_disconnect_matched(instance, MATCH_DATA, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), data);
    }
}

pub(crate) fn bytes_vec(bytes: Ptr) -> Vec<u8> {
    if bytes.is_null() {
        return Vec::new();
    }
    let mut size = 0usize;
    let data = unsafe { g_bytes_get_data(bytes, &mut size) };
    if data.is_null() || size == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec()
}

pub(crate) fn instance_is(instance: Ptr, kind: GType) -> bool {
    !instance.is_null() && unsafe { g_type_check_instance_is_a(instance, kind) } != FALSE
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct GraphenePoint {
    pub x: f32,
    pub y: f32,
}
