use std::collections::VecDeque;
use std::time::Duration;

use webview2_com::CreateCoreWebView2ControllerCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_COLOR, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, ICoreWebView2, ICoreWebView2_3, ICoreWebView2_19, ICoreWebView2Controller,
    ICoreWebView2Controller2, ICoreWebView2Environment, ICoreWebView2Environment10, ICoreWebView2Settings2, ICoreWebView2Settings3,
    ICoreWebView2Settings6,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
use windows::core::Interface;

use super::app::App;
use super::cdp::{self, Countdown};
use super::dispatch;
use super::events;
use super::runtime;
use super::scripting;
use super::strings::{error_text, hstring};
use super::upgrade;
use super::waiting::{self, Waiting};
use super::window::{pixel_size, round_corners};
use crate::chrome_url::chrome_url;
use crate::dangerous_sites;
use crate::devtools::{agent_shim, binding_params, frame_guard, new_document_script, spare_escape_script};
use crate::history::History;
use crate::https_upgrade;
use crate::kept_history::KeptHistory;
use crate::link_plan;
use crate::types::{Content, Corners, Parent, Rect, Store, UserScript, WebViewId, WebViewOptions};
use crate::uuid::uuid_string;

pub(crate) type Job = Box<dyn FnOnce(&mut App)>;

#[derive(Clone)]
pub(crate) struct Live {
    pub controller: ICoreWebView2Controller,
    pub webview: ICoreWebView2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sleep {
    Awake,
    Suspending { wake: bool },
    Suspended,
}

pub(crate) struct WebViewEntry {
    pub view: HWND,
    pub frame: Rect,
    pub parent: Parent,
    pub store: Store,
    pub chrome: bool,
    pub interface: bool,
    pub agent: bool,
    pub visible: bool,
    pub zoom: f64,
    pub corners: Option<(f64, Corners)>,
    pub muted: bool,
    pub live: Option<Live>,
    pub opening: bool,
    pub address: Option<String>,
    pub queued: Vec<Job>,
    pub history: Option<History>,
    pub visits: u64,
    pub current_url: Option<String>,
    pub restoring: VecDeque<String>,
    pub kept: KeptHistory,
    pub waiting: Waiting,
    pub audible: bool,
    pub downloading: bool,
    pub sleep: Sleep,
    pub failed: bool,
    pub find_term: Option<String>,
}

impl WebViewEntry {
    pub(crate) fn new(view: HWND, options: &WebViewOptions) -> Self {
        Self {
            view,
            frame: options.frame,
            parent: options.parent,
            store: options.store,
            chrome: matches!(options.content, Content::Chrome { .. }),
            interface: options.content.is_interface(),
            agent: options.agent,
            visible: true,
            zoom: 1.0,
            corners: None,
            muted: false,
            live: None,
            opening: false,
            address: Some(content_address(&options.content)),
            queued: Vec::new(),
            history: None,
            visits: 0,
            current_url: None,
            restoring: VecDeque::new(),
            kept: KeptHistory::default(),
            waiting: Waiting::new(options),
            audible: false,
            downloading: false,
            sleep: Sleep::Awake,
            failed: false,
            find_term: None,
        }
    }

    pub(crate) fn goes_back_while_restoring(&self) -> bool {
        let needed = if self.live.is_some() { 1 } else { 2 };
        self.restoring.len() >= needed
    }

    pub(crate) fn opens_address(&mut self) {
        if !self.restoring.is_empty()
            && let Some(history) = &self.history
        {
            self.kept = KeptHistory::before_leaving(history, self.live.is_some());
        }
        self.restoring.clear();
        self.kept.address_opened();
    }

    pub(crate) fn teardown(self) {
        if let Some(live) = &self.live {
            unsafe {
                let _ = live.controller.Close();
            }
        }
        let _ = unsafe { DestroyWindow(self.view) };
    }
}

pub(crate) fn close_later(controller: Option<ICoreWebView2Controller>, view: Option<HWND>) {
    dispatch::after(Duration::ZERO, move || unsafe {
        if let Some(controller) = controller {
            let _ = controller.Close();
        }
        if let Some(view) = view {
            let _ = DestroyWindow(view);
        }
    });
}

pub(crate) fn content_address(content: &Content) -> String {
    match content {
        Content::Url(url) => url.clone(),
        Content::Chrome { path } => chrome_url(path),
    }
}

pub(crate) fn profile_name(store: Store) -> (String, bool) {
    match store {
        Store::Persistent(bytes) => (uuid_string(bytes), false),
        Store::Ephemeral(number) => (format!("ephemeral-{number}"), true),
    }
}

pub(crate) struct Setup {
    pub id: WebViewId,
    pub chrome: bool,
    pub agent: bool,
    pub transparent: bool,
    pub user_agent: Option<String>,
    pub user_scripts: Vec<UserScript>,
    pub world: String,
    pub environment: ICoreWebView2Environment,
}

pub(crate) fn create_controller(
    environment: &ICoreWebView2Environment,
    view: HWND,
    store: Store,
    tinted: bool,
    done: impl FnOnce(Result<ICoreWebView2Controller, String>) + 'static,
) {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(Box::new(done) as Box<dyn FnOnce(Result<ICoreWebView2Controller, String>)>)));
    let callback_slot = std::rc::Rc::clone(&slot);
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
        let outcome = match (result, controller) {
            (Ok(()), Some(controller)) => Ok(controller),
            (Err(error), _) => Err(error_text(&error)),
            (Ok(()), None) => Err("WebView2 returned no controller".to_string()),
        };
        if let Some(done) = callback_slot.borrow_mut().take() {
            done(outcome);
        }
        Ok(())
    }));
    let (name, private) = profile_name(store);
    let started = (|| -> windows::core::Result<()> {
        let environment = environment.cast::<ICoreWebView2Environment10>()?;
        let options = unsafe { environment.CreateCoreWebView2ControllerOptions()? };
        if tinted {
            waiting::color_before_creation(&options);
        }
        unsafe {
            options.SetProfileName(&hstring(&name))?;
            options.SetIsInPrivateModeEnabled(private)?;
            environment.CreateCoreWebView2ControllerWithOptions(view, &options, &handler)
        }
    })();
    if let Err(error) = started
        && let Some(done) = slot.borrow_mut().take()
    {
        done(Err(error_text(&error)));
    }
}

fn configure(setup: &Setup, controller: &ICoreWebView2Controller, webview: &ICoreWebView2, view: HWND) -> windows::core::Result<()> {
    unsafe {
        controller.SetBounds(pixel_size(view))?;
        if setup.transparent
            && let Ok(controller) = controller.cast::<ICoreWebView2Controller2>()
        {
            controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 })?;
        }
        let settings = webview.Settings()?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsWebMessageEnabled(setup.chrome)?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsStatusBarEnabled(!setup.chrome)?;
        settings.SetAreDefaultContextMenusEnabled(!setup.chrome || cfg!(debug_assertions))?;
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings3>() {
            settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings6>() {
            settings.SetIsSwipeNavigationEnabled(!setup.chrome)?;
        }
        if let Some(agent) = &setup.user_agent
            && let Ok(settings) = settings.cast::<ICoreWebView2Settings2>()
        {
            settings.SetUserAgent(&hstring(agent))?;
        }
        if setup.chrome {
            webview.AddWebResourceRequestedFilter(&hstring("orbweave://*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        }
    }
    events::attach(setup, controller, webview)
}

fn add_devtools(webview: &ICoreWebView2, method: &str, params: serde_json::Value, countdown: &std::rc::Rc<Countdown>) {
    countdown.add();
    let tick = std::rc::Rc::clone(countdown);
    cdp::call(webview, method, &params, move |_| tick.tick());
}

fn install_scripts(setup: &Setup, webview: &ICoreWebView2, countdown: &std::rc::Rc<Countdown>) {
    add_devtools(webview, "Page.enable", serde_json::json!({}), countdown);
    add_devtools(webview, "Runtime.enable", serde_json::json!({}), countdown);
    if !setup.chrome {
        add_devtools(webview, "Runtime.addBinding", binding_params(&setup.world), countdown);
        add_devtools(webview, "Page.addScriptToEvaluateOnNewDocument", new_document_script(&agent_shim(), Some(&setup.world)), countdown);
        add_devtools(
            webview,
            "Page.addScriptToEvaluateOnNewDocument",
            new_document_script(&frame_guard(https_upgrade::SCRIPT, false), Some(&setup.world)),
            countdown,
        );
        add_devtools(webview, "Runtime.addBinding", link_plan::binding_params(&setup.world), countdown);
        add_devtools(
            webview,
            "Page.addScriptToEvaluateOnNewDocument",
            new_document_script(link_plan::SCRIPT, Some(&setup.world)),
            countdown,
        );
        add_devtools(
            webview,
            "Page.addScriptToEvaluateOnNewDocument",
            new_document_script(&spare_escape_script(), Some(&setup.world)),
            countdown,
        );
        add_devtools(webview, "Page.setInterceptFileChooserDialog", serde_json::json!({ "enabled": true }), countdown);
    }
    scripting::attach(setup.id, webview, &setup.world, &setup.user_scripts, countdown);
    if setup.agent {
        add_devtools(webview, "Emulation.setFocusEmulationEnabled", serde_json::json!({ "enabled": true }), countdown);
        add_devtools(webview, "Page.setWebLifecycleState", serde_json::json!({ "state": "active" }), countdown);
    }
}

pub(crate) fn prepare(setup: Setup, controller: ICoreWebView2Controller, view: HWND) {
    let id = setup.id;
    let webview = match unsafe { controller.CoreWebView2() } {
        Ok(webview) => webview,
        Err(error) => {
            fail(id, controller, &error_text(&error));
            return;
        }
    };
    if let Err(error) = configure(&setup, &controller, &webview, view) {
        fail(id, controller, &error_text(&error));
        return;
    }
    let live = Live { controller, webview: webview.clone() };
    let countdown = Countdown::new(move || runtime::schedule(move |app| app.webview_ready(id, live)));
    install_scripts(&setup, &webview, &countdown);
    countdown.tick();
}

fn fail(id: WebViewId, controller: ICoreWebView2Controller, error: &str) {
    close_later(Some(controller), None);
    let message = error.to_string();
    runtime::schedule(move |app| app.webview_failed(id, message));
}

pub(crate) fn apply_bounds(entry: &WebViewEntry) {
    if let Some((radius, corners)) = entry.corners {
        round_corners(entry.view, radius, corners);
    }
    if let Some(live) = &entry.live {
        unsafe {
            let _ = live.controller.SetBounds(pixel_size(entry.view));
            let _ = live.controller.NotifyParentWindowPositionChanged();
        }
    }
}

pub(crate) fn wake(entry: &mut WebViewEntry) {
    match entry.sleep {
        Sleep::Awake => {}
        Sleep::Suspending { .. } => entry.sleep = Sleep::Suspending { wake: true },
        Sleep::Suspended => {
            entry.sleep = Sleep::Awake;
            if let Some(webview) = entry.live.as_ref().and_then(|live| live.webview.cast::<ICoreWebView2_3>().ok()) {
                let _ = unsafe { webview.Resume() };
            }
            apply_visibility(entry);
        }
    }
}

pub(crate) fn suspend_finished(entry: &mut WebViewEntry, suspended: bool) {
    let woken = entry.sleep == Sleep::Suspending { wake: true };
    if suspended && !woken {
        entry.sleep = Sleep::Suspended;
        return;
    }
    entry.sleep = if suspended { Sleep::Suspended } else { Sleep::Awake };
    wake(entry);
    apply_visibility(entry);
}

pub(crate) fn apply_visibility(entry: &WebViewEntry) {
    let Some(live) = &entry.live else {
        return;
    };
    unsafe {
        let _ = live.controller.SetIsVisible(entry.visible);
        if !entry.chrome
            && let Ok(webview) = live.webview.cast::<ICoreWebView2_19>()
        {
            let level = if entry.visible || entry.agent {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            };
            let _ = webview.SetMemoryUsageTargetLevel(level);
        }
    }
}

pub(crate) fn navigate(webview: &ICoreWebView2, id: WebViewId, address: &str) {
    if dangerous_sites::opens_dangerous_site(id, address) {
        upgrade::warn(id, address);
        return;
    }
    let clean = if crate::link_cleaning() { crate::clean_url(address) } else { None };
    upgrade::open(webview, id, clean.as_deref().unwrap_or(address));
}
