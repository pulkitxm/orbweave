use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::time::Duration;

use super::dispatch::Pending;
use super::ffi::{
    FALSE, GError, Ptr, TRUE, borrowed, bytes_vec, connect, cstring, g_bytes_new, g_bytes_unref, g_file_get_uri, g_file_new_for_path,
    g_object_unref, gdk_memory_texture_new, gdk_texture_download, gdk_texture_get_height, gdk_texture_get_width,
    gdk_texture_save_to_png_bytes, gtk_enumerate_printers, gtk_print_settings_new, gtk_print_settings_set, gtk_printer_accepts_pdf,
    gtk_printer_get_name, gtk_printer_is_virtual, gtk_widget_get_width, owned, take_error, webkit_find_controller_search,
    webkit_find_controller_search_next, webkit_find_controller_search_previous, webkit_print_operation_new, webkit_print_operation_print,
    webkit_print_operation_set_print_settings, webkit_web_view_get_snapshot, webkit_web_view_get_snapshot_finish,
};
use super::navigation::error_text;
use super::private::private_dir;
use super::record::on_main;
use super::registry::{self, FindStep, id_from};
use crate::types::{Image, Rect, Reply, WebViewId};
use orbweave_sys::random::random_token;

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);
const PRINT_TIMEOUT: Duration = Duration::from_secs(60);
const REGION_VISIBLE: c_int = 0;
const OPTIONS_NONE: c_int = 0;
const FORMAT_B8G8R8A8_PREMULTIPLIED: c_int = 0;
const FIND_CASE_INSENSITIVE: u32 = 1;
const FIND_BACKWARDS: u32 = 1 << 3;
const FIND_WRAP_AROUND: u32 = 1 << 4;
const FIND_MAX_MATCHES: u32 = 1000;

thread_local! {
    static PRINTER: RefCell<Option<String>> = const { RefCell::new(None) };
}

type TextureJob = Box<dyn FnOnce(Result<Ptr, String>)>;

pub(crate) fn crop_area(rect: Rect, scale: f64, width: c_int, height: c_int) -> Option<(usize, usize, usize, usize)> {
    let left = (rect.x * scale).round().max(0.0);
    let top = (rect.y * scale).round().max(0.0);
    let right = ((rect.x + rect.width) * scale).round().min(f64::from(width));
    let bottom = ((rect.y + rect.height) * scale).round().min(f64::from(height));
    if right <= left || bottom <= top {
        return None;
    }
    Some((left as usize, top as usize, (right - left) as usize, (bottom - top) as usize))
}

fn png_from_texture(texture: Ptr) -> Result<Image, String> {
    let bytes = unsafe { gdk_texture_save_to_png_bytes(texture) };
    let png = bytes_vec(bytes);
    if !bytes.is_null() {
        unsafe { g_bytes_unref(bytes) };
    }
    if png.is_empty() {
        return Err("snapshot could not be encoded as PNG".to_string());
    }
    let width = u32::try_from(unsafe { gdk_texture_get_width(texture) }).unwrap_or(0);
    let height = u32::try_from(unsafe { gdk_texture_get_height(texture) }).unwrap_or(0);
    Ok(Image { width, height, png })
}

fn cropped(texture: Ptr, rect: Rect, view_width: c_int) -> Result<Image, String> {
    let (width, height) = unsafe { (gdk_texture_get_width(texture), gdk_texture_get_height(texture)) };
    let scale = if view_width > 0 { f64::from(width) / f64::from(view_width) } else { 1.0 };
    let (left, top, crop_width, crop_height) =
        crop_area(rect, scale, width, height).ok_or_else(|| "snapshot rectangle is outside the view".to_string())?;
    let stride = usize::try_from(width).unwrap_or(0) * 4;
    let mut pixels = vec![0u8; stride * usize::try_from(height).unwrap_or(0)];
    unsafe { gdk_texture_download(texture, pixels.as_mut_ptr(), stride) };
    let row = crop_width * 4;
    let mut out = Vec::with_capacity(row * crop_height);
    for line in top..top + crop_height {
        let start = line * stride + left * 4;
        out.extend_from_slice(&pixels[start..start + row]);
    }
    let bytes = unsafe { g_bytes_new(out.as_ptr().cast(), out.len()) };
    let width = c_int::try_from(crop_width).unwrap_or(0);
    let height = c_int::try_from(crop_height).unwrap_or(0);
    let piece = unsafe { gdk_memory_texture_new(width, height, FORMAT_B8G8R8A8_PREMULTIPLIED, bytes, row) };
    unsafe { g_bytes_unref(bytes) };
    let image = png_from_texture(piece);
    unsafe { g_object_unref(piece) };
    image
}

unsafe extern "C" fn on_snapshot(source: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<TextureJob>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let texture = unsafe { webkit_web_view_get_snapshot_finish(source, result, &mut error) };
    job(if texture.is_null() { Err(take_error(error)) } else { Ok(texture) });
}

pub(crate) fn snapshot_texture(view: Ptr, job: impl FnOnce(Result<Ptr, String>) + 'static) {
    let job: TextureJob = Box::new(job);
    let data = Box::into_raw(Box::new(job)).cast();
    let null = std::ptr::null_mut();
    unsafe { webkit_web_view_get_snapshot(view, REGION_VISIBLE, OPTIONS_NONE, null, Some(on_snapshot), data) };
}

pub(crate) fn snapshot(view: Ptr, rect: Option<Rect>, reply: Reply<Image>) {
    let view_width = unsafe { gtk_widget_get_width(view) };
    let pending = Pending::new(reply, CAPTURE_TIMEOUT);
    snapshot_texture(view, move |texture| {
        pending.settle(texture.and_then(|texture| {
            let image = match rect {
                Some(rect) => cropped(texture, rect, view_width),
                None => png_from_texture(texture),
            };
            unsafe { g_object_unref(texture) };
            image
        }));
    });
}

struct PrintJob {
    pending: Pending<Vec<u8>>,
    path: PathBuf,
    settings: Ptr,
    error: Option<String>,
}

unsafe extern "C" fn on_printer(printer: Ptr, data: Ptr) -> c_int {
    let found = unsafe { &mut *data.cast::<Option<String>>() };
    let usable = unsafe { gtk_printer_is_virtual(printer) != FALSE && gtk_printer_accepts_pdf(printer) != FALSE };
    if usable {
        *found = Some(borrowed(unsafe { gtk_printer_get_name(printer) }));
        return TRUE;
    }
    FALSE
}

pub(crate) fn file_printer() -> Option<String> {
    if let Some(name) = PRINTER.with_borrow(Clone::clone) {
        return Some(name);
    }
    let mut found: Option<String> = None;
    let data = (&raw mut found).cast();
    unsafe { gtk_enumerate_printers(on_printer, data, std::ptr::null_mut(), TRUE) };
    PRINTER.set(found.clone());
    found
}

fn file_uri(path: &std::path::Path) -> Option<String> {
    let path = cstring(&path.to_string_lossy());
    let file = unsafe { g_file_new_for_path(path.as_ptr()) };
    let uri = owned(unsafe { g_file_get_uri(file) });
    unsafe { g_object_unref(file) };
    uri
}

unsafe extern "C" fn on_print_failed(_operation: Ptr, error: *mut GError, data: Ptr) {
    let job = unsafe { &mut *data.cast::<PrintJob>() };
    job.error.get_or_insert_with(|| error_text(error));
}

unsafe extern "C" fn on_print_finished(operation: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<PrintJob>()) };
    unsafe {
        g_object_unref(job.settings);
        g_object_unref(operation);
    }
    let PrintJob { pending, path, error, .. } = *job;
    let answer = on_main(move |result| pending.settle(result));
    std::thread::spawn(move || {
        let outcome = match error {
            Some(error) => Err(error),
            None => std::fs::read(&path).map_err(|error| format!("PDF export produced no file: {error}")),
        };
        let _ = std::fs::remove_file(&path);
        answer(outcome);
    });
}

pub(crate) const NOT_PRINTABLE: &str = "the page has not loaded; wait for it or reload it";

pub(crate) fn print_dir() -> PathBuf {
    orbweave_sys::paths::data_dir().join("print")
}

fn print_path() -> Result<PathBuf, String> {
    let dir = print_dir();
    private_dir(&dir).map_err(|error| format!("could not prepare the PDF folder: {error}"))?;
    Ok(dir.join(format!("{}.pdf", random_token())))
}

pub(crate) fn pdf(view: Ptr, reply: Reply<Vec<u8>>) {
    let pending = Pending::new(reply, PRINT_TIMEOUT);
    if !registry::is_printable(view) {
        pending.settle(Err(NOT_PRINTABLE.to_string()));
        return;
    }
    let Some(printer) = file_printer() else {
        pending.settle(Err("no print-to-file backend is installed for GTK".to_string()));
        return;
    };
    let path = match print_path() {
        Ok(path) => path,
        Err(error) => {
            pending.settle(Err(error));
            return;
        }
    };
    let Some(uri) = file_uri(&path) else {
        pending.settle(Err("could not build a file URI for the PDF".to_string()));
        return;
    };
    let settings = unsafe { gtk_print_settings_new() };
    for (key, value) in [("printer", printer.as_str()), ("output-file-format", "pdf"), ("output-uri", uri.as_str())] {
        let (key, value) = (cstring(key), cstring(value));
        unsafe { gtk_print_settings_set(settings, key.as_ptr(), value.as_ptr()) };
    }
    let operation = unsafe { webkit_print_operation_new(view) };
    unsafe { webkit_print_operation_set_print_settings(operation, settings) };
    let job = Box::new(PrintJob { pending, path, settings, error: None });
    let data: Ptr = Box::into_raw(job).cast();
    connect(operation, c"failed", on_print_failed as Ptr, data);
    connect(operation, c"finished", on_print_finished as Ptr, data);
    unsafe { webkit_print_operation_print(operation) };
}

unsafe extern "C" fn on_found(_controller: Ptr, _count: u32, data: Ptr) {
    registry::settle_find(id_from(data), true);
}

unsafe extern "C" fn on_not_found(_controller: Ptr, data: Ptr) {
    registry::settle_find(id_from(data), false);
}

pub(crate) fn connect_find(controller: Ptr, data: Ptr) {
    connect(controller, c"found-text", on_found as Ptr, data);
    connect(controller, c"failed-to-find-text", on_not_found as Ptr, data);
}

pub(crate) fn find(id: WebViewId, controller: Ptr, text: &str, backwards: bool, reply: Reply<bool>) {
    let pending = Pending::new(reply, CAPTURE_TIMEOUT);
    if text.is_empty() {
        pending.settle(Ok(false));
        return;
    }
    let Some(step) = registry::queue_find(id, pending, text, backwards) else {
        return;
    };
    let mut options = FIND_CASE_INSENSITIVE | FIND_WRAP_AROUND;
    if backwards {
        options |= FIND_BACKWARDS;
    }
    let search = cstring(text);
    unsafe {
        match step {
            FindStep::Search => webkit_find_controller_search(controller, search.as_ptr(), options, FIND_MAX_MATCHES),
            FindStep::Next => webkit_find_controller_search_next(controller),
            FindStep::Previous => webkit_find_controller_search_previous(controller),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printed_pdfs_stay_in_the_private_data_folder() {
        assert!(print_dir().starts_with(orbweave_sys::paths::data_dir()));
    }

    #[test]
    fn crop_scales_and_clamps_to_the_texture() {
        assert_eq!(crop_area(Rect::new(10.0, 20.0, 100.0, 50.0), 2.0, 1600, 1200), Some((20, 40, 200, 100)));
        assert_eq!(crop_area(Rect::new(-10.0, -10.0, 30.0, 30.0), 1.0, 100, 100), Some((0, 0, 20, 20)));
        assert_eq!(crop_area(Rect::new(90.0, 90.0, 50.0, 50.0), 1.0, 100, 100), Some((90, 90, 10, 10)));
        assert_eq!(crop_area(Rect::new(200.0, 0.0, 10.0, 10.0), 1.0, 100, 100), None);
        assert_eq!(crop_area(Rect::new(0.0, 0.0, 0.0, 10.0), 1.0, 100, 100), None);
    }
}
