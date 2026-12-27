#[path = "env_draw.rs"]
mod draw;
#[path = "env_ffi.rs"]
mod ffi;
#[path = "env_rules.rs"]
mod rules;
pub(crate) use rules::{load_signal, send_signal};
#[path = "env_video.rs"]
mod video;

pub(crate) use ffi::pdf_text;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol};
use objc2::{MainThreadOnly, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBitmapImageFileType, NSBitmapImageRep,
    NSImage, NSImageCompressionFactor,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSHTTPCookie, NSHTTPURLResponse, NSNumber, NSString, NSURL};
use objc2_web_kit::{WKNavigationResponse, WKSnapshotConfiguration, WKUserScript, WKUserScriptInjectionTime, WKWebpagePreferences};

use super::dispatch::{Pending, fail_later};
use super::download;
use super::runtime;
use super::strings::{error_message, ns, url_string};
use crate::slices::EnvEvent;
use crate::slices::env::{CookieKey, DocumentResponse, NativeEmulation, Overlay, RecorderOptions, RecordingSummary, VideoFormat};
use crate::types::{Event, Reply, Store, UserScript, WebViewId};

const NATIVE_TIMEOUT: Duration = Duration::from_secs(30);

thread_local! {
    static SCRIPTS_OFF: RefCell<HashSet<WebViewId>> = RefCell::new(HashSet::new());
}

pub(crate) fn webpage_preferences(webview: WebViewId, preferences: &WKWebpagePreferences) {
    rules::let_signal_change_requests(preferences);
    if SCRIPTS_OFF.with_borrow(|off| off.contains(&webview)) {
        unsafe { preferences.setAllowsContentJavaScript(false) };
    }
}
const QUARANTINE: &str = "com.apple.quarantine";

unsafe extern "C" {
    fn setxattr(
        path: *const std::ffi::c_char,
        name: *const std::ffi::c_char,
        value: *const std::ffi::c_void,
        size: usize,
        position: u32,
        options: i32,
    ) -> i32;
}

pub(crate) fn document_response(webview: WebViewId, response: &WKNavigationResponse) {
    if !unsafe { response.isForMainFrame() } {
        return;
    }
    let native = unsafe { response.response() };
    let url = url_string(native.URL());
    let mime = native.MIMEType().map(|mime| mime.to_string()).unwrap_or_default();
    let length = native.expectedContentLength();
    let (status, headers) = match native.downcast::<NSHTTPURLResponse>() {
        Ok(http) => (u16::try_from(http.statusCode()).unwrap_or(0), header_pairs(&http.allHeaderFields())),
        Err(_) => (0, Vec::new()),
    };
    let response = DocumentResponse { url, status, mime, headers, length: (length >= 0).then_some(length) };
    runtime::emit(Event::Env(EnvEvent::DocumentResponse { webview, response }));
}

fn header_pairs(fields: &NSDictionary) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for key in fields.allKeys().iter() {
        let Some(name) = key.downcast_ref::<NSString>().map(ToString::to_string) else {
            continue;
        };
        let value = fields.objectForKey(&key).and_then(|value| value.downcast::<NSString>().ok()).map(|value| value.to_string());
        if let Some(value) = value {
            pairs.push((name, value));
        }
    }
    pairs.sort();
    pairs
}

impl super::App {
    pub fn env_replace_scripts(&mut self, webview: WebViewId, scripts: Vec<UserScript>) {
        let mtm = self.main_thread();
        let worlds: Vec<_> = scripts.iter().map(|script| self.content_world(script.world)).collect();
        let Some(entry) = self.entry(webview) else {
            return;
        };
        unsafe { entry.controller.removeAllUserScripts() };
        for (script, world) in scripts.iter().zip(worlds) {
            let user_script = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &ns(&script.source),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    !script.all_frames,
                    &world,
                )
            };
            unsafe { entry.controller.addUserScript(&user_script) };
        }
    }

    pub fn env_protect(&mut self, webview: WebViewId) {
        if let Some(entry) = self.entry(webview) {
            super::webview::protect(&entry.view);
            rules::send_signal(entry.controller.clone());
        }
    }

    pub fn env_prepare_rules(&mut self, lists: Vec<(String, String)>, reply: Reply<()>) {
        rules::prepare(self.main_thread(), lists, reply);
    }

    pub fn env_apply_rules(&mut self, webview: WebViewId, lists: Vec<(String, String)>, reply: Reply<()>) {
        let mtm = self.main_thread();
        match self.entry(webview) {
            Some(entry) => rules::apply(mtm, entry.controller.clone(), lists, reply),
            None => fail_later(reply, "unknown web view"),
        }
    }

    pub fn env_emulate(&mut self, webview: WebViewId, emulation: &NativeEmulation) -> Vec<&'static str> {
        let Some(entry) = self.entry(webview) else {
            return vec!["tab"];
        };
        let view = &entry.view;
        let mut unsupported = Vec::new();
        if emulation.reset_appearance {
            view.setAppearance(None);
        }
        if let Some(dark) = emulation.dark {
            let name = if dark { unsafe { NSAppearanceNameDarkAqua } } else { unsafe { NSAppearanceNameAqua } };
            view.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        }
        if let Some(agent) = &emulation.user_agent {
            let agent = (!agent.is_empty()).then(|| ns(agent));
            unsafe { view.setCustomUserAgent(agent.as_deref()) };
        }
        if let Some(print) = emulation.print {
            let media = print.then(|| ns("print"));
            unsafe { view.setMediaType(media.as_deref()) };
        }
        if let Some(enabled) = emulation.javascript {
            SCRIPTS_OFF.with_borrow_mut(|off| {
                if enabled {
                    off.remove(&webview);
                } else {
                    off.insert(webview);
                }
            });
        }
        if let Some(scale) = emulation.device_scale {
            if view.respondsToSelector(sel!(_setOverrideDeviceScaleFactor:)) {
                unsafe {
                    let _: () = msg_send![&**view, _setOverrideDeviceScaleFactor: scale];
                }
            } else {
                unsupported.push("dpr");
            }
        }
        unsupported
    }

    pub fn env_set_download_directory(&mut self, webview: WebViewId, dir: Option<PathBuf>) {
        download::set_directory(webview, dir);
    }

    pub fn env_cancel_download(&mut self, id: u32) -> bool {
        download::cancel(id)
    }

    pub fn env_quarantine(&mut self, path: &Path) -> bool {
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let value = format!("0081;{:08x};orbweave;", orbweave_sys::now_secs());
        let Ok(name) = CString::new(QUARANTINE) else {
            return false;
        };
        unsafe { setxattr(path.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) == 0 }
    }

    pub fn env_notify(&mut self, title: &str, body: &str) -> bool {
        if crate::hidden::is_hidden() {
            return false;
        }
        ffi::notify(title, body)
    }

    pub fn env_delete_cookies(&mut self, store: Store, keys: Vec<CookieKey>, reply: Reply<usize>) {
        let data_store = self.website_data_store(store);
        let pending = Pending::new(self.main_thread(), reply, NATIVE_TIMEOUT);
        let cookie_store = unsafe { data_store.httpCookieStore() };
        let deleting = cookie_store.clone();
        let block = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
            let cookies = unsafe { cookies.as_ref() };
            let matching: Vec<Retained<NSHTTPCookie>> = cookies
                .iter()
                .filter(|cookie| {
                    keys.iter().any(|key| {
                        key.name == cookie.name().to_string()
                            && key.domain == cookie.domain().to_string()
                            && key.path == cookie.path().to_string()
                    })
                })
                .collect();
            let total = matching.len();
            if total == 0 {
                pending.settle(Ok(0));
                return;
            }
            let remaining = Rc::new(Cell::new(total));
            for cookie in matching {
                let pending = pending.clone();
                let remaining = Rc::clone(&remaining);
                let done = RcBlock::new(move || {
                    remaining.set(remaining.get().saturating_sub(1));
                    if remaining.get() == 0 {
                        pending.settle(Ok(total));
                    }
                });
                unsafe { deleting.deleteCookie_completionHandler(&cookie, Some(&done)) };
            }
        });
        unsafe { cookie_store.getAllCookies(&block) };
    }

    pub fn env_jpeg(&mut self, webview: WebViewId, max_width: u32, quality: f64, reply: Reply<Vec<u8>>) {
        let mtm = self.main_thread();
        let Some(entry) = self.entry(webview) else {
            fail_later(reply, "unknown web view");
            return;
        };
        let pending = Pending::new(mtm, reply, NATIVE_TIMEOUT);
        let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
        unsafe { configuration.setSnapshotWidth(Some(&NSNumber::new_f64(f64::from(max_width)))) };
        let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let result = match (unsafe { image.as_ref() }, unsafe { error.as_ref() }) {
                (_, Some(error)) => Err(error_message(error)),
                (Some(image), None) => jpeg_bytes(image, quality),
                (None, None) => Err("snapshot returned no image".to_string()),
            };
            pending.settle(result);
        });
        unsafe { entry.view.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &block) };
    }

    pub fn env_video_format(&mut self, wanted: VideoFormat, reply: Reply<VideoFormat>) {
        reply(self, video::resolve(wanted));
    }

    pub fn env_record_start(&mut self, options: RecorderOptions) -> Result<u32, String> {
        video::start(options)
    }

    pub fn env_record_frame(
        &mut self,
        id: u32,
        webview: WebViewId,
        overlay: Overlay,
        pts_ms: u64,
        skip_unchanged: bool,
        reply: Reply<bool>,
    ) {
        let mtm = self.main_thread();
        match self.entry(webview) {
            Some(entry) => video::frame(mtm, id, &entry.view, overlay, pts_ms, skip_unchanged, reply),
            None => fail_later(reply, "unknown web view"),
        }
    }

    pub fn env_record_finish(&mut self, id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
        video::finish(self.main_thread(), id, poster, reply);
    }
}

fn jpeg_bytes(image: &NSImage, quality: f64) -> Result<Vec<u8>, String> {
    let tiff = image.TIFFRepresentation().ok_or_else(|| "snapshot has no bitmap data".to_string())?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff).ok_or_else(|| "snapshot bitmap could not be decoded".to_string())?;
    let factor = NSNumber::new_f64(quality.clamp(0.05, 1.0));
    let key: &NSString = unsafe { NSImageCompressionFactor };
    let properties = NSDictionary::from_slices(&[key], &[&*factor as &AnyObject]);
    let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties) }
        .ok_or_else(|| "snapshot could not be encoded as JPEG".to_string())?;
    Ok(data.to_vec())
}

pub(crate) fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

pub(crate) fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&ns(&path.to_string_lossy()))
}
