use std::ffi::{CStr, c_char, c_double, c_int, c_uint};
use std::sync::OnceLock;

use super::super::ffi::{GError, GValue, Ptr};

const RTLD_NOW: c_int = 2;

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
    pub(crate) fn kill(pid: c_int, signal: c_int) -> c_int;
    pub(crate) fn prctl(option: c_int, ...) -> c_int;
    pub(crate) fn signal(signal: c_int, handler: unsafe extern "C" fn(c_int)) -> Ptr;
}

pub(crate) const SIGNAL_KILL: c_int = 9;
pub(crate) const SIGNAL_TERMINATE: c_int = 15;
pub(crate) const PR_SET_PDEATHSIG: c_int = 1;

fn symbol(library: &CStr, name: &'static str) -> Result<Ptr, String> {
    let handle = unsafe { dlopen(library.as_ptr(), RTLD_NOW) };
    let pointer = if handle.is_null() { handle } else { unsafe { dlsym(handle, name.as_ptr().cast()) } };
    if pointer.is_null() {
        return Err(format!("{} has no usable {}", library.to_string_lossy(), name.trim_end_matches('\0')));
    }
    Ok(pointer)
}

macro_rules! library {
    ($module:ident, $soname:literal, { $(fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $(-> $ret:ty)?;)* }) => {
        pub(crate) mod $module {
            use super::*;

            struct Api {
                $($name: unsafe extern "C" fn($($kind),*) $(-> $ret)?,)*
            }

            static API: OnceLock<Api> = OnceLock::new();

            pub(crate) fn load() -> Result<(), String> {
                if API.get().is_none() {
                    let api = Api {
                        $($name: unsafe {
                            std::mem::transmute::<Ptr, unsafe extern "C" fn($($kind),*) $(-> $ret)?>(
                                symbol($soname, concat!(stringify!($name), "\0"))?,
                            )
                        },)*
                    };
                    let _ = API.set(api);
                }
                Ok(())
            }

            fn api() -> &'static Api {
                API.get().unwrap_or_else(|| {
                    eprintln!("orbweave-platform: a recording library was used before it was loaded");
                    std::process::abort()
                })
            }

            $(
                #[allow(clippy::too_many_arguments)]
                pub(crate) unsafe fn $name($($arg: $kind),*) $(-> $ret)? {
                    unsafe { (api().$name)($($arg),*) }
                }
            )*
        }
    };
}

pub(crate) const STATE_NULL: c_int = 1;
pub(crate) const STATE_PLAYING: c_int = 4;
pub(crate) const STATE_CHANGE_FAILURE: c_int = 0;
pub(crate) const FLOW_OK: c_int = 0;
pub(crate) const MESSAGE_EOS: c_int = 1;
pub(crate) const MESSAGE_ERROR: c_int = 1 << 1;
pub(crate) const G_TYPE_STRING: usize = 16 << 2;

#[repr(C)]
struct MiniObject {
    kind: usize,
    refcount: c_int,
    lockstate: c_int,
    flags: c_uint,
    copy: Ptr,
    dispose: Ptr,
    free: Ptr,
    private_count: c_uint,
    private_data: Ptr,
}

#[repr(C)]
pub(crate) struct GstBuffer {
    object: MiniObject,
    pool: Ptr,
    pub pts: u64,
    pub dts: u64,
    pub duration: u64,
}

#[repr(C)]
pub(crate) struct GstMessage {
    object: MiniObject,
    pub kind: c_int,
}

library!(gst, c"libgstapp-1.0.so.0", {
    fn gst_init_check(argc: *mut c_int, argv: Ptr, error: *mut *mut GError) -> c_int;
    fn gst_registry_fork_set_enabled(enabled: c_int);
    fn gst_update_registry() -> c_int;
    fn gst_parse_launch(description: *const c_char, error: *mut *mut GError) -> Ptr;
    fn gst_bin_get_by_name(bin: Ptr, name: *const c_char) -> Ptr;
    fn gst_element_get_bus(element: Ptr) -> Ptr;
    fn gst_element_set_state(element: Ptr, state: c_int) -> c_int;
    fn gst_object_unref(object: Ptr);
    fn gst_mini_object_unref(object: Ptr);
    fn gst_bus_timed_pop_filtered(bus: Ptr, timeout: u64, kinds: c_int) -> *mut GstMessage;
    fn gst_message_parse_error(message: *mut GstMessage, error: *mut *mut GError, debug: *mut *mut c_char);
    fn gst_buffer_new_allocate(allocator: Ptr, size: usize, parameters: Ptr) -> *mut GstBuffer;
    fn gst_buffer_fill(buffer: *mut GstBuffer, offset: usize, data: *const u8, size: usize) -> usize;
    fn gst_app_src_push_buffer(source: Ptr, buffer: *mut GstBuffer) -> c_int;
    fn gst_app_src_end_of_stream(source: Ptr) -> c_int;
    fn gst_app_src_get_current_level_bytes(source: Ptr) -> u64;
    fn g_free(memory: Ptr);
    fn g_error_free(error: *mut GError);
    fn g_value_init(value: *mut GValue, kind: usize) -> *mut GValue;
    fn g_value_unset(value: *mut GValue);
    fn g_value_set_string(value: *mut GValue, text: *const c_char);
    fn g_object_set_property(object: Ptr, name: *const c_char, value: *const GValue);
});

#[cfg(test)]
library!(gst_probe, c"libgstapp-1.0.so.0", {
    fn gst_element_query_duration(element: Ptr, format: c_int, duration: *mut i64) -> c_int;
    fn gst_util_set_object_arg(object: Ptr, name: *const c_char, value: *const c_char);
});

pub(crate) const FORMAT_ARGB32: c_int = 0;
pub(crate) const EXTEND_PAD: c_int = 3;
pub(crate) const LINE_JOIN_ROUND: c_int = 1;
pub(crate) const STATUS_SUCCESS: c_int = 0;
pub(crate) const PANGO_SCALE: f64 = 1024.0;
pub(crate) const PANGO_WEIGHT_SEMIBOLD: c_int = 600;

library!(canvas, c"libgtk-4.so.1", {
    fn cairo_image_surface_create_for_data(data: *mut u8, format: c_int, width: c_int, height: c_int, stride: c_int) -> Ptr;
    fn cairo_surface_flush(surface: Ptr);
    fn cairo_surface_destroy(surface: Ptr);
    fn cairo_create(surface: Ptr) -> Ptr;
    fn cairo_destroy(context: Ptr);
    fn cairo_status(context: Ptr) -> c_int;
    fn cairo_save(context: Ptr);
    fn cairo_restore(context: Ptr);
    fn cairo_translate(context: Ptr, x: c_double, y: c_double);
    fn cairo_scale(context: Ptr, x: c_double, y: c_double);
    fn cairo_set_source_rgba(context: Ptr, red: c_double, green: c_double, blue: c_double, alpha: c_double);
    fn cairo_set_source_surface(context: Ptr, surface: Ptr, x: c_double, y: c_double);
    fn cairo_get_source(context: Ptr) -> Ptr;
    fn cairo_pattern_set_extend(pattern: Ptr, extend: c_int);
    fn cairo_set_line_width(context: Ptr, width: c_double);
    fn cairo_set_line_join(context: Ptr, join: c_int);
    fn cairo_new_path(context: Ptr);
    fn cairo_new_sub_path(context: Ptr);
    fn cairo_move_to(context: Ptr, x: c_double, y: c_double);
    fn cairo_line_to(context: Ptr, x: c_double, y: c_double);
    fn cairo_arc(context: Ptr, x: c_double, y: c_double, radius: c_double, start: c_double, end: c_double);
    fn cairo_rectangle(context: Ptr, x: c_double, y: c_double, width: c_double, height: c_double);
    fn cairo_close_path(context: Ptr);
    fn cairo_fill(context: Ptr);
    fn cairo_fill_preserve(context: Ptr);
    fn cairo_stroke(context: Ptr);
    fn pango_cairo_create_layout(context: Ptr) -> Ptr;
    fn pango_cairo_show_layout_line(context: Ptr, line: Ptr);
    fn pango_layout_set_text(layout: Ptr, text: *const c_char, length: c_int);
    fn pango_layout_set_single_paragraph_mode(layout: Ptr, single: c_int);
    fn pango_layout_set_font_description(layout: Ptr, description: Ptr);
    fn pango_layout_get_size(layout: Ptr, width: *mut c_int, height: *mut c_int);
    fn pango_layout_get_baseline(layout: Ptr) -> c_int;
    fn pango_layout_get_line_readonly(layout: Ptr, line: c_int) -> Ptr;
    fn pango_font_description_new() -> Ptr;
    fn pango_font_description_free(description: Ptr);
    fn pango_font_description_set_family(description: Ptr, family: *const c_char);
    fn pango_font_description_set_weight(description: Ptr, weight: c_int);
    fn pango_font_description_set_absolute_size(description: Ptr, size: c_double);
    fn gdk_pixbuf_new_from_data(
        data: *const u8,
        colorspace: c_int,
        alpha: c_int,
        bits: c_int,
        width: c_int,
        height: c_int,
        stride: c_int,
        destroy: Ptr,
        destroy_data: Ptr,
    ) -> Ptr;
    fn gdk_pixbuf_save_to_bufferv(
        pixbuf: Ptr,
        buffer: *mut *mut u8,
        size: *mut usize,
        kind: *const c_char,
        keys: *const *const c_char,
        values: *const *const c_char,
        error: *mut *mut GError,
    ) -> c_int;
});
