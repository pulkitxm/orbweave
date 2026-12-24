use std::ffi::c_void;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{
    NSDictionary, NSKeyValueChangeKey, NSKeyValueObservingOptions, NSObject, NSObjectNSKeyValueObserverRegistration, NSString,
};
use objc2_web_kit::WKWebView;

use super::runtime;
use super::strings::{ns, url_string};
use crate::types::{Event, WebViewId};

const TITLE: &str = "title";
const URL: &str = "URL";
const PROGRESS: &str = "estimatedProgress";
const AUDIO: &str = "_isPlayingAudio";

pub(crate) struct ObserverIvars {
    webview: WebViewId,
    keys: Vec<&'static str>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveWebViewObserver"]
    #[ivars = ObserverIvars]
    pub(crate) struct WebViewObserver;

    unsafe impl NSObjectProtocol for WebViewObserver {}

    impl WebViewObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            let (Some(key_path), Some(object)) = (key_path, object) else {
                return;
            };
            let Some(view) = object.downcast_ref::<WKWebView>() else {
                return;
            };
            if let Some(event) = observed_event(self.ivars().webview, &key_path.to_string(), view) {
                runtime::emit(event);
            }
        }
    }
);

fn observed_event(webview: WebViewId, key: &str, view: &WKWebView) -> Option<Event> {
    let event = match key {
        TITLE => Event::TitleChanged { webview, title: unsafe { view.title() }.map(|title| title.to_string()).unwrap_or_default() },
        URL => Event::UrlChanged { webview, url: url_string(unsafe { view.URL() }) },
        PROGRESS => Event::ProgressChanged { webview, progress: unsafe { view.estimatedProgress() } },
        AUDIO => Event::AudioChanged { webview, playing: playing_audio(view) },
        _ => return None,
    };
    Some(event)
}

pub(crate) fn supports_audio_state(view: &WKWebView) -> bool {
    view.respondsToSelector(sel!(_isPlayingAudio))
}

pub(crate) fn playing_audio(view: &WKWebView) -> bool {
    supports_audio_state(view) && unsafe { msg_send![view, _isPlayingAudio] }
}

impl WebViewObserver {
    pub(crate) fn attach(mtm: MainThreadMarker, webview: WebViewId, view: &WKWebView) -> Retained<Self> {
        let mut keys = vec![TITLE, URL, PROGRESS];
        if supports_audio_state(view) {
            keys.push(AUDIO);
        }
        let this = Self::alloc(mtm).set_ivars(ObserverIvars { webview, keys });
        let observer: Retained<Self> = unsafe { msg_send![super(this), init] };
        for key in &observer.ivars().keys {
            unsafe {
                view.addObserver_forKeyPath_options_context(&observer, &ns(key), NSKeyValueObservingOptions::New, ptr::null_mut());
            }
        }
        observer
    }

    pub(crate) fn detach(&self, view: &WKWebView) {
        for key in &self.ivars().keys {
            unsafe { view.removeObserver_forKeyPath(self, &ns(key)) };
        }
    }
}
