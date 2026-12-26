use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSArray, NSString, NSURL};

use super::dispatch;
use super::runtime;
use super::strings::ns;
use crate::pick::Pick;
use crate::types::{Reply, WindowId};

const RESPONSE_OK: isize = 1;

struct Open {
    window: Option<WindowId>,
    panel: Retained<AnyObject>,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn dismiss_window(window: WindowId) {
    let panels: Vec<Retained<AnyObject>> =
        OPEN.with_borrow(|open| open.iter().filter(|entry| entry.window == Some(window)).map(|entry| entry.panel.clone()).collect());
    for panel in panels {
        let _: () = unsafe { msg_send![&*panel, cancel: ptr::null_mut::<AnyObject>()] };
    }
}

fn closed(panel: &AnyObject) {
    OPEN.with_borrow_mut(|open| open.retain(|entry| !ptr::eq(&*entry.panel, panel)));
}

fn panel_for(pick: &Pick) -> Option<Retained<AnyObject>> {
    unsafe {
        match pick {
            Pick::Save { .. } => msg_send![AnyClass::get(c"NSSavePanel")?, savePanel],
            _ => msg_send![AnyClass::get(c"NSOpenPanel")?, openPanel],
        }
    }
}

fn prepare(panel: &AnyObject, pick: &Pick) {
    unsafe {
        match pick {
            Pick::Folder { .. } => {
                let _: () = msg_send![panel, setCanChooseFiles: Bool::NO];
                let _: () = msg_send![panel, setCanChooseDirectories: Bool::YES];
                let _: () = msg_send![panel, setCanCreateDirectories: Bool::YES];
                let _: () = msg_send![panel, setAllowsMultipleSelection: Bool::NO];
            }
            Pick::Files { multiple, .. } => {
                let _: () = msg_send![panel, setCanChooseFiles: Bool::YES];
                let _: () = msg_send![panel, setCanChooseDirectories: Bool::NO];
                let _: () = msg_send![panel, setAllowsMultipleSelection: Bool::new(*multiple)];
            }
            Pick::Save { .. } => {
                let _: () = msg_send![panel, setCanCreateDirectories: Bool::YES];
            }
        }
        if let Some(start) = pick.start() {
            let start = NSURL::fileURLWithPath(&ns(&start.to_string_lossy()));
            let _: () = msg_send![panel, setDirectoryURL: &*start];
        }
        if let Some(name) = pick.name() {
            let _: () = msg_send![panel, setNameFieldStringValue: &*ns(&name)];
        }
        let extensions: Vec<Retained<NSString>> =
            pick.types().iter().flat_map(|kind| &kind.extensions).map(|extension| ns(extension)).collect();
        if !extensions.is_empty() {
            let extensions = NSArray::from_retained_slice(&extensions);
            let _: () = msg_send![panel, setAllowedFileTypes: &*extensions];
        }
    }
}

fn picked(panel: &AnyObject, pick: &Pick) -> Vec<PathBuf> {
    let path = |url: Retained<NSURL>| url.path().map(|path| PathBuf::from(path.to_string()));
    if matches!(pick, Pick::Save { .. }) {
        let url: Option<Retained<NSURL>> = unsafe { msg_send![panel, URL] };
        return url.and_then(path).into_iter().collect();
    }
    let urls: Option<Retained<NSArray<NSURL>>> = unsafe { msg_send![panel, URLs] };
    urls.map(|urls| urls.iter().filter_map(path).collect()).unwrap_or_default()
}

impl super::App {
    pub fn pick(&mut self, window: Option<WindowId>, pick: Pick, reply: Reply<Vec<PathBuf>>) {
        if crate::hidden::is_hidden() {
            return dispatch::fail_later(reply, pick.needs("a visible window"));
        }
        let Some(panel) = panel_for(&pick) else {
            return dispatch::fail_later(reply, "the file panel is not available");
        };
        prepare(&panel, &pick);
        let target = window.and_then(|window| self.ns_window(window));
        OPEN.with_borrow_mut(|open| open.push(Open { window, panel: panel.clone() }));
        let reply = RefCell::new(Some(reply));
        let held = panel.clone();
        let block = RcBlock::new(move |response: isize| {
            closed(&held);
            let paths = if response == RESPONSE_OK { picked(&held, &pick) } else { Vec::new() };
            if let Some(reply) = reply.borrow_mut().take() {
                runtime::schedule(move |app| reply(app, Ok(paths)));
            }
        });
        unsafe {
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
