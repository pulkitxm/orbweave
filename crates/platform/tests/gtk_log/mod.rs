use std::ffi::{CStr, c_char, c_int, c_void};

type Ptr = *mut c_void;
type Writer = unsafe extern "C" fn(c_int, *const LogField, usize, Ptr) -> c_int;

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
}

#[repr(C)]
struct LogField {
    key: *const c_char,
    value: *const c_void,
    length: isize,
}

const RTLD_NOW: c_int = 2;
const CRITICAL_LEVEL: c_int = 1 << 3;
const FAULTS_OF_GTK: [&str; 2] = [
    "gdk_seat_get_keyboard: assertion 'GDK_IS_SEAT (seat)' failed",
    "gtk_box_remove: assertion 'gtk_widget_get_parent (child) == (GtkWidget *)box' failed",
];

fn glib(name: &CStr) -> Ptr {
    let found = unsafe { dlsym(dlopen(c"libglib-2.0.so.0".as_ptr(), RTLD_NOW), name.as_ptr()) };
    assert!(!found.is_null(), "GLib has no symbol {name:?}");
    found
}

fn field(fields: &[LogField], key: &CStr) -> String {
    let found = fields.iter().find(|field| unsafe { CStr::from_ptr(field.key) } == key);
    found.map_or_else(String::new, |field| unsafe { CStr::from_ptr(field.value.cast()) }.to_string_lossy().into_owned())
}

unsafe extern "C" fn write_log(level: c_int, fields: *const LogField, count: usize, data: Ptr) -> c_int {
    let named = unsafe { std::slice::from_raw_parts(fields, count) };
    let message = field(named, c"MESSAGE");
    if level & CRITICAL_LEVEL != 0 && !FAULTS_OF_GTK.contains(&message.as_str()) {
        eprintln!("FAIL: {}-CRITICAL: {message}", field(named, c"GLIB_DOMAIN"));
        std::process::exit(3);
    }
    unsafe { std::mem::transmute::<Ptr, Writer>(glib(c"g_log_writer_default"))(level, fields, count, data) }
}

pub fn fail_on_criticals() {
    type Install = unsafe extern "C" fn(Writer, Ptr, Ptr);
    unsafe { std::mem::transmute::<Ptr, Install>(glib(c"g_log_set_writer_func"))(write_log, std::ptr::null_mut(), std::ptr::null_mut()) };
}
