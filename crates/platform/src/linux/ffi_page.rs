use std::ffi::{CStr, c_char, c_double, c_int, c_uint};
use std::sync::OnceLock;

use super::ffi::{AsyncReady, GError, Ptr};

const RTLD_NOW: c_int = 2;
const LIBRARIES: [&CStr; 2] = [c"libwebkitgtk-6.0.so.4", c"libwebkitgtk-6.0.so"];

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
}

fn find(name: &CStr) -> Option<Ptr> {
    let library = LIBRARIES.iter().map(|library| unsafe { dlopen(library.as_ptr(), RTLD_NOW) }).find(|handle| !handle.is_null())?;
    let pointer = unsafe { dlsym(library, name.as_ptr()) };
    (!pointer.is_null()).then_some(pointer)
}

pub(crate) fn has_file_dialog() -> bool {
    find(c"gtk_file_dialog_new").is_some()
}

fn symbol(name: &CStr) -> Ptr {
    find(name).unwrap_or_else(|| {
        eprintln!("orbweave-platform: the installed GTK or WebKitGTK has no symbol {}", name.to_string_lossy());
        std::process::abort()
    })
}

macro_rules! api {
    ($(fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $(-> $ret:ty)?;)*) => {
        $(
            #[allow(clippy::too_many_arguments)]
            pub(crate) unsafe fn $name($($arg: $kind),*) $(-> $ret)? {
                type Function = unsafe extern "C" fn($($kind),*) $(-> $ret)?;
                static FUNCTION: OnceLock<Function> = OnceLock::new();
                const NAME: &CStr = match CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes()) {
                    Ok(name) => name,
                    Err(_) => panic!(),
                };
                let function = FUNCTION.get_or_init(|| unsafe { std::mem::transmute::<Ptr, Function>(symbol(NAME)) });
                unsafe { function($($arg),*) }
            }
        )*
    };
}

api! {
    fn g_cancellable_new() -> Ptr;
    fn g_cancellable_cancel(cancellable: Ptr);
    fn g_file_get_path(file: Ptr) -> *mut c_char;
    fn g_list_model_get_n_items(list: Ptr) -> c_uint;
    fn g_list_model_get_item(list: Ptr, index: c_uint) -> Ptr;
    fn g_type_name_from_instance(instance: Ptr) -> *const c_char;
    fn gtk_window_get_toplevels() -> Ptr;
    fn g_input_stream_read(stream: Ptr, buffer: *mut u8, count: usize, cancellable: Ptr, error: *mut *mut GError) -> isize;

    fn gtk_widget_add_tick_callback(widget: Ptr, tick: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int, data: Ptr, free: unsafe extern "C" fn(Ptr)) -> c_uint;
    fn gtk_widget_paintable_new(widget: Ptr) -> Ptr;
    fn gdk_paintable_snapshot(paintable: Ptr, snapshot: Ptr, width: c_double, height: c_double);
    fn gtk_snapshot_new() -> Ptr;
    fn gtk_snapshot_free_to_node(snapshot: Ptr) -> Ptr;
    fn gsk_render_node_get_node_type(node: Ptr) -> c_int;
    fn gsk_render_node_get_bounds(node: Ptr, bounds: *mut f32);
    fn gsk_render_node_draw(node: Ptr, context: Ptr);
    fn cairo_image_surface_create_for_data(data: *mut u8, format: c_int, width: c_int, height: c_int, stride: c_int) -> Ptr;
    fn cairo_surface_flush(surface: Ptr);
    fn cairo_surface_destroy(surface: Ptr);
    fn cairo_create(surface: Ptr) -> Ptr;
    fn cairo_destroy(context: Ptr);
    fn cairo_translate(context: Ptr, x: c_double, y: c_double);
    fn gsk_render_node_unref(node: Ptr);
    fn gsk_container_node_get_n_children(node: Ptr) -> c_uint;
    fn gsk_container_node_get_child(node: Ptr, index: c_uint) -> Ptr;
    fn gsk_transform_node_get_child(node: Ptr) -> Ptr;
    fn gsk_opacity_node_get_child(node: Ptr) -> Ptr;
    fn gsk_clip_node_get_child(node: Ptr) -> Ptr;
    fn gsk_rounded_clip_node_get_child(node: Ptr) -> Ptr;
    fn gsk_debug_node_get_child(node: Ptr) -> Ptr;

    fn gdk_pixbuf_new_from_stream(stream: Ptr, cancellable: Ptr, error: *mut *mut GError) -> Ptr;
    fn gdk_pixbuf_new_from_bytes(
        bytes: Ptr,
        colorspace: c_int,
        has_alpha: c_int,
        bits: c_int,
        width: c_int,
        height: c_int,
        stride: c_int,
    ) -> Ptr;
    fn gdk_pixbuf_get_width(pixbuf: Ptr) -> c_int;
    fn gdk_pixbuf_get_height(pixbuf: Ptr) -> c_int;
    fn gdk_pixbuf_get_rowstride(pixbuf: Ptr) -> c_int;
    fn gdk_pixbuf_read_pixels(pixbuf: Ptr) -> *const u8;
    fn gdk_pixbuf_add_alpha(pixbuf: Ptr, substitute: c_int, red: u8, green: u8, blue: u8) -> Ptr;
    fn gdk_pixbuf_scale_simple(pixbuf: Ptr, width: c_int, height: c_int, interpolation: c_int) -> Ptr;
    fn gdk_pixbuf_save_to_bufferv(
        pixbuf: Ptr,
        buffer: *mut *mut c_char,
        size: *mut usize,
        kind: *const c_char,
        keys: *const *const c_char,
        values: *const *const c_char,
        error: *mut *mut GError,
    ) -> c_int;

    fn gtk_file_dialog_new() -> Ptr;
    fn gtk_file_dialog_open(dialog: Ptr, parent: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn gtk_file_dialog_open_finish(dialog: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn gtk_file_dialog_open_multiple(dialog: Ptr, parent: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn gtk_file_dialog_open_multiple_finish(dialog: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn gtk_file_dialog_set_initial_folder(dialog: Ptr, folder: Ptr);
    fn gtk_file_dialog_set_initial_name(dialog: Ptr, name: *const c_char);
    fn gtk_file_dialog_save(dialog: Ptr, parent: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn gtk_file_dialog_save_finish(dialog: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn gtk_file_dialog_select_folder(dialog: Ptr, parent: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn gtk_file_dialog_select_folder_finish(dialog: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn gtk_file_dialog_set_filters(dialog: Ptr, filters: Ptr);
    fn gtk_file_filter_get_type() -> usize;
    fn gtk_file_filter_new() -> Ptr;
    fn gtk_file_filter_set_name(filter: Ptr, name: *const c_char);
    fn gtk_file_filter_add_suffix(filter: Ptr, suffix: *const c_char);
    fn g_list_store_new(kind: usize) -> Ptr;
    fn g_list_store_append(store: Ptr, item: Ptr);
    fn gtk_dialog_error_quark() -> u32;
    fn gtk_dialog_response(dialog: Ptr, response: c_int);
    fn gtk_print_unix_dialog_new(title: *const c_char, parent: Ptr) -> Ptr;
    fn gtk_print_unix_dialog_set_manual_capabilities(dialog: Ptr, capabilities: c_int);
    fn gtk_print_unix_dialog_set_embed_page_setup(dialog: Ptr, embed: c_int);
    fn gtk_print_unix_dialog_get_settings(dialog: Ptr) -> Ptr;
    fn gtk_print_unix_dialog_get_page_setup(dialog: Ptr) -> Ptr;
    fn gtk_paper_size_new_custom(name: *const c_char, title: *const c_char, width: c_double, height: c_double, unit: c_int) -> Ptr;
    fn gtk_paper_size_free(size: Ptr);
    fn gtk_page_setup_new() -> Ptr;
    fn gtk_page_setup_set_paper_size(setup: Ptr, size: Ptr);
    fn gtk_page_setup_set_top_margin(setup: Ptr, margin: c_double, unit: c_int);
    fn gtk_page_setup_set_right_margin(setup: Ptr, margin: c_double, unit: c_int);
    fn gtk_page_setup_set_bottom_margin(setup: Ptr, margin: c_double, unit: c_int);
    fn gtk_page_setup_set_left_margin(setup: Ptr, margin: c_double, unit: c_int);

    fn webkit_print_operation_set_page_setup(operation: Ptr, setup: Ptr);
    fn webkit_web_view_get_settings(view: Ptr) -> Ptr;
    fn webkit_settings_set_print_backgrounds(settings: Ptr, enabled: c_int);
    fn webkit_web_view_reload_bypass_cache(view: Ptr);
    fn webkit_web_view_download_uri(view: Ptr, uri: *const c_char) -> Ptr;
    fn webkit_web_view_load_request(view: Ptr, request: Ptr);
    fn webkit_uri_request_new(uri: *const c_char) -> Ptr;
    fn webkit_uri_request_get_http_headers(request: Ptr) -> Ptr;
    fn soup_message_headers_replace(headers: Ptr, name: *const c_char, value: *const c_char);
    fn webkit_web_view_save(view: Ptr, mode: c_int, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_web_view_save_finish(view: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn webkit_web_context_set_web_process_extensions_directory(context: Ptr, directory: *const c_char);
    fn webkit_web_context_set_web_process_extensions_initialization_user_data(context: Ptr, data: Ptr);
    fn webkit_web_context_send_message_to_all_extensions(context: Ptr, message: Ptr);
    fn webkit_user_message_new(name: *const c_char, parameters: Ptr) -> Ptr;
    fn webkit_user_message_get_fd_list(message: Ptr) -> Ptr;
    fn webkit_web_view_send_message_to_page(view: Ptr, message: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_web_view_send_message_to_page_finish(view: Ptr, result: Ptr, error: *mut *mut GError) -> Ptr;
    fn g_unix_fd_list_get(list: Ptr, index: c_int, error: *mut *mut GError) -> c_int;
    fn webkit_web_view_get_inspector(view: Ptr) -> Ptr;
    fn webkit_web_inspector_show(inspector: Ptr);
    fn webkit_authentication_request_get_host(request: Ptr) -> *const c_char;
    fn webkit_authentication_request_get_port(request: Ptr) -> c_uint;
    fn webkit_authentication_request_get_realm(request: Ptr) -> *const c_char;
    fn webkit_authentication_request_get_scheme(request: Ptr) -> c_int;
    fn webkit_authentication_request_get_security_origin(request: Ptr) -> Ptr;
    fn webkit_authentication_request_is_for_proxy(request: Ptr) -> c_int;
    fn webkit_authentication_request_is_retry(request: Ptr) -> c_int;
    fn webkit_authentication_request_authenticate(request: Ptr, credential: Ptr);
    fn webkit_security_origin_get_protocol(origin: Ptr) -> *const c_char;
    fn webkit_security_origin_unref(origin: Ptr);
    fn webkit_credential_new(user: *const c_char, password: *const c_char, persistence: c_int) -> Ptr;
    fn webkit_credential_free(credential: Ptr);
}
