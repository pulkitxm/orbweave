use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSPasteboard, NSPasteboardTypeString, NSView, NSWindow, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_foundation::{NSArray, NSComparisonResult, NSError, NSPoint, NSProcessInfo, NSRect, NSSize, NSURL, NSUUID};
use objc2_web_kit::{WKContentWorld, WKMediaPlaybackState, WKWebsiteDataStore};

use super::capture;
use super::cookies;
use super::dispatch::{self, Pending, Proxy};
use super::input;
use super::menu::{self, MenuTarget};
use super::observer::supports_audio_state;
use super::page_script::{Cause, run_script};
use super::runtime;
use super::scheme::SchemeHandler;
use super::session;
use super::strings::{error_message, ns, object_to_json, parse_url, url_string};
use super::views::FlippedView;
use super::webview::{self, Build, WebViewEntry, Worlds, load_address, set_occlusion_detection, view_rect};
use super::window::{self, HostParts, WindowParts, content_size};
use crate::link_cleaning::cleaned_moves;
use crate::script::{AGENT_WORLD, chrome_receive, eval_body};
use crate::slices::browse::BrowseEvent;
use crate::types::{
    Content, Cookie, Corners, Event, HostId, Image, Key, Menu, Modifiers, Parent, Rect, Reply, Store, WebViewId, WebViewOptions, WindowId,
    WindowOptions, World,
};
use crate::uuid::uuid_string;

const EVAL_TIMEOUT: Duration = Duration::from_secs(30);
const AUDIO_POLL_INTERVAL: Duration = Duration::from_secs(1);
const PAGE_AUDIO_MUTED: usize = 1;
const PAGE_UNMUTED: usize = 0;
const LEAVE_MATCH: &str = r#"
const active = document.activeElement;
if (!(active && (active.isContentEditable || active.matches("input, textarea")))) getSelection()?.removeAllRanges();
"#;

pub struct App {
    mtm: MainThreadMarker,
    next_id: u32,
    windows: HashMap<WindowId, WindowParts>,
    hosts: HashMap<HostId, HostParts>,
    webviews: HashMap<WebViewId, WebViewEntry>,
    last_pages: HashMap<WindowId, WebViewId>,
    stores: HashMap<Store, Retained<WKWebsiteDataStore>>,
    worlds: Worlds,
    scheme: Retained<SchemeHandler>,
    menu_target: Retained<MenuTarget>,
    audio_polling: bool,
}

const BOTTOM_CORNERS: usize = 0b1100;
const ALL_CORNERS: usize = 0b1111;

unsafe extern "C-unwind" fn last_in_order(a: NonNull<NSView>, b: NonNull<NSView>, top: *mut c_void) -> NSComparisonResult {
    if a.as_ptr().cast() == top {
        NSComparisonResult::Descending
    } else if b.as_ptr().cast() == top {
        NSComparisonResult::Ascending
    } else {
        NSComparisonResult::Same
    }
}

fn holds_keyboard(window: &NSWindow, view: &NSView) -> bool {
    let responder = window.firstResponder().and_then(|responder| responder.downcast::<NSView>().ok());
    responder.is_some_and(|responder| responder.isDescendantOf(view))
}

impl App {
    pub const LAYERS_CHROME: bool = true;
    pub const SHOWS_WAITING_COLOR: bool = true;
    pub const KEEPS_HISTORY_WHEN_LEFT_EARLY: bool = true;

    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        Self {
            mtm,
            next_id: 0,
            windows: HashMap::new(),
            hosts: HashMap::new(),
            webviews: HashMap::new(),
            last_pages: HashMap::new(),
            stores: HashMap::new(),
            worlds: Worlds { agent: unsafe { WKContentWorld::worldWithName(&ns(AGENT_WORLD), mtm) } },
            scheme: SchemeHandler::new(mtm),
            menu_target: MenuTarget::new(mtm),
            audio_polling: false,
        }
    }

    pub(crate) fn main_thread(&self) -> MainThreadMarker {
        self.mtm
    }

    pub(crate) fn web_view(&self, id: WebViewId) -> Option<Retained<objc2_web_kit::WKWebView>> {
        self.webviews.get(&id).map(|entry| entry.view.clone())
    }

    pub(crate) fn other_views(&self, id: WebViewId) -> impl Iterator<Item = &objc2_web_kit::WKWebView> {
        self.webviews.iter().filter(move |(other, _)| **other != id).map(|(_, entry)| &*entry.view)
    }

    pub(crate) fn ns_window(&self, id: WindowId) -> Option<Retained<objc2_app_kit::NSWindow>> {
        self.windows.get(&id).map(|parts| parts.window.clone())
    }

    pub(crate) fn window_showing(&self, id: WebViewId) -> Option<Retained<objc2_app_kit::NSWindow>> {
        let entry = self.webviews.get(&id).filter(|entry| !entry.view.isHiddenOrHasHiddenAncestor())?;
        match entry.parent {
            Parent::Window(window) => self.ns_window(window),
            Parent::Host(_) => None,
        }
    }

    fn allocate(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub(super) fn data_store(&mut self, store: Store) -> Retained<WKWebsiteDataStore> {
        let mtm = self.mtm;
        self.stores
            .entry(store)
            .or_insert_with(|| {
                let made = match store {
                    Store::Persistent(bytes) => match NSUUID::from_string(&ns(&uuid_string(bytes))) {
                        Some(identifier) => unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&identifier, mtm) },
                        None => unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) },
                    },
                    Store::Ephemeral(_) => unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) },
                };
                super::test_network::apply(&made);
                made
            })
            .clone()
    }

    pub(crate) fn entry(&self, id: WebViewId) -> Option<&WebViewEntry> {
        self.webviews.get(&id)
    }

    pub(crate) fn website_data_store(&mut self, store: Store) -> Retained<WKWebsiteDataStore> {
        self.data_store(store)
    }

    pub(crate) fn content_world(&self, world: World) -> Retained<WKContentWorld> {
        self.worlds.world(self.mtm, world)
    }

    fn parent_view(&self, parent: Parent) -> Option<Retained<NSView>> {
        let content: &Retained<FlippedView> = match parent {
            Parent::Window(id) => &self.windows.get(&id)?.content,
            Parent::Host(id) => &self.hosts.get(&id)?.content,
        };
        Some(Retained::into_super(content.clone()))
    }

    pub(crate) fn web_view_entry(&self, id: WebViewId) -> Option<&WebViewEntry> {
        self.webviews.get(&id)
    }

    pub fn proxy(&self) -> Proxy {
        Proxy::new()
    }

    pub fn quit(&mut self) {
        runtime::allow_terminate();
        NSApplication::sharedApplication(self.mtm).terminate(None);
    }

    pub fn set_menu(&mut self, menus: Vec<Menu>) {
        menu::install(self.mtm, &menus, &self.menu_target);
    }

    pub fn popup_menu(&mut self, webview: WebViewId, menu: Menu, place: Option<(f64, f64)>) -> bool {
        let Some(view) = self.webviews.get(&webview).map(|entry| entry.view.clone()) else {
            return false;
        };
        let target = self.menu_target.clone();
        let mtm = self.mtm;
        dispatch::after(mtm, std::time::Duration::ZERO, move || menu::popup(mtm, &menu, &target, &view, place));
        true
    }

    pub fn create_window(&mut self, options: WindowOptions) -> WindowId {
        let id = WindowId(self.allocate());
        let parts = window::build_window(self.mtm, id, &options);
        self.windows.insert(id, parts);
        id
    }

    pub fn close_window(&mut self, id: WindowId) {
        let children: Vec<WebViewId> =
            self.webviews.iter().filter(|(_, entry)| entry.parent == Parent::Window(id)).map(|(child, _)| *child).collect();
        for child in children {
            self.destroy_webview(child);
        }
        super::pick::dismiss_window(id);
        if let Some(parts) = self.windows.remove(&id) {
            parts.window.setDelegate(None);
            parts.delegate.detach(&parts.window);
            parts.window.close();
        }
    }

    pub fn window_size(&self, id: WindowId) -> (f64, f64) {
        self.windows.get(&id).map(|parts| content_size(&parts.window)).unwrap_or((0.0, 0.0))
    }

    pub fn set_window_title(&mut self, id: WindowId, title: &str) {
        if let Some(parts) = self.windows.get(&id) {
            parts.window.setTitle(&ns(title));
        }
    }

    pub fn focus_window(&mut self, id: WindowId) {
        if crate::hidden::is_hidden() {
            return;
        }
        if let Some(parts) = self.windows.get(&id) {
            NSApplication::sharedApplication(self.mtm).activate();
            parts.window.makeKeyAndOrderFront(None);
        }
    }

    pub fn set_fullscreen(&mut self, id: WindowId, on: bool) {
        if crate::hidden::is_hidden() {
            return;
        }
        if let Some(parts) = self.windows.get(&id) {
            let fullscreen = parts.window.styleMask().contains(NSWindowStyleMask::FullScreen);
            if fullscreen != on {
                parts.window.toggleFullScreen(None);
            }
        }
    }

    pub fn start_window_drag(&mut self, id: WindowId) {
        let Some(parts) = self.windows.get(&id) else {
            return;
        };
        let current = NSApplication::sharedApplication(self.mtm).currentEvent();
        let event = current.filter(|event| event.r#type() == NSEventType::LeftMouseDown).or_else(|| {
            let location = parts.window.convertPointFromScreen(NSEvent::mouseLocation());
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                NSEventType::LeftMouseDown,
                location,
                NSEventModifierFlags::empty(),
                NSProcessInfo::processInfo().systemUptime(),
                parts.window.windowNumber(),
                None,
                0,
                1,
                1.0,
            )
        });
        if let Some(event) = event {
            parts.window.performWindowDragWithEvent(&event);
        }
    }

    pub fn create_host(&mut self, width: f64, height: f64) -> HostId {
        let id = HostId(self.allocate());
        let parts = window::build_host(self.mtm, width, height);
        self.hosts.insert(id, parts);
        id
    }

    pub fn create_webview(&mut self, options: WebViewOptions) -> WebViewId {
        let id = WebViewId(self.allocate());
        let Some(parent_view) = self.parent_view(options.parent) else {
            runtime::emit(Event::LoadFailed { webview: id, url: String::new(), error: "unknown parent window or host".to_string() });
            return id;
        };
        let store = self.data_store(options.store);
        let (entry, loaded) = webview::build(Build {
            mtm: self.mtm,
            id,
            options: &options,
            store: &store,
            worlds: &self.worlds,
            scheme: &self.scheme,
            parent_view: &parent_view,
        });
        if !loaded && let Content::Url(url) = &options.content {
            runtime::emit(Event::LoadFailed { webview: id, url: url.clone(), error: "invalid URL".to_string() });
        }
        if let Some(state) = &options.session
            && !session::restore(&entry.view, state)
        {
            webview::load_content(&entry, &options.content);
        }
        let needs_polling = !entry.chrome && !supports_audio_state(&entry.view);
        self.webviews.insert(id, entry);
        if needs_polling {
            self.start_audio_polling();
        }
        id
    }

    pub fn destroy_webview(&mut self, id: WebViewId) {
        self.last_pages.retain(|_, page| *page != id);
        cleaned_moves(|moves| moves.forget(id));
        if let Some(entry) = self.webviews.remove(&id) {
            entry.navigation.failure_page_ends();
            entry.teardown();
        }
    }

    pub fn set_frame(&mut self, id: WebViewId, frame: Rect) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            let target = view_rect(frame);
            if entry.motion.get() & 1 == 1 && entry.slide_target.is_some_and(|slide| same_rect(slide, target)) {
                return;
            }
            entry.motion.set((entry.motion.get() + 2) & !1);
            entry.slide_target = None;
            entry.view.setFrame(target);
        }
    }

    pub fn slide_frame(&mut self, id: WebViewId, frame: Rect, seconds: f64) {
        let target = view_rect(frame);
        let Some(current) = self.webviews.get(&id).map(|entry| entry.view.frame()) else {
            return;
        };
        if seconds <= 0.0 || (current.origin.x == target.origin.x && current.origin.y == target.origin.y) {
            self.set_frame(id, frame);
            return;
        }
        let Some(entry) = self.webviews.get_mut(&id) else {
            return;
        };
        if entry.motion.get() & 1 == 1 && entry.slide_target.is_some_and(|slide| same_rect(slide, target)) {
            return;
        }
        let generation = (entry.motion.get() + 2) | 1;
        entry.motion.set(generation);
        entry.slide_target = Some(target);
        let grows = target.size.width >= current.size.width;
        let width = if grows { target.size.width } else { current.size.width };
        entry.view.setFrame(NSRect::new(current.origin, NSSize::new(width, target.size.height)));
        let view = entry.view.clone();
        let motion = entry.motion.clone();
        let origin = target.origin;
        let group = RcBlock::new(move |context: *mut AnyObject| unsafe {
            let _: () = msg_send![context, setDuration: seconds];
            let timing: *mut AnyObject = objc2::runtime::MessageReceiver::send_message(
                objc2::class!(CAMediaTimingFunction),
                sel!(functionWithControlPoints::::),
                (SLIDE_CURVE[0], SLIDE_CURVE[1], SLIDE_CURVE[2], SLIDE_CURVE[3]),
            );
            let _: () = msg_send![context, setTimingFunction: timing];
            let animator: *mut AnyObject = msg_send![&*view, animator];
            let _: () = msg_send![animator, setFrameOrigin: origin];
        });
        let settle = entry.view.clone();
        let done = RcBlock::new(move || {
            if motion.get() == generation {
                settle.setFrame(target);
                motion.set(generation & !1);
            }
        });
        unsafe {
            let _: () = msg_send![objc2::class!(NSAnimationContext), runAnimationGroup: &*group, completionHandler: &*done];
        }
    }

    pub fn set_window_buttons(&mut self, id: WindowId, offset: Option<f64>) {
        let Some(parts) = self.windows.get(&id) else {
            return;
        };
        let offset = if parts.window.styleMask().contains(NSWindowStyleMask::FullScreen) { Some(0.0) } else { offset };
        for (button, x) in &parts.buttons {
            button.setHidden(offset.is_none());
            if let Some(offset) = offset {
                button.setFrameOrigin(NSPoint::new(x + offset, button.frame().origin.y));
            }
        }
        window::center_buttons(&parts.window);
    }

    pub fn set_corner_radius(&mut self, id: WebViewId, radius: f64, corners: Corners) {
        if let Some(entry) = self.webviews.get(&id) {
            entry.view.setWantsLayer(true);
            let layer: *mut AnyObject = unsafe { msg_send![&*entry.view, layer] };
            if let Some(layer) = unsafe { layer.as_ref() } {
                let mask = match corners {
                    Corners::All => ALL_CORNERS,
                    Corners::Bottom => BOTTOM_CORNERS,
                };
                let _: () = unsafe { msg_send![layer, setMaskedCorners: mask] };
                let _: () = unsafe { msg_send![layer, setCornerRadius: radius] };
                let _: () = unsafe { msg_send![layer, setMasksToBounds: Bool::new(radius > 0.0)] };
            }
        }
    }

    pub fn set_visible(&mut self, id: WebViewId, visible: bool) {
        if let Some(entry) = self.webviews.get(&id) {
            entry.view.setHidden(!visible);
        }
    }

    pub fn reparent(&mut self, id: WebViewId, parent: Parent) {
        let Some(target) = self.parent_view(parent) else {
            return;
        };
        let Some(entry) = self.webviews.get_mut(&id) else {
            return;
        };
        if entry.parent == parent {
            return;
        }
        let view = entry.view.clone();
        set_occlusion_detection(&view, !matches!(parent, Parent::Host(_)));
        view.removeFromSuperview();
        target.addSubview(&view);
        entry.parent = parent;
    }

    pub fn raise(&mut self, id: WebViewId) {
        let Some(entry) = self.webviews.get(&id) else {
            return;
        };
        if let Some(superview) = unsafe { entry.view.superview() } {
            let top = Retained::as_ptr(&entry.view).cast::<c_void>().cast_mut();
            unsafe { superview.sortSubviewsUsingFunction_context(last_in_order, top) };
        }
    }

    pub fn focus_webview(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id)
            && let Some(window) = entry.view.window()
        {
            window.makeFirstResponder(Some(&entry.view));
        }
    }

    pub fn has_keyboard(&self, id: WebViewId) -> bool {
        self.webviews.get(&id).is_some_and(|entry| entry.view.window().is_some_and(|window| holds_keyboard(&window, &entry.view)))
    }

    pub fn last_page(&self, window: WindowId) -> Option<WebViewId> {
        self.last_pages.get(&window).copied()
    }

    pub(crate) fn keyboard_moved(&mut self, window: WindowId) {
        let Some(parts) = self.windows.get(&window) else {
            return;
        };
        let inside = |entry: &WebViewEntry| entry.parent == Parent::Window(window) && !entry.interface;
        let page = self.webviews.iter().find(|(_, entry)| inside(entry) && holds_keyboard(&parts.window, &entry.view));
        if let Some(page) = page.map(|(page, _)| *page) {
            self.last_pages.insert(window, page);
            runtime::emit(Event::Browse(BrowseEvent::PageFocused(page)));
        }
    }

    pub fn load_url(&mut self, id: WebViewId, url: &str) {
        let Some(entry) = self.webviews.get(&id) else {
            return;
        };
        cleaned_moves(|moves| moves.forget(id));
        if !load_address(entry, url) {
            runtime::emit(Event::LoadFailed { webview: id, url: url.to_string(), error: "invalid URL".to_string() });
        }
    }

    pub fn reload(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            unsafe { entry.view.reload() };
        }
    }

    pub fn stop(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            entry.navigation.forget_asked();
            unsafe { entry.view.stopLoading() };
        }
    }

    pub fn go_back(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            unsafe { entry.view.goBack() };
        }
    }

    pub fn go_forward(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            unsafe { entry.view.goForward() };
        }
    }

    pub fn set_zoom(&mut self, id: WebViewId, zoom: f64) {
        if let Some(entry) = self.webviews.get(&id) {
            unsafe { entry.view.setPageZoom(zoom) };
        }
    }

    pub fn set_muted(&mut self, id: WebViewId, muted: bool) {
        let Some(entry) = self.webviews.get(&id) else {
            return;
        };
        let view = &entry.view;
        if view.respondsToSelector(sel!(_setPageMuted:)) {
            let state = if muted { PAGE_AUDIO_MUTED } else { PAGE_UNMUTED };
            unsafe {
                let _: () = msg_send![&**view, _setPageMuted: state];
            }
        } else {
            unsafe { view.setAllMediaPlaybackSuspended_completionHandler(muted, None) };
        }
    }

    pub fn url(&self, id: WebViewId) -> Option<String> {
        let entry = self.webviews.get(&id)?;
        let url = url_string(unsafe { entry.view.URL() });
        (!url.is_empty()).then_some(url)
    }

    pub fn title(&self, id: WebViewId) -> Option<String> {
        let entry = self.webviews.get(&id)?;
        unsafe { entry.view.title() }.map(|title| title.to_string())
    }

    pub fn can_go_back(&self, id: WebViewId) -> bool {
        self.webviews.get(&id).is_some_and(|entry| unsafe { entry.view.canGoBack() })
    }

    pub fn can_go_forward(&self, id: WebViewId) -> bool {
        self.webviews.get(&id).is_some_and(|entry| unsafe { entry.view.canGoForward() })
    }

    pub fn eval(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        self.run_in_page(id, world, js, Cause::Browser, reply);
    }

    pub fn eval_as_click(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        self.run_in_page(id, world, js, Cause::Click, reply);
    }

    fn run_in_page(&mut self, id: WebViewId, world: World, js: &str, cause: Cause, reply: Reply<String>) {
        let Some(entry) = self.webviews.get(&id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        if entry.navigation.awaits_failure_page() {
            let js = js.to_owned();
            entry.navigation.hold_script(Box::new(move |app| app.run_in_page(id, world, &js, cause, reply)));
            return;
        }
        let pending = Pending::new(self.mtm, reply, EVAL_TIMEOUT);
        let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let outcome = match unsafe { error.as_ref() } {
                Some(error) => Err(error_message(error)),
                None => Ok(object_to_json(unsafe { result.as_ref() })),
            };
            pending.settle(outcome);
        });
        let content_world = self.worlds.world(self.mtm, world);
        run_script(&entry.view, &eval_body(js), &content_world, cause, &block);
    }

    pub fn post_to_chrome(&mut self, id: WebViewId, json: &str) {
        if let Some(entry) = self.webviews.get(&id)
            && entry.chrome
        {
            unsafe { entry.view.evaluateJavaScript_completionHandler(&ns(&chrome_receive(json)), None) };
        }
    }

    pub fn snapshot(&mut self, id: WebViewId, rect: Option<Rect>, reply: Reply<Image>) {
        match self.webviews.get(&id) {
            Some(entry) => capture::snapshot(self.mtm, &entry.view, rect, reply),
            None => dispatch::fail_later(reply, "unknown web view"),
        }
    }

    pub fn print_pdf(&mut self, id: WebViewId, reply: Reply<Vec<u8>>) {
        match self.webviews.get(&id) {
            Some(entry) => capture::pdf(self.mtm, &entry.view, reply),
            None => dispatch::fail_later(reply, "unknown web view"),
        }
    }

    pub fn find(&mut self, id: WebViewId, text: &str, backwards: bool, reply: Reply<bool>) {
        match self.webviews.get(&id) {
            Some(entry) => capture::find(self.mtm, &entry.view, text, backwards, reply),
            None => dispatch::fail_later(reply, "unknown web view"),
        }
    }

    pub fn end_find(&mut self, id: WebViewId) {
        self.eval(id, World::Agent, LEAVE_MATCH, Box::new(|_, _| {}));
    }

    pub fn session_state(&self, id: WebViewId) -> Option<Vec<u8>> {
        session::save(&self.webviews.get(&id)?.view)
    }

    pub fn restore_session_state(&mut self, id: WebViewId, state: &[u8]) -> bool {
        self.webviews.get(&id).is_some_and(|entry| session::restore(&entry.view, state))
    }

    pub fn cookies(&mut self, store: Store, reply: Reply<Vec<Cookie>>) {
        let data_store = self.data_store(store);
        cookies::read(self.mtm, &data_store, reply);
    }

    pub fn set_cookies(&mut self, store: Store, cookies: Vec<Cookie>, reply: Reply<()>) {
        let data_store = self.data_store(store);
        cookies::write(self.mtm, &data_store, &cookies, reply);
    }

    pub fn clear_store(&mut self, store: Store, reply: Reply<()>) {
        let data_store = self.data_store(store);
        cookies::clear(self.mtm, &data_store, reply);
    }

    pub fn native_click(&mut self, id: WebViewId, x: f64, y: f64, button: u8, count: u8) {
        if let Some(entry) = self.webviews.get(&id) {
            input::click(&entry.view, x, y, button, count);
        }
    }

    pub fn native_key(&mut self, id: WebViewId, key: Key, modifiers: Modifiers) {
        if let Some(entry) = self.webviews.get(&id) {
            input::key(&entry.view, key, modifiers);
        }
    }

    pub fn native_text(&mut self, id: WebViewId, text: &str) {
        if let Some(entry) = self.webviews.get(&id) {
            input::text(&entry.view, text);
        }
    }

    pub fn native_scroll(&mut self, id: WebViewId, x: f64, y: f64, dx: f64, dy: f64) {
        if let Some(entry) = self.webviews.get(&id) {
            input::scroll(self.mtm, &entry.view, x, y, dx, dy);
        }
    }

    pub fn suspend(&mut self, id: WebViewId, reply: Reply<bool>) {
        if self.webviews.contains_key(&id) {
            runtime::schedule(move |app| reply(app, Ok(false)));
        } else {
            dispatch::fail_later(reply, "unknown web view");
        }
    }

    pub fn resume(&mut self, _id: WebViewId) {}

    pub fn open_external(&mut self, url: &str) {
        if let Some(url) = parse_url(url) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    pub fn reveal_path(&mut self, path: &Path) {
        let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
        let urls = NSArray::from_retained_slice(&[url]);
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
    }

    pub fn clipboard_set(&mut self, text: &str) {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        pasteboard.setString_forType(&ns(text), unsafe { NSPasteboardTypeString });
    }

    pub fn clipboard_get(&self) -> Option<String> {
        NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string())
    }

    fn start_audio_polling(&mut self) {
        if self.audio_polling {
            return;
        }
        self.audio_polling = true;
        schedule_audio_poll(self.mtm);
    }

    fn poll_audio(&mut self) {
        for (id, entry) in &self.webviews {
            if entry.chrome || supports_audio_state(&entry.view) {
                continue;
            }
            let id = *id;
            let block = RcBlock::new(move |state: WKMediaPlaybackState| {
                let playing = state == WKMediaPlaybackState::Playing;
                runtime::schedule(move |app| app.update_audio(id, playing));
            });
            unsafe { entry.view.requestMediaPlaybackStateWithCompletionHandler(&block) };
        }
    }

    fn update_audio(&mut self, id: WebViewId, playing: bool) {
        if let Some(entry) = self.webviews.get_mut(&id)
            && entry.audible != playing
        {
            entry.audible = playing;
            runtime::emit(Event::AudioChanged { webview: id, playing });
        }
    }
}

fn schedule_audio_poll(mtm: MainThreadMarker) {
    dispatch::after(mtm, AUDIO_POLL_INTERVAL, move || {
        runtime::schedule(App::poll_audio);
        schedule_audio_poll(mtm);
    });
}

const SLIDE_CURVE: [f32; 4] = [0.23, 1.0, 0.32, 1.0];

fn same_rect(a: NSRect, b: NSRect) -> bool {
    a.origin.x == b.origin.x && a.origin.y == b.origin.y && a.size.width == b.size.width && a.size.height == b.size.height
}
