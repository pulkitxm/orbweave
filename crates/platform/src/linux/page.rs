use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::browse::windows_stay_hidden;
use super::capture::file_printer;
use super::desktop::file_uri;
use super::dispatch::{self, Pending};
use super::ffi::{
    FALSE, GError, Ptr, TRUE, borrowed, connect, cstring, g_bytes_new, g_bytes_unref, g_free, g_memory_input_stream_new_from_bytes,
    g_object_ref, g_object_unref, gbool, gtk_print_settings_new, gtk_print_settings_set, take_error, webkit_print_operation_new,
    webkit_print_operation_print, webkit_print_operation_set_print_settings, webkit_settings_set_enable_developer_extras,
};
use super::ffi_page::{
    g_input_stream_read, gdk_pixbuf_add_alpha, gdk_pixbuf_get_height, gdk_pixbuf_get_rowstride, gdk_pixbuf_get_width,
    gdk_pixbuf_new_from_bytes, gdk_pixbuf_new_from_stream, gdk_pixbuf_read_pixels, gdk_pixbuf_save_to_bufferv, gdk_pixbuf_scale_simple,
    gtk_page_setup_new, gtk_page_setup_set_bottom_margin, gtk_page_setup_set_left_margin, gtk_page_setup_set_paper_size,
    gtk_page_setup_set_right_margin, gtk_page_setup_set_top_margin, gtk_paper_size_free, gtk_paper_size_new_custom,
    soup_message_headers_replace, webkit_authentication_request_authenticate, webkit_authentication_request_get_host,
    webkit_authentication_request_get_port, webkit_authentication_request_get_realm, webkit_authentication_request_get_scheme,
    webkit_authentication_request_get_security_origin, webkit_authentication_request_is_for_proxy, webkit_authentication_request_is_retry,
    webkit_credential_free, webkit_credential_new, webkit_print_operation_set_page_setup, webkit_security_origin_get_protocol,
    webkit_security_origin_unref, webkit_settings_set_print_backgrounds, webkit_uri_request_get_http_headers, webkit_uri_request_new,
    webkit_web_inspector_show, webkit_web_view_get_inspector, webkit_web_view_get_settings, webkit_web_view_load_request,
    webkit_web_view_save, webkit_web_view_save_finish,
};
use super::filters;
use super::navigation::error_text;
use super::page_process;
use super::registry::{id_from, is_hosted};
use super::runtime;
use super::webview;
use crate::https_upgrade::upgrades;
use crate::launch::has_scheme;
use crate::slices::PageEvent;
use crate::slices::page::{AuthAnswer, AuthChallenge, ImageFormat, PageUsage, PrintOptions, Rgba};
use crate::types::{Event, Reply, UserScript, WebViewId};

const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(60);
const PRINT_TIMEOUT: Duration = Duration::from_secs(120);
const AUTH_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PIXELS: u64 = 120_000_000;
const COLORSPACE_RGB: c_int = 0;
const INTERPOLATE_BILINEAR: c_int = 2;
const SAVE_MODE_MHTML: c_int = 0;
const READ_CHUNK: usize = 64 * 1024;
const UNIT_POINTS: c_int = 1;
const PERSISTENCE_NONE: c_int = 0;

thread_local! {
    static CHALLENGES: RefCell<HashMap<u64, Ptr>> = RefCell::new(HashMap::new());
    static NEXT_CHALLENGE: Cell<u64> = const { Cell::new(0) };
}

fn auth_method(scheme: c_int) -> Option<&'static str> {
    match scheme {
        1 | 2 => Some("basic"),
        3 => Some("digest"),
        5 => Some("ntlm"),
        _ => None,
    }
}

fn settle_challenge(id: u64, finish: impl FnOnce(Ptr)) {
    if let Some(request) = CHALLENGES.with_borrow_mut(|pending| pending.remove(&id)) {
        finish(request);
        unsafe { g_object_unref(request) };
    }
}

fn continue_without_credential(request: Ptr) {
    unsafe { webkit_authentication_request_authenticate(request, std::ptr::null_mut()) };
}

fn origin_scheme(request: Ptr) -> String {
    unsafe {
        let origin = webkit_authentication_request_get_security_origin(request);
        if origin.is_null() {
            return String::new();
        }
        let scheme = borrowed(webkit_security_origin_get_protocol(origin));
        webkit_security_origin_unref(origin);
        scheme
    }
}

unsafe extern "C" fn on_authenticate(_view: Ptr, request: Ptr, data: Ptr) -> c_int {
    if !is_hosted(id_from(data)) {
        return FALSE;
    }
    let method = auth_method(unsafe { webkit_authentication_request_get_scheme(request) });
    let proxy = unsafe { webkit_authentication_request_is_for_proxy(request) } != FALSE;
    let Some(method) = method.filter(|_| !proxy) else {
        return FALSE;
    };
    let id = NEXT_CHALLENGE.get() + 1;
    NEXT_CHALLENGE.set(id);
    let challenge = AuthChallenge {
        id,
        webview: id_from(data),
        scheme: origin_scheme(request).to_ascii_lowercase(),
        host: borrowed(unsafe { webkit_authentication_request_get_host(request) }).to_ascii_lowercase(),
        port: u16::try_from(unsafe { webkit_authentication_request_get_port(request) }).unwrap_or(0),
        realm: borrowed(unsafe { webkit_authentication_request_get_realm(request) }),
        method: method.to_owned(),
        failures: u32::from(unsafe { webkit_authentication_request_is_retry(request) } != FALSE),
    };
    let held = unsafe { g_object_ref(request) };
    CHALLENGES.with_borrow_mut(|pending| pending.insert(id, held));
    dispatch::after(AUTH_TIMEOUT, move || settle_challenge(id, continue_without_credential));
    runtime::emit(Event::Page(PageEvent::HttpAuth(challenge)));
    TRUE
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"authenticate", on_authenticate as Ptr, data);
}

fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("image size {width}x{height} is out of range"));
    }
    Ok(())
}

fn scaled_size(width: u32, height: u32, target: Option<u32>) -> (u32, u32) {
    match target {
        Some(target) if target > 0 && target < width => {
            let scaled = (f64::from(height) * f64::from(target) / f64::from(width)).round().max(1.0);
            (target, scaled as u32)
        }
        _ => (width, height),
    }
}

struct Pixbuf(Ptr);

impl Drop for Pixbuf {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0) };
    }
}

impl Pixbuf {
    fn new(pointer: Ptr) -> Option<Self> {
        (!pointer.is_null()).then(|| Self(pointer))
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut error: *mut GError = std::ptr::null_mut();
        let pixbuf = unsafe {
            let bytes = g_bytes_new(bytes.as_ptr().cast(), bytes.len());
            let stream = g_memory_input_stream_new_from_bytes(bytes);
            g_bytes_unref(bytes);
            let pixbuf = gdk_pixbuf_new_from_stream(stream, std::ptr::null_mut(), &mut error);
            g_object_unref(stream);
            pixbuf
        };
        if !error.is_null() {
            take_error(error);
        }
        Self::new(pixbuf)
    }

    fn size(&self) -> (u32, u32) {
        let (width, height) = unsafe { (gdk_pixbuf_get_width(self.0), gdk_pixbuf_get_height(self.0)) };
        (u32::try_from(width).unwrap_or(0), u32::try_from(height).unwrap_or(0))
    }

    fn scaled(self, width: u32, height: u32) -> Option<Self> {
        if self.size() == (width, height) {
            return Some(self);
        }
        Self::new(unsafe { gdk_pixbuf_scale_simple(self.0, width as c_int, height as c_int, INTERPOLATE_BILINEAR) })
    }

    fn into_rgba(self) -> Option<Rgba> {
        let (width, height) = self.size();
        let opaque = Self::new(unsafe { gdk_pixbuf_add_alpha(self.0, FALSE, 0, 0, 0) })?;
        let stride = usize::try_from(unsafe { gdk_pixbuf_get_rowstride(opaque.0) }).ok()?;
        let data = unsafe { gdk_pixbuf_read_pixels(opaque.0) };
        if data.is_null() {
            return None;
        }
        let row = width as usize * 4;
        let mut pixels = Vec::with_capacity(row * height as usize);
        for line in 0..height as usize {
            pixels.extend_from_slice(unsafe { std::slice::from_raw_parts(data.add(line * stride), row) });
        }
        Some(Rgba { width, height, pixels })
    }
}

unsafe extern "C" fn on_archived(view: Ptr, result: Ptr, data: Ptr) {
    let pending = unsafe { Pending::<Vec<u8>>::from_raw(data) };
    let mut error: *mut GError = std::ptr::null_mut();
    let stream = unsafe { webkit_web_view_save_finish(view, result, &mut error) };
    if stream.is_null() {
        pending.settle(Err(take_error(error)));
        return;
    }
    let archive = read_stream(stream);
    unsafe { g_object_unref(stream) };
    pending.settle(archive.and_then(|bytes| if bytes.is_empty() { Err("the web archive is empty".to_string()) } else { Ok(bytes) }));
}

fn read_stream(stream: Ptr) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; READ_CHUNK];
    loop {
        let mut error: *mut GError = std::ptr::null_mut();
        let read = unsafe { g_input_stream_read(stream, chunk.as_mut_ptr(), chunk.len(), std::ptr::null_mut(), &mut error) };
        match usize::try_from(read) {
            Ok(0) => return Ok(bytes),
            Ok(read) => bytes.extend_from_slice(&chunk[..read]),
            Err(_) => return Err(take_error(error)),
        }
    }
}

struct PrintJob {
    pending: Pending<()>,
    path: PathBuf,
    settings: Ptr,
    error: Option<String>,
}

unsafe extern "C" fn on_print_failed(_operation: Ptr, error: *mut GError, data: Ptr) {
    let job = unsafe { &mut *data.cast::<PrintJob>() };
    job.error.get_or_insert_with(|| error_text(error));
}

unsafe extern "C" fn on_print_finished(operation: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<PrintJob>()) };
    unsafe {
        webkit_settings_set_print_backgrounds(job.settings, TRUE);
        g_object_unref(job.settings);
        g_object_unref(operation);
    }
    job.pending.settle(match job.error {
        Some(error) => Err(error),
        None if job.path.is_file() => Ok(()),
        None => Err("printing to PDF failed".to_string()),
    });
}

fn page_setup(options: &PrintOptions) -> Ptr {
    let name = cstring("orbweave");
    let [top, right, bottom, left] = options.margins;
    unsafe {
        let paper = gtk_paper_size_new_custom(name.as_ptr(), name.as_ptr(), options.paper_width, options.paper_height, UNIT_POINTS);
        let setup = gtk_page_setup_new();
        gtk_page_setup_set_paper_size(setup, paper);
        gtk_paper_size_free(paper);
        gtk_page_setup_set_top_margin(setup, top, UNIT_POINTS);
        gtk_page_setup_set_right_margin(setup, right, UNIT_POINTS);
        gtk_page_setup_set_bottom_margin(setup, bottom, UNIT_POINTS);
        gtk_page_setup_set_left_margin(setup, left, UNIT_POINTS);
        setup
    }
}

fn file_print_settings(printer: &str, uri: &str) -> Ptr {
    let settings = unsafe { gtk_print_settings_new() };
    for (key, value) in [("printer", printer), ("output-file-format", "pdf"), ("output-uri", uri)] {
        let (key, value) = (cstring(key), cstring(value));
        unsafe { gtk_print_settings_set(settings, key.as_ptr(), value.as_ptr()) };
    }
    settings
}

impl super::App {
    pub fn decode_image(&self, bytes: &[u8], width: Option<u32>) -> Result<Rgba, String> {
        let source = Pixbuf::decode(bytes).ok_or_else(|| "the image could not be decoded".to_string())?;
        let (source_width, source_height) = source.size();
        let (width, height) = scaled_size(source_width, source_height, width);
        check_size(width, height)?;
        source.scaled(width, height).and_then(Pixbuf::into_rgba).ok_or_else(|| "the image could not be drawn".to_string())
    }

    pub fn encode_image(&self, image: &Rgba, format: ImageFormat, quality: f64) -> Result<Vec<u8>, String> {
        let expected = image.width as usize * image.height as usize * 4;
        if image.pixels.len() != expected {
            return Err(format!("the pixel buffer holds {} bytes, expected {expected}", image.pixels.len()));
        }
        check_size(image.width, image.height)?;
        let (width, height) = (image.width as c_int, image.height as c_int);
        let pixbuf = unsafe {
            let bytes = g_bytes_new(image.pixels.as_ptr().cast(), image.pixels.len());
            let pixbuf = gdk_pixbuf_new_from_bytes(bytes, COLORSPACE_RGB, TRUE, 8, width, height, width * 4);
            g_bytes_unref(bytes);
            Pixbuf::new(pixbuf).ok_or_else(|| "the bitmap could not be allocated".to_string())?
        };
        let (kind, options): (_, Vec<(CString, CString)>) = match format {
            ImageFormat::Png => (c"png", Vec::new()),
            ImageFormat::Jpeg => {
                let percent = (quality.clamp(0.0, 1.0) * 100.0).round();
                (c"jpeg", vec![(cstring("quality"), cstring(&percent.to_string()))])
            }
        };
        let null = std::ptr::null::<c_char>();
        let keys: Vec<*const c_char> = options.iter().map(|(key, _)| key.as_ptr()).chain([null]).collect();
        let values: Vec<*const c_char> = options.iter().map(|(_, value)| value.as_ptr()).chain([null]).collect();
        let mut buffer: *mut c_char = std::ptr::null_mut();
        let mut size = 0usize;
        let mut error: *mut GError = std::ptr::null_mut();
        let saved = unsafe {
            gdk_pixbuf_save_to_bufferv(pixbuf.0, &mut buffer, &mut size, kind.as_ptr(), keys.as_ptr(), values.as_ptr(), &mut error)
        };
        if saved == FALSE || buffer.is_null() {
            return Err(format!("the image could not be encoded: {}", take_error(error)));
        }
        let encoded = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), size) }.to_vec();
        unsafe { g_free(buffer.cast()) };
        Ok(encoded)
    }

    pub fn web_archive(&mut self, id: WebViewId, reply: Reply<Vec<u8>>) {
        let Some(view) = self.view(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let data = Pending::new(reply, ARCHIVE_TIMEOUT).into_raw();
        unsafe { webkit_web_view_save(view, SAVE_MODE_MHTML, std::ptr::null_mut(), Some(on_archived), data) };
    }

    pub fn print_to_pdf(&mut self, id: WebViewId, options: PrintOptions, path: &Path, reply: Reply<()>) {
        let Some(view) = self.view(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let Some(printer) = file_printer() else {
            dispatch::fail_later(reply, "no print-to-file backend is installed for GTK");
            return;
        };
        let Some(uri) = file_uri(path) else {
            dispatch::fail_later(reply, "could not build a file URI for the PDF");
            return;
        };
        let pending = Pending::new(reply, PRINT_TIMEOUT);
        unsafe {
            let settings = g_object_ref(webkit_web_view_get_settings(view));
            webkit_settings_set_print_backgrounds(settings, gbool(options.background));
            let operation = webkit_print_operation_new(view);
            let print_settings = file_print_settings(&printer, &uri);
            webkit_print_operation_set_print_settings(operation, print_settings);
            g_object_unref(print_settings);
            let setup = page_setup(&options);
            webkit_print_operation_set_page_setup(operation, setup);
            g_object_unref(setup);
            let job = Box::new(PrintJob { pending, path: path.to_path_buf(), settings, error: None });
            let data: Ptr = Box::into_raw(job).cast();
            connect(operation, c"failed", on_print_failed as Ptr, data);
            connect(operation, c"finished", on_print_finished as Ptr, data);
            webkit_print_operation_print(operation);
        }
    }

    pub fn show_inspector(&mut self, id: WebViewId, _console: bool) -> Result<(), String> {
        let view = self.view(id).ok_or_else(|| "unknown web view".to_string())?;
        if windows_stay_hidden() {
            return Err("the inspector needs a visible window".into());
        }
        unsafe {
            webkit_settings_set_enable_developer_extras(webkit_web_view_get_settings(view), TRUE);
            webkit_web_inspector_show(webkit_web_view_get_inspector(view));
        }
        Ok(())
    }

    pub fn load_with_headers(&mut self, id: WebViewId, url: &str, headers: &[(String, String)]) -> bool {
        let Some(view) = self.view(id).filter(|_| has_scheme(url)) else {
            return false;
        };
        let clean = webview::cleaned(url);
        if webview::warned(id, url) || webview::warned(id, &clean) {
            return true;
        }
        let address = cstring(&clean);
        upgrades(|upgrades| upgrades.open_untouched(id));
        unsafe {
            let request = webkit_uri_request_new(address.as_ptr());
            let fields = webkit_uri_request_get_http_headers(request);
            if !fields.is_null() {
                for (name, value) in headers {
                    let (name, value) = (cstring(name), cstring(value));
                    soup_message_headers_replace(fields, name.as_ptr(), value.as_ptr());
                }
            }
            webkit_web_view_load_request(view, request);
            g_object_unref(request);
        }
        true
    }

    pub fn answer_http_auth(&mut self, id: u64, answer: AuthAnswer) {
        settle_challenge(id, |request| match answer {
            AuthAnswer::Default | AuthAnswer::Cancel | AuthAnswer::Ask { .. } => continue_without_credential(request),
            AuthAnswer::Credential { user, password } => {
                let (user, password) = (cstring(&user), cstring(&password));
                unsafe {
                    let credential = webkit_credential_new(user.as_ptr(), password.as_ptr(), PERSISTENCE_NONE);
                    webkit_authentication_request_authenticate(request, credential);
                    webkit_credential_free(credential);
                }
            }
        });
    }

    pub fn page_usage(&self, id: WebViewId) -> Option<PageUsage> {
        page_process::usage(id)
    }

    pub fn add_user_script(&mut self, id: WebViewId, script: &UserScript) -> bool {
        let Some(manager) = filters::manager(id) else {
            return false;
        };
        webview::add_user_scripts(manager, std::slice::from_ref(script));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_keeps_the_aspect_ratio_and_never_grows() {
        assert_eq!(scaled_size(2560, 1600, Some(1280)), (1280, 800));
        assert_eq!(scaled_size(800, 600, Some(1280)), (800, 600));
        assert_eq!(scaled_size(800, 600, None), (800, 600));
        assert_eq!(scaled_size(1000, 1, Some(10)), (10, 1));
    }

    #[test]
    fn empty_and_huge_images_are_refused() {
        assert_eq!(check_size(0, 10), Err("image size 0x10 is out of range".to_string()));
        assert!(check_size(20_000, 20_000).is_err());
        assert!(check_size(1280, 60_000).is_ok());
    }

    #[test]
    fn only_password_challenges_reach_the_app() {
        assert_eq!(auth_method(2), Some("basic"));
        assert_eq!(auth_method(3), Some("digest"));
        assert_eq!(auth_method(5), Some("ntlm"));
        assert_eq!(auth_method(6), None);
        assert_eq!(auth_method(8), None);
    }
}
