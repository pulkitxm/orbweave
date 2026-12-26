use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSURL, NSURLRequest};
use objc2_web_kit::WKDownload;

use super::dispatch;
use super::download;
use super::strings::{ns, parse_url};
use crate::slices::browse::Destination;
use crate::types::{Reply, WebViewId, WindowId};

impl super::App {
    pub fn open_path(&mut self, path: &Path) -> bool {
        let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
        NSWorkspace::sharedWorkspace().openURL(&url)
    }

    pub fn hard_reload(&mut self, id: WebViewId) {
        if let Some(view) = self.web_view(id) {
            unsafe { view.reloadFromOrigin() };
        }
    }

    pub fn print(&mut self, id: WebViewId, window: Option<WindowId>, reply: Reply<()>) {
        if crate::hidden::is_hidden() {
            dispatch::fail_later(reply, "printing needs a visible window");
            return;
        }
        let Some(view) = self.web_view(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let Some(info_class) = AnyClass::get(c"NSPrintInfo") else {
            dispatch::fail_later(reply, "printing is not available");
            return;
        };
        let target = window.and_then(|window| self.ns_window(window)).or_else(|| view.window());
        unsafe {
            let info: *mut AnyObject = msg_send![info_class, sharedPrintInfo];
            let operation: *mut AnyObject = msg_send![&*view, printOperationWithPrintInfo: info];
            let Some(operation) = operation.as_ref() else {
                dispatch::fail_later(reply, "the page cannot be printed");
                return;
            };
            let _: () = msg_send![operation, setShowsPrintPanel: Bool::YES];
            let _: () = msg_send![operation, setShowsProgressPanel: Bool::YES];
            match target {
                Some(window) => {
                    let null: *mut AnyObject = ptr::null_mut();
                    let _: () = msg_send![
                        operation,
                        runOperationModalForWindow: &*window,
                        delegate: null,
                        didRunSelector: Option::<objc2::runtime::Sel>::None,
                        contextInfo: ptr::null_mut::<std::ffi::c_void>()
                    ];
                }
                None => {
                    let _: Bool = msg_send![operation, runOperation];
                }
            }
        }
        super::runtime::schedule(move |app| reply(app, Ok(())));
    }

    pub fn start_download(&mut self, id: WebViewId, url: &str) -> bool {
        self.start_download_to(id, url, None)
    }

    pub fn start_download_to(&mut self, id: WebViewId, url: &str, decided: Option<Destination>) -> bool {
        let Some(view) = self.web_view(id) else {
            return false;
        };
        let Some(address) = parse_url(url) else {
            return false;
        };
        let mtm = self.main_thread();
        let request = NSURLRequest::requestWithURL(&address);
        let block = RcBlock::new(move |started: NonNull<WKDownload>| {
            download::begin_to(mtm, id, unsafe { started.as_ref() }, decided.clone());
        });
        unsafe { view.startDownloadUsingRequest_completionHandler(&request, &block) };
        true
    }

    pub fn choose_save_path(&mut self, window: Option<WindowId>, suggested: &Path, reply: Reply<Option<PathBuf>>) {
        if crate::hidden::is_hidden() {
            dispatch::fail_later(reply, "choosing where to save needs a visible window");
            return;
        }
        let panel: Option<Retained<AnyObject>> =
            AnyClass::get(c"NSSavePanel").and_then(|panel_class| unsafe { msg_send![panel_class, savePanel] });
        let Some(panel) = panel else {
            dispatch::fail_later(reply, "the save panel is not available");
            return;
        };
        let target = window.and_then(|window| self.ns_window(window));
        let reply = RefCell::new(Some(reply));
        let held = panel.clone();
        let block = RcBlock::new(move |response: isize| {
            let path = if response == 1 { saved_path(&held) } else { None };
            if let Some(reply) = reply.borrow_mut().take() {
                super::runtime::schedule(move |app| reply(app, Ok(path)));
            }
        });
        unsafe {
            if let Some(dir) = suggested.parent() {
                let dir = NSURL::fileURLWithPath(&ns(&dir.to_string_lossy()));
                let _: () = msg_send![&*panel, setDirectoryURL: &*dir];
            }
            if let Some(name) = suggested.file_name() {
                let _: () = msg_send![&*panel, setNameFieldStringValue: &*ns(&name.to_string_lossy())];
            }
            let _: () = msg_send![&*panel, setCanCreateDirectories: Bool::YES];
            match target {
                Some(window) => {
                    let _: () = msg_send![&*panel, beginSheetModalForWindow: &*window, completionHandler: &*block];
                }
                None => {
                    let _: () = msg_send![&*panel, beginWithCompletionHandler: &*block];
                }
            }
        }
    }

    pub fn choose_files(&mut self, window: Option<WindowId>, multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
        if crate::hidden::is_hidden() {
            reply(Vec::new());
            return;
        }
        let Some(panel_class) = AnyClass::get(c"NSOpenPanel") else {
            reply(Vec::new());
            return;
        };
        let target = window.and_then(|window| self.ns_window(window));
        let reply = RefCell::new(Some(reply));
        unsafe {
            let panel: *mut AnyObject = msg_send![panel_class, openPanel];
            let Some(panel) = panel.as_ref() else {
                if let Some(reply) = reply.borrow_mut().take() {
                    reply(Vec::new());
                }
                return;
            };
            let panel: Retained<AnyObject> = Retained::retain(ptr::from_ref(panel).cast_mut()).expect("open panel");
            let _: () = msg_send![&*panel, setCanChooseFiles: Bool::YES];
            let _: () = msg_send![&*panel, setCanChooseDirectories: Bool::NO];
            let _: () = msg_send![&*panel, setAllowsMultipleSelection: Bool::new(multiple)];
            let held = panel.clone();
            let block = RcBlock::new(move |response: isize| {
                let paths = if response == 1 { selected_paths(&held) } else { Vec::new() };
                if let Some(reply) = reply.borrow_mut().take() {
                    reply(paths);
                }
            });
            match target {
                Some(window) => {
                    let _: () = msg_send![&*panel, beginSheetModalForWindow: &*window, completionHandler: &*block];
                }
                None => {
                    let _: () = msg_send![&*panel, beginWithCompletionHandler: &*block];
                }
            }
        }
    }
}

fn saved_path(panel: &AnyObject) -> Option<PathBuf> {
    let url: Option<Retained<NSURL>> = unsafe { msg_send![panel, URL] };
    url.and_then(|url| url.path()).map(|path| PathBuf::from(path.to_string()))
}

fn selected_paths(panel: &AnyObject) -> Vec<PathBuf> {
    let urls: Option<Retained<NSArray<NSURL>>> = unsafe { msg_send![panel, URLs] };
    urls.map(|urls| urls.iter().filter_map(|url| url.path().map(|path| PathBuf::from(path.to_string()))).collect()).unwrap_or_default()
}
