use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSApplicationDelegate, NSApplicationTerminateReply,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSKeyValueChangeKey, NSKeyValueObservingOptions, NSNotification, NSObject,
    NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSString, NSURL, ns_string,
};

use super::launch::LaunchState;
use super::runtime;
use crate::types::Event;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveAppDelegate"]
    #[ivars = RefCell<LaunchState>]
    pub(crate) struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = self.mtm();
            let app = NSApplication::sharedApplication(mtm);
            if !crate::hidden::is_hidden() {
                app.activate();
            }
            let early_urls = self.ivars().borrow_mut().finish_launching();
            runtime::emit(Event::Ready);
            self.report_theme(&app);
            if !early_urls.is_empty() {
                runtime::emit(Event::OpenUrls(early_urls));
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _application: &NSApplication, urls: &NSArray<NSURL>) {
            let urls: Vec<String> = urls
                .iter()
                .filter_map(|url| url.absoluteString().map(|text| text.to_string()))
                .collect();
            if urls.is_empty() {
                return;
            }
            let ready = self.ivars().borrow_mut().open(urls);
            if let Some(urls) = ready {
                runtime::emit(Event::OpenUrls(urls));
            }
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _application: &NSApplication) -> NSApplicationTerminateReply {
            if runtime::terminate_allowed() {
                NSApplicationTerminateReply::TerminateNow
            } else {
                runtime::emit(Event::QuitRequested);
                NSApplicationTerminateReply::TerminateCancel
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window(&self, _application: &NSApplication) -> bool {
            false
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn supports_secure_restorable_state(&self, _application: &NSApplication) -> bool {
            true
        }
    }

    impl AppDelegate {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            self.report_theme(&NSApplication::sharedApplication(self.mtm()));
        }
    }
);

impl AppDelegate {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(LaunchState::default()));
        let delegate: Retained<Self> = unsafe { msg_send![super(this), init] };
        let app = NSApplication::sharedApplication(mtm);
        unsafe {
            app.addObserver_forKeyPath_options_context(
                &delegate,
                ns_string!("effectiveAppearance"),
                NSKeyValueObservingOptions::New,
                ptr::null_mut(),
            );
        }
        delegate
    }

    fn report_theme(&self, app: &NSApplication) {
        let dark = is_dark(app);
        let changed = self.ivars().borrow_mut().theme_changed(dark);
        if changed {
            runtime::emit(Event::ThemeChanged { dark });
        }
    }
}

impl super::App {
    pub fn set_color_mode(&mut self, dark: Option<bool>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let name = dark.map(|dark| if dark { unsafe { NSAppearanceNameDarkAqua } } else { unsafe { NSAppearanceNameAqua } });
        let appearance = name.and_then(NSAppearance::appearanceNamed);
        NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
    }
}

fn is_dark(app: &NSApplication) -> bool {
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    app.effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&names)
        .is_some_and(|name| name.isEqualToString(unsafe { NSAppearanceNameDarkAqua }))
}
