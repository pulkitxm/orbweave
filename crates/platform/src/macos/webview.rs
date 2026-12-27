use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, class, msg_send, sel};
use objc2_app_kit::{NSColor, NSView};
use objc2_foundation::{NSNumber, NSObjectNSKeyValueCoding, NSPoint, NSRect, NSSize, NSURLRequest, ns_string};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKContentWorld, WKInactiveSchedulingPolicy, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::messages::{AgentMessageHandler, ChromeMessageHandler};
use super::navigation::NavigationDelegate;
use super::observer::WebViewObserver;
use super::scheme::SchemeHandler;
use super::strings::{ns, parse_url};
use super::ui_delegate::UiDelegate;
use super::waiting;
use crate::Autoplay;
use crate::chrome_url::{CHROME_SCHEME, chrome_url};
use crate::script::{AGENT_HANDLER, CHROME_HANDLER};
use crate::types::{Content, Parent, Rect, WebViewId, WebViewOptions, World};

pub(crate) struct WebViewEntry {
    pub view: Retained<WKWebView>,
    pub parent: Parent,
    pub controller: Retained<WKUserContentController>,
    pub navigation: Retained<NavigationDelegate>,
    pub _ui: Retained<UiDelegate>,
    pub observer: Retained<WebViewObserver>,
    pub chrome: bool,
    pub interface: bool,
    pub audible: bool,
    pub motion: std::rc::Rc<std::cell::Cell<u64>>,
    pub slide_target: Option<NSRect>,
}

pub(crate) struct Worlds {
    pub agent: Retained<WKContentWorld>,
}

impl Worlds {
    pub(crate) fn world(&self, mtm: MainThreadMarker, world: World) -> Retained<WKContentWorld> {
        match world {
            World::Page => unsafe { WKContentWorld::pageWorld(mtm) },
            World::Agent => self.agent.clone(),
        }
    }
}

pub(crate) fn view_rect(frame: Rect) -> NSRect {
    NSRect::new(NSPoint::new(frame.x, frame.y), NSSize::new(frame.width.max(0.0), frame.height.max(0.0)))
}

pub(crate) fn set_occlusion_detection(view: &WKWebView, enabled: bool) {
    let selector = sel!(_setWindowOcclusionDetectionEnabled:);
    if view.respondsToSelector(selector) {
        unsafe {
            let _: () = msg_send![view, _setWindowOcclusionDetectionEnabled: enabled];
        }
    }
}

const SPELL_CHECK_KEY: &str = "WebContinuousSpellCheckingEnabled";

thread_local! {
    static SPELL_CHECK: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) fn protect(view: &WKWebView) {
    let protections = crate::protections();
    unsafe { view.configuration().preferences().setFraudulentWebsiteWarningEnabled(protections.safe_browsing) };
    let selector = sel!(toggleContinuousSpellChecking:);
    if SPELL_CHECK.get() != Some(protections.spell_check) && view.respondsToSelector(selector) {
        let _: () = unsafe { msg_send![view, toggleContinuousSpellChecking: std::ptr::null_mut::<AnyObject>()] };
        SPELL_CHECK.set(Some(protections.spell_check));
    }
}

fn choose_first_spell_check() {
    if SPELL_CHECK.get().is_some() {
        return;
    }
    let wanted = crate::protections().spell_check;
    let defaults: Retained<AnyObject> = unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
    let _: () = unsafe { msg_send![&*defaults, setBool: wanted, forKey: &*ns(SPELL_CHECK_KEY)] };
    SPELL_CHECK.set(Some(wanted));
}

pub(crate) struct Build<'a> {
    pub mtm: MainThreadMarker,
    pub id: WebViewId,
    pub options: &'a WebViewOptions,
    pub store: &'a WKWebsiteDataStore,
    pub worlds: &'a Worlds,
    pub scheme: &'a SchemeHandler,
    pub parent_view: &'a NSView,
}

fn add_user_scripts(build: &Build<'_>, controller: &WKUserContentController) {
    for script in &build.options.user_scripts {
        let world = build.worlds.world(build.mtm, script.world);
        let user_script = unsafe {
            WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(build.mtm),
                &ns(&script.source),
                WKUserScriptInjectionTime::AtDocumentStart,
                !script.all_frames,
                &world,
            )
        };
        unsafe { controller.addUserScript(&user_script) };
    }
}

pub(crate) fn build(build: Build<'_>) -> (WebViewEntry, bool) {
    let mtm = build.mtm;
    let options = build.options;
    let chrome = matches!(options.content, Content::Chrome { .. });
    choose_first_spell_check();
    let config = unsafe { WKWebViewConfiguration::new(mtm) };
    let controller = unsafe { WKUserContentController::new(mtm) };
    add_user_scripts(&build, &controller);
    unsafe {
        if chrome {
            let handler = ChromeMessageHandler::new(mtm, build.id);
            controller.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*handler),
                &WKContentWorld::pageWorld(mtm),
                &ns(CHROME_HANDLER),
            );
            config.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(build.scheme)), &ns(CHROME_SCHEME));
            super::env::load_signal(|| {});
        } else {
            let handler = AgentMessageHandler::new(mtm, build.id);
            controller.addScriptMessageHandlerWithReply_contentWorld_name(
                ProtocolObject::from_ref(&*handler),
                &build.worlds.agent,
                &ns(AGENT_HANDLER),
            );
            super::env::send_signal(controller.clone());
        }
        config.setUserContentController(&controller);
        config.setWebsiteDataStore(build.store);
        config.setUpgradeKnownHostsToHTTPS(options.https_upgrade);
        config.setMediaTypesRequiringUserActionForPlayback(match crate::protections().autoplay {
            Autoplay::Allow => WKAudiovisualMediaTypes::None,
            Autoplay::BlockAudible => WKAudiovisualMediaTypes::Audio,
            Autoplay::Block => WKAudiovisualMediaTypes::All,
        });
        let preferences = config.preferences();
        preferences.setElementFullscreenEnabled(true);
        if preferences.respondsToSelector(sel!(_setAllowsPictureInPictureMediaPlayback:)) {
            let _: () = msg_send![&*preferences, _setAllowsPictureInPictureMediaPlayback: true];
        }
        preferences.setInactiveSchedulingPolicy(if options.agent {
            WKInactiveSchedulingPolicy::None
        } else {
            WKInactiveSchedulingPolicy::Throttle
        });
        if options.transparent {
            config.setValue_forKey(Some(&NSNumber::new_bool(false)), ns_string!("drawsBackground"));
        }
    }
    let view = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), view_rect(options.frame), &config) };
    protect(&view);
    let navigation = NavigationDelegate::new(mtm, build.id, chrome);
    let ui = UiDelegate::new(mtm, build.id);
    unsafe {
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*navigation)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui)));
        view.setAllowsBackForwardNavigationGestures(!chrome);
        if let Some(agent) = &options.user_agent {
            view.setCustomUserAgent(Some(&ns(agent)));
        }
        if options.transparent {
            view.setUnderPageBackgroundColor(Some(&NSColor::clearColor()));
        }
        view.setInspectable(cfg!(debug_assertions));
    }
    let observer = WebViewObserver::attach(mtm, build.id, &view);
    if matches!(options.parent, Parent::Host(_)) || crate::hidden::is_hidden() {
        set_occlusion_detection(&view, false);
    }
    if !options.transparent && !options.content.is_interface() && matches!(options.parent, Parent::Window(_)) {
        waiting::cover(mtm, &view);
    }
    build.parent_view.addSubview(&view);
    let entry = WebViewEntry {
        view,
        parent: options.parent,
        controller,
        navigation,
        _ui: ui,
        observer,
        chrome,
        interface: options.content.is_interface(),
        audible: false,
        motion: Default::default(),
        slide_target: None,
    };
    let loaded = options.session.is_some() || load_content(&entry, &options.content);
    (entry, loaded)
}

pub(crate) fn load_content(entry: &WebViewEntry, content: &Content) -> bool {
    let address = match content {
        Content::Url(url) => url.clone(),
        Content::Chrome { path } => chrome_url(path),
    };
    load_address(entry, &address)
}

pub(crate) fn load_address(entry: &WebViewEntry, address: &str) -> bool {
    let Some(url) = parse_url(address) else {
        return false;
    };
    let request = NSURLRequest::requestWithURL(&url);
    entry.navigation.open(&entry.view, &request);
    true
}

impl WebViewEntry {
    pub(crate) fn teardown(&self) {
        self.observer.detach(&self.view);
        unsafe {
            self.view.stopLoading();
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.controller.removeAllScriptMessageHandlers();
            self.controller.removeAllUserScripts();
        }
        self.view.removeFromSuperview();
    }
}
