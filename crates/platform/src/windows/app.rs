use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, ICoreWebView2, ICoreWebView2_3, ICoreWebView2_8, ICoreWebView2Controller,
    ICoreWebView2Environment,
};
use webview2_com::TrySuspendCompletedHandler;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetForegroundWindow, HWND_MESSAGE, PostQuitMessage, SW_SHOW, SetForegroundWindow, SetParent, SetWindowTextW, ShowWindow,
};
use windows::core::{BOOL, Interface};

use super::capture;
use super::cookies;
use super::dispatch::{self, Pending, Proxy};
use super::environment;
use super::events;
use super::input;
use super::menu::{self, Action};
use super::pick;
use super::runtime;
use super::scripting;
use super::strings::{error_text, hstring, read};
use super::system;
use super::waiting;
use super::webview::{
    self, Job, Live, Setup, Sleep, WebViewEntry, apply_bounds, apply_visibility, create_controller, navigate, suspend_finished, wake,
};
use super::window::{self, client_size};
use crate::history::History;
use crate::kept_history::KeptHistory;
use crate::keyboard::Keyboard;
use crate::script::chrome_receive;
use crate::slices::browse::BrowseEvent;
use crate::types::{
    Content, Cookie, Corners, Event, HostId, Image, Key, Menu, Modifiers, Parent, Rect, Reply, StandardItem, Store, WebViewId,
    WebViewOptions, WindowId, WindowOptions, World,
};

const EVAL_TIMEOUT: Duration = Duration::from_secs(30);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);
const COOKIE_TIMEOUT: Duration = Duration::from_secs(30);
const KEEPER_SIZE: f64 = 16.0;

type StoreJob = Box<dyn FnOnce(&mut App, Result<ICoreWebView2, String>)>;

enum Keeper {
    Starting(Vec<StoreJob>),
    Ready(Live),
}

pub(crate) enum Access {
    Live(Live),
    Pending,
    Gone(String),
}

pub struct App {
    next_id: u32,
    environment: Option<ICoreWebView2Environment>,
    environment_error: Option<String>,
    pub(crate) windows: HashMap<WindowId, HWND>,
    hosts: HashMap<HostId, HWND>,
    pub(crate) webviews: HashMap<WebViewId, WebViewEntry>,
    leaving: HashMap<WebViewId, HWND>,
    keepers: HashMap<Store, Keeper>,
    keeper_host: Option<HWND>,
    keyboard: Keyboard,
    pub(crate) world: String,
    restarting: bool,
    waiting: Vec<(WebViewId, WebViewOptions)>,
}

impl App {
    pub const LAYERS_CHROME: bool = false;
    pub const SHOWS_WAITING_COLOR: bool = true;
    pub const KEEPS_HISTORY_WHEN_LEFT_EARLY: bool = true;

    pub(crate) fn new() -> Self {
        Self {
            next_id: 0,
            environment: None,
            environment_error: None,
            windows: HashMap::new(),
            hosts: HashMap::new(),
            webviews: HashMap::new(),
            leaving: HashMap::new(),
            keepers: HashMap::new(),
            keeper_host: None,
            keyboard: Keyboard::default(),
            world: format!("orbweave-agent-{:016x}", orbweave_sys::random_u64()),
            restarting: false,
            waiting: Vec::new(),
        }
    }

    fn allocate(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) fn environment_ready(&mut self, result: Result<ICoreWebView2Environment, String>) {
        match result {
            Ok(environment) => {
                environment::watch_updates(&environment);
                self.environment = Some(environment);
            }
            Err(error) => {
                eprintln!("orbweave-platform: {error}");
                self.environment_error = Some(error);
            }
        }
        runtime::emit(Event::Ready);
        window::report_theme();
    }

    pub(crate) fn browser_exited(&mut self) {
        if self.restarting {
            return;
        }
        self.restarting = true;
        self.environment = None;
        self.environment_error = Some("WebView2 is restarting".to_string());
        let mut lives = Vec::new();
        for keeper in std::mem::take(&mut self.keepers).into_values() {
            match keeper {
                Keeper::Ready(live) => lives.push(live),
                Keeper::Starting(jobs) => {
                    for job in jobs {
                        job(self, Err("WebView2 is restarting".to_string()));
                    }
                }
            }
        }
        for entry in self.webviews.values_mut() {
            lives.extend(entry.live.take());
            entry.failed = true;
            entry.sleep = Sleep::Awake;
        }
        dispatch::after(Duration::ZERO, move || {
            drop(lives);
            environment::create(|result| runtime::schedule(move |app| app.environment_restarted(result)));
        });
    }

    fn environment_restarted(&mut self, result: Result<ICoreWebView2Environment, String>) {
        self.restarting = false;
        match result {
            Ok(environment) => {
                environment::watch_updates(&environment);
                self.environment = Some(environment);
                self.environment_error = None;
            }
            Err(error) => {
                eprintln!("orbweave-platform: {error}");
                self.environment_error = Some(error);
            }
        }
        for (id, options) in std::mem::take(&mut self.waiting) {
            self.start_webview(id, options);
        }
    }

    fn parent_hwnd(&self, parent: Parent) -> Option<HWND> {
        match parent {
            Parent::Window(id) => self.windows.get(&id).copied(),
            Parent::Host(id) => self.hosts.get(&id).copied(),
        }
    }

    pub(crate) fn access(&mut self, id: WebViewId) -> Access {
        let Some(entry) = self.webviews.get_mut(&id) else {
            return Access::Gone("unknown web view".to_string());
        };
        match entry.live.clone() {
            Some(live) => {
                wake(entry);
                Access::Live(live)
            }
            None if entry.failed => Access::Gone("web view is not running".to_string()),
            None => Access::Pending,
        }
    }

    pub(crate) fn queue(&mut self, id: WebViewId, job: Job) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.queued.push(job);
        }
    }

    fn live(&self, id: WebViewId) -> Option<&Live> {
        self.webviews.get(&id)?.live.as_ref()
    }

    pub(crate) fn controller_created(&mut self, setup: Setup, view: HWND, result: Result<ICoreWebView2Controller, String>) {
        let id = setup.id;
        match result {
            Ok(controller) if self.webviews.contains_key(&id) => webview::prepare(setup, controller, view),
            Ok(controller) => self.left_while_opening(id, Some(controller)),
            Err(error) => self.webview_failed(id, error),
        }
    }

    pub(crate) fn webview_ready(&mut self, id: WebViewId, live: Live) {
        let Some(entry) = self.webviews.get_mut(&id) else {
            return self.left_while_opening(id, Some(live.controller));
        };
        entry.opening = false;
        unsafe {
            let _ = live.controller.SetZoomFactor(entry.zoom);
            if entry.muted
                && let Ok(webview) = live.webview.cast::<ICoreWebView2_8>()
            {
                let _ = webview.SetIsMuted(true);
            }
        }
        super::color_mode::apply(&live.webview);
        entry.live = Some(live.clone());
        waiting::paint(entry);
        apply_bounds(entry);
        apply_visibility(entry);
        let address = entry.restoring.pop_front().or_else(|| entry.address.take());
        entry.address = None;
        let queued = std::mem::take(&mut entry.queued);
        if let Some(address) = address {
            navigate(&live.webview, id, &address);
        }
        for job in queued {
            job(self);
        }
    }

    fn left_while_opening(&mut self, id: WebViewId, controller: Option<ICoreWebView2Controller>) {
        webview::close_later(controller, self.leaving.remove(&id));
    }

    pub(crate) fn replays_history(&self, id: WebViewId) -> bool {
        self.webviews.get(&id).is_some_and(|entry| !entry.restoring.is_empty())
    }

    pub(crate) fn webview_failed(&mut self, id: WebViewId, error: String) {
        let Some(entry) = self.webviews.get_mut(&id) else {
            return self.left_while_opening(id, None);
        };
        entry.opening = false;
        let url = entry.address.take().unwrap_or_default();
        entry.restoring.clear();
        entry.failed = true;
        let queued = std::mem::take(&mut entry.queued);
        runtime::emit(Event::LoadFailed { webview: id, url, error });
        for job in queued {
            job(self);
        }
    }

    pub(crate) fn navigation_settled(&mut self, id: WebViewId, finished: Option<String>) -> bool {
        let Some(entry) = self.webviews.get_mut(&id) else {
            return true;
        };
        let passes_by = !entry.restoring.is_empty();
        let quiet = std::mem::take(&mut entry.downloading) || passes_by;
        entry.find_term = None;
        let live = entry.live.clone();
        let success = finished.is_some();
        if let (Some(url), Some(live)) = (finished, &live) {
            let title = read(|value| unsafe { live.webview.DocumentTitle(value) }).unwrap_or_default();
            super::visited_ports::remember(entry.store, &live.webview, &url);
            entry.history.get_or_insert_with(History::default).visit(&url, &title);
            entry.visits += 1;
            entry.current_url = Some(url).filter(|url| !url.is_empty());
        }
        if let (Some(next), Some(live)) = (entry.restoring.pop_front(), &live) {
            navigate(&live.webview, id, &next);
        }
        if success
            && entry.kept.settle()
            && let Some(live) = live
        {
            self.forget_left_page(id, &live.webview);
        } else if success {
            self.refresh_history(id);
        }
        quiet
    }

    pub(crate) fn emit_load_failed(&mut self, id: WebViewId, url: String, error: String) {
        if self.webviews.contains_key(&id) {
            runtime::emit(Event::LoadFailed { webview: id, url, error });
        }
    }

    pub(crate) fn refresh_history(&mut self, id: WebViewId) {
        let Some(entry) = self.webviews.get(&id) else {
            return;
        };
        let Some(live) = &entry.live else {
            return;
        };
        let visits = entry.visits;
        super::cdp::call(&live.webview, "Page.getNavigationHistory", &serde_json::json!({}), move |response| {
            if let Some(history) = response.ok().and_then(|json| History::from_devtools(&json)) {
                runtime::schedule(move |app| {
                    if let Some(entry) = app.webviews.get_mut(&id)
                        && entry.visits == visits
                        && let Some(history) = entry.kept.around(history)
                    {
                        entry.history = Some(history);
                    }
                });
            }
        });
    }

    pub(crate) fn navigation_starting(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.downloading = false;
        }
    }

    pub(crate) fn mark_downloading(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.downloading = true;
        }
    }

    pub(crate) fn update_audio(&mut self, id: WebViewId, playing: bool) {
        if let Some(entry) = self.webviews.get_mut(&id)
            && entry.audible != playing
        {
            entry.audible = playing;
            runtime::emit(Event::AudioChanged { webview: id, playing });
        }
    }

    pub(crate) fn note_focus(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id)
            && let Parent::Window(window) = entry.parent
        {
            self.keyboard.arrived(window, id, entry.interface);
        }
    }

    pub(crate) fn got_focus(&mut self, id: WebViewId) {
        if !self.keyboard.is_current(id) {
            return;
        }
        self.note_focus(id);
        if self.webviews.get(&id).is_some_and(|entry| matches!(entry.parent, Parent::Window(_)) && !entry.interface) {
            runtime::emit(Event::Browse(BrowseEvent::PageFocused(id)));
        }
    }

    pub(crate) fn note_blur(&mut self, id: WebViewId) {
        if let Some(Parent::Window(window)) = self.webviews.get(&id).map(|entry| entry.parent) {
            self.keyboard.left(window, id, self.is_active(window));
        }
    }

    fn is_active(&self, window: WindowId) -> bool {
        self.windows.get(&window).is_some_and(|hwnd| unsafe { GetForegroundWindow() } == *hwnd)
    }

    pub(crate) fn restore_focus(&mut self, window: WindowId) {
        if let Some(id) = self.keyboard.last(window) {
            self.focus_webview(id);
        }
    }

    pub(crate) fn window_moved(&mut self, window: WindowId) {
        for entry in self.webviews.values().filter(|entry| entry.parent == Parent::Window(window)) {
            if let Some(live) = &entry.live {
                let _ = unsafe { live.controller.NotifyParentWindowPositionChanged() };
            }
        }
    }

    pub(crate) fn live_webviews(&self) -> impl Iterator<Item = &ICoreWebView2> {
        self.webviews.values().filter_map(|entry| entry.live.as_ref()).map(|live| &live.webview)
    }

    pub(crate) fn apply_theme(&mut self, dark: bool) {
        self.webviews.values().for_each(waiting::theme_changed);
        for hwnd in self.windows.values().chain(self.hosts.values()) {
            window::apply_theme(*hwnd, dark);
            let _ = unsafe { RedrawWindow(Some(*hwnd), None, None, RDW_ERASE | RDW_INVALIDATE | RDW_ALLCHILDREN) };
        }
    }

    fn window_of(&self, id: WebViewId) -> Option<HWND> {
        match self.webviews.get(&id)?.parent {
            Parent::Window(window) => self.windows.get(&window).copied(),
            Parent::Host(_) => None,
        }
    }

    pub fn popup_menu(&mut self, id: WebViewId, menu: Menu, place: Option<(f64, f64)>) -> bool {
        let Some(hwnd) = self.window_of(id) else {
            return false;
        };
        let place = place.zip(self.webviews.get(&id).map(|entry| entry.view));
        if let Some(action) = menu::popup(hwnd, &menu.items, place) {
            self.perform_for_webview(id, action);
        }
        true
    }

    pub(crate) fn perform_for_webview(&mut self, id: WebViewId, action: Action) {
        match (action, self.window_of(id)) {
            (Action::Command(command), _) => runtime::emit(Event::MenuCommand(command)),
            (action, Some(hwnd)) => menu::perform(hwnd, action),
            (_, None) => {}
        }
    }

    pub(crate) fn edit_command(&mut self, hwnd: isize, item: StandardItem) {
        let Some(window) = self.windows.iter().find(|(_, handle)| handle.0 as isize == hwnd).map(|(id, _)| *id) else {
            return;
        };
        let Some(id) = self.keyboard.last(window) else {
            return;
        };
        let control = Modifiers { control: true, ..Modifiers::default() };
        let (key, modifiers) = match item {
            StandardItem::Undo => ('z', control),
            StandardItem::Redo => ('y', control),
            StandardItem::Cut => ('x', control),
            StandardItem::Copy => ('c', control),
            StandardItem::Paste => ('v', control),
            StandardItem::PasteAndMatchStyle => ('v', Modifiers { shift: true, ..control }),
            StandardItem::SelectAll => ('a', control),
            _ => return,
        };
        self.native_key(id, Key::Char(key), modifiers);
    }

    fn ensure_keeper_host(&mut self) -> Option<HWND> {
        if self.keeper_host.is_none() {
            self.keeper_host = window::build_host(KEEPER_SIZE, KEEPER_SIZE).ok();
        }
        self.keeper_host
    }

    pub(crate) fn store_pages(&self, store: Store) -> Vec<ICoreWebView2> {
        self.webviews.values().filter(|entry| entry.store == store).filter_map(|entry| Some(entry.live.as_ref()?.webview.clone())).collect()
    }

    pub(crate) fn with_store(&mut self, store: Store, job: StoreJob) {
        let live = self.webviews.values().find(|entry| entry.store == store).and_then(|entry| entry.live.clone());
        if let Some(live) = live {
            job(self, Ok(live.webview));
            return;
        }
        match self.keepers.get_mut(&store) {
            Some(Keeper::Ready(live)) => {
                let webview = live.webview.clone();
                job(self, Ok(webview));
            }
            Some(Keeper::Starting(jobs)) => jobs.push(job),
            None => {
                self.keepers.insert(store, Keeper::Starting(vec![job]));
                self.start_keeper(store);
            }
        }
    }

    fn ensure_keeper(&mut self, store: Store) {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.keepers.entry(store) {
            slot.insert(Keeper::Starting(Vec::new()));
            self.start_keeper(store);
        }
    }

    fn start_keeper(&mut self, store: Store) {
        let Some(environment) = self.environment.clone() else {
            let error = self.environment_error.clone().unwrap_or_else(|| "WebView2 is not ready".to_string());
            self.keeper_done(store, Err(error));
            return;
        };
        let Some(host) = self.ensure_keeper_host() else {
            self.keeper_done(store, Err("could not create a store host".to_string()));
            return;
        };
        let view = match window::build_view(host, Rect::new(0.0, 0.0, KEEPER_SIZE, KEEPER_SIZE)) {
            Ok(view) => view,
            Err(error) => {
                self.keeper_done(store, Err(error));
                return;
            }
        };
        create_controller(&environment, view, store, false, move |result| {
            runtime::schedule(move |app| {
                let result = result.and_then(|controller| {
                    let webview = unsafe { controller.CoreWebView2() }.map_err(|error| error_text(&error))?;
                    unsafe {
                        let _ = controller.SetIsVisible(false);
                    }
                    Ok(Live { controller, webview })
                });
                if result.is_err() {
                    let _ = unsafe { DestroyWindow(view) };
                }
                app.keeper_done(store, result);
            });
        });
    }

    fn keeper_done(&mut self, store: Store, result: Result<Live, String>) {
        let jobs = match self.keepers.remove(&store) {
            Some(Keeper::Starting(jobs)) => jobs,
            _ => Vec::new(),
        };
        let outcome = result.as_ref().map(|live| live.webview.clone()).map_err(Clone::clone);
        if let Ok(live) = result {
            self.keepers.insert(store, Keeper::Ready(live));
        }
        for job in jobs {
            job(self, outcome.clone());
        }
    }

    pub fn proxy(&self) -> Proxy {
        Proxy::new()
    }

    pub fn quit(&mut self) {
        unsafe { PostQuitMessage(0) };
    }

    pub fn set_menu(&mut self, menus: Vec<Menu>) {
        menu::install(menus);
        for hwnd in self.windows.values() {
            menu::attach(*hwnd);
        }
    }

    pub fn create_window(&mut self, options: WindowOptions) -> WindowId {
        let id = WindowId(self.allocate());
        match window::build_window(id, &options) {
            Ok(hwnd) => {
                self.windows.insert(id, hwnd);
            }
            Err(error) => eprintln!("orbweave-platform: {error}"),
        }
        id
    }

    pub fn close_window(&mut self, id: WindowId) {
        let children: Vec<WebViewId> =
            self.webviews.iter().filter(|(_, entry)| entry.parent == Parent::Window(id)).map(|(child, _)| *child).collect();
        let retired: Vec<WebViewEntry> = children.into_iter().filter_map(|child| self.retire(child)).collect();
        self.keyboard.close(id);
        let hwnd = self.windows.remove(&id);
        if let Some(hwnd) = hwnd {
            pick::dismiss_window(hwnd);
            window::show(hwnd, false);
        }
        dispatch::after(Duration::ZERO, move || {
            for entry in retired {
                entry.teardown();
            }
            if let Some(hwnd) = hwnd {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        });
    }

    pub fn window_size(&self, id: WindowId) -> (f64, f64) {
        self.windows.get(&id).map(|hwnd| client_size(*hwnd)).unwrap_or((0.0, 0.0))
    }

    pub fn set_window_title(&mut self, id: WindowId, title: &str) {
        if let Some(hwnd) = self.windows.get(&id) {
            let _ = unsafe { SetWindowTextW(*hwnd, &hstring(title)) };
        }
    }

    pub fn focus_window(&mut self, id: WindowId) {
        if crate::hidden::is_hidden() {
            if self.windows.contains_key(&id) {
                runtime::emit(Event::WindowFocusChanged { window: id, focused: true });
            }
            return;
        }
        if let Some(hwnd) = self.windows.get(&id) {
            unsafe {
                let _ = ShowWindow(*hwnd, SW_SHOW);
                let _ = SetForegroundWindow(*hwnd);
            }
        }
    }

    pub fn set_fullscreen(&mut self, id: WindowId, on: bool) {
        if let Some(hwnd) = self.windows.get(&id) {
            window::set_fullscreen(*hwnd, on);
        }
    }

    pub fn start_window_drag(&mut self, id: WindowId) {
        if let Some(hwnd) = self.windows.get(&id) {
            window::start_drag(*hwnd);
        }
    }

    pub fn create_host(&mut self, width: f64, height: f64) -> HostId {
        let id = HostId(self.allocate());
        match window::build_host(width, height) {
            Ok(hwnd) => {
                self.hosts.insert(id, hwnd);
            }
            Err(error) => eprintln!("orbweave-platform: {error}"),
        }
        id
    }

    pub fn create_webview(&mut self, options: WebViewOptions) -> WebViewId {
        let id = WebViewId(self.allocate());
        let address = webview::content_address(&options.content);
        let Some(parent) = self.parent_hwnd(options.parent) else {
            runtime::emit(Event::LoadFailed { webview: id, url: String::new(), error: "unknown parent window or host".to_string() });
            return id;
        };
        let view = match window::build_view(parent, options.frame) {
            Ok(view) => view,
            Err(error) => {
                runtime::emit(Event::LoadFailed { webview: id, url: address, error });
                return id;
            }
        };
        self.webviews.insert(id, WebViewEntry::new(view, &options));
        crate::dangerous_sites::opened(id, options.store);
        let session = options.session.clone();
        if self.restarting {
            self.waiting.push((id, options));
        } else {
            self.start_webview(id, options);
        }
        if let Some(state) = session {
            self.restore_session_state(id, &state);
        }
        id
    }

    fn start_webview(&mut self, id: WebViewId, options: WebViewOptions) {
        let Some(view) = self.webviews.get(&id).map(|entry| entry.view) else {
            return;
        };
        let Some(environment) = self.environment.clone() else {
            let error = self.environment_error.clone().unwrap_or_else(|| "WebView2 is not ready".to_string());
            self.webview_failed(id, error);
            return;
        };
        if matches!(options.store, Store::Ephemeral(_)) {
            self.ensure_keeper(options.store);
        }
        let setup = Setup {
            id,
            chrome: matches!(options.content, Content::Chrome { .. }),
            agent: options.agent,
            transparent: options.transparent,
            user_agent: options.user_agent,
            user_scripts: options.user_scripts,
            world: self.world.clone(),
            environment: environment.clone(),
        };
        let mut tinted = false;
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.opening = true;
            tinted = entry.waiting.starts_tinted();
        }
        create_controller(&environment, view, options.store, tinted, move |result| {
            runtime::schedule(move |app| app.controller_created(setup, view, result));
        });
    }

    fn retire(&mut self, id: WebViewId) -> Option<WebViewEntry> {
        let mut entry = self.webviews.remove(&id)?;
        events::forget(id);
        self.keyboard.forget(id);
        window::show(entry.view, false);
        if let Some(live) = &entry.live {
            let _ = unsafe { live.controller.SetIsVisible(false) };
        }
        for job in std::mem::take(&mut entry.queued) {
            job(self);
        }
        if entry.opening {
            let _ = unsafe { SetParent(entry.view, Some(HWND_MESSAGE)) };
            self.leaving.insert(id, entry.view);
            return None;
        }
        Some(entry)
    }

    pub fn destroy_webview(&mut self, id: WebViewId) {
        if let Some(entry) = self.retire(id) {
            dispatch::after(Duration::ZERO, move || entry.teardown());
        }
    }

    pub fn slide_frame(&mut self, id: WebViewId, frame: Rect, _seconds: f64) {
        self.set_frame(id, frame);
    }

    pub fn set_frame(&mut self, id: WebViewId, frame: Rect) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.frame = frame;
            window::place(entry.view, frame);
            apply_bounds(entry);
        }
    }

    pub fn set_window_buttons(&mut self, _id: WindowId, _offset: Option<f64>) {}

    pub fn set_corner_radius(&mut self, id: WebViewId, radius: f64, corners: Corners) {
        if let Some(entry) = self.webviews.get_mut(&id)
            && entry.corners.unwrap_or((0.0, corners)) != (radius, corners)
        {
            entry.corners = Some((radius, corners));
            window::round_corners(entry.view, radius, corners);
        }
    }

    pub fn set_visible(&mut self, id: WebViewId, visible: bool) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            if visible {
                wake(entry);
            }
            entry.visible = visible;
            window::show(entry.view, visible);
            apply_visibility(entry);
        }
    }

    pub fn reparent(&mut self, id: WebViewId, parent: Parent) {
        let Some(target) = self.parent_hwnd(parent) else {
            return;
        };
        let Some(entry) = self.webviews.get_mut(&id) else {
            return;
        };
        if entry.parent == parent {
            return;
        }
        let _ = unsafe { SetParent(entry.view, Some(target)) };
        entry.parent = parent;
        window::place(entry.view, entry.frame);
        apply_bounds(entry);
        self.keyboard.forget(id);
    }

    pub fn raise(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            window::raise(entry.view);
        }
    }

    pub fn focus_webview(&mut self, id: WebViewId) {
        let Some(Parent::Window(window)) = self.webviews.get(&id).map(|entry| entry.parent) else {
            return;
        };
        let held = self.keyboard.holds(id);
        self.note_focus(id);
        if !self.is_active(window) {
            return;
        }
        match self.access(id) {
            Access::Live(live) => {
                if unsafe { live.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) }.is_ok() && !held {
                    self.keyboard.sent_to(id);
                }
            }
            Access::Pending => self.queue(id, Box::new(move |app| app.focus_if_still_wanted(id))),
            Access::Gone(_) => {}
        }
    }

    fn focus_if_still_wanted(&mut self, id: WebViewId) {
        if self.keyboard.holds(id) {
            self.focus_webview(id);
        }
    }

    pub fn has_keyboard(&self, id: WebViewId) -> bool {
        self.keyboard.holds(id)
    }

    pub fn last_page(&self, window: WindowId) -> Option<WebViewId> {
        self.keyboard.last_page(window)
    }

    pub fn load_url(&mut self, id: WebViewId, url: &str) {
        let Some(entry) = self.webviews.get_mut(&id) else {
            return;
        };
        entry.opens_address();
        match &entry.live {
            Some(live) => navigate(&live.webview, id, url),
            None => entry.address = Some(url.to_string()),
        }
    }

    fn with_webview(&mut self, id: WebViewId, act: impl FnOnce(&ICoreWebView2) -> windows::core::Result<()>) {
        if let Access::Live(live) = self.access(id) {
            let _ = act(&live.webview);
        }
    }

    pub fn reload(&mut self, id: WebViewId) {
        self.with_webview(id, |webview| unsafe { webview.Reload() });
    }

    pub fn stop(&mut self, id: WebViewId) {
        self.with_webview(id, |webview| unsafe { webview.Stop() });
    }

    pub fn go_back(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get_mut(&id).filter(|entry| entry.goes_back_while_restoring()) {
            entry.restoring.pop_back();
            return;
        }
        let engine = self.engine_goes(id, |webview, value| unsafe { webview.CanGoBack(value) });
        if let Some(address) = self.webviews.get_mut(&id).and_then(|entry| entry.kept.go_back(engine)) {
            return self.open_kept(id, address);
        }
        self.with_webview(id, |webview| unsafe { webview.GoBack() });
    }

    fn engine_goes(&self, id: WebViewId, ask: impl FnOnce(&ICoreWebView2, *mut BOOL) -> windows::core::Result<()>) -> bool {
        let mut value = BOOL::default();
        self.live(id).is_some_and(|live| ask(&live.webview, &mut value).is_ok() && value.as_bool())
    }

    fn open_kept(&mut self, id: WebViewId, address: String) {
        match self.access(id) {
            Access::Live(live) => navigate(&live.webview, id, &address),
            Access::Pending => {
                if let Some(entry) = self.webviews.get_mut(&id) {
                    entry.address = Some(address);
                }
            }
            Access::Gone(_) => {}
        }
    }

    fn forget_left_page(&mut self, id: WebViewId, webview: &ICoreWebView2) {
        super::cdp::call(webview, "Page.resetNavigationHistory", &serde_json::json!({}), move |_| {
            runtime::schedule(move |app| {
                if let Some(entry) = app.webviews.get_mut(&id) {
                    entry.kept.engine_forgot_the_left_page();
                }
                app.refresh_history(id);
            });
        });
    }

    pub fn leave_failed_page(&mut self, id: WebViewId, url: &str) {
        if let Some(live) = self.webviews.get(&id).and_then(|entry| entry.live.as_ref())
            && super::events::source(&live.webview) == url
        {
            let _ = unsafe { live.webview.GoBack() };
        }
    }

    pub fn go_forward(&mut self, id: WebViewId) {
        let engine = self.engine_goes(id, |webview, value| unsafe { webview.CanGoForward(value) });
        if let Some(address) = self.webviews.get_mut(&id).and_then(|entry| entry.kept.go_forward(engine)) {
            return self.open_kept(id, address);
        }
        self.with_webview(id, |webview| unsafe { webview.GoForward() });
    }

    pub fn set_zoom(&mut self, id: WebViewId, zoom: f64) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.zoom = zoom;
            if let Some(live) = &entry.live {
                let _ = unsafe { live.controller.SetZoomFactor(zoom) };
            }
        }
    }

    pub fn set_muted(&mut self, id: WebViewId, muted: bool) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.muted = muted;
            if let Some(webview) = entry.live.as_ref().and_then(|live| live.webview.cast::<ICoreWebView2_8>().ok()) {
                let _ = unsafe { webview.SetIsMuted(muted) };
            }
        }
    }

    pub fn url(&self, id: WebViewId) -> Option<String> {
        let entry = self.webviews.get(&id)?;
        match &entry.live {
            Some(live) => {
                read(|value| unsafe { live.webview.Source(value) }).filter(|url| !url.is_empty()).or_else(|| entry.current_url.clone())
            }
            None => entry.address.clone(),
        }
    }

    pub fn title(&self, id: WebViewId) -> Option<String> {
        let live = self.live(id)?;
        read(|value| unsafe { live.webview.DocumentTitle(value) })
    }

    pub fn can_go_back(&self, id: WebViewId) -> bool {
        if self.webviews.get(&id).is_some_and(WebViewEntry::goes_back_while_restoring) {
            return true;
        }
        let engine = self.engine_goes(id, |webview, value| unsafe { webview.CanGoBack(value) });
        self.webviews.get(&id).is_some_and(|entry| entry.kept.can_go_back(engine))
    }

    pub fn can_go_forward(&self, id: WebViewId) -> bool {
        let engine = self.engine_goes(id, |webview, value| unsafe { webview.CanGoForward(value) });
        self.webviews.get(&id).is_some_and(|entry| entry.kept.can_go_forward(engine))
    }

    pub fn eval(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        match self.access(id) {
            Access::Live(live) => scripting::evaluate(&live.webview, world, &self.world, js, Pending::new(reply, EVAL_TIMEOUT)),
            Access::Pending => {
                let js = js.to_string();
                self.queue(id, Box::new(move |app| app.eval(id, world, &js, reply)));
            }
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn eval_as_click(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        self.eval(id, world, js, reply);
    }

    pub fn post_to_chrome(&mut self, id: WebViewId, json: &str) {
        if !self.webviews.get(&id).is_some_and(|entry| entry.chrome) {
            return;
        }
        match self.access(id) {
            Access::Live(live) => scripting::execute(&live.webview, &chrome_receive(json)),
            Access::Pending => {
                let json = json.to_string();
                self.queue(id, Box::new(move |app| app.post_to_chrome(id, &json)));
            }
            Access::Gone(_) => {}
        }
    }

    pub(crate) fn render_unseen(&mut self, id: WebViewId) -> bool {
        let unseen = self.webviews.get(&id).filter(|entry| !entry.visible).and_then(|entry| entry.live.as_ref());
        unseen.is_some_and(|live| unsafe { live.controller.SetIsVisible(true) }.is_ok())
    }

    pub(crate) fn stop_unseen(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            apply_visibility(entry);
        }
    }

    pub(crate) fn while_rendering<T: 'static>(&mut self, id: WebViewId, reply: Reply<T>) -> Reply<T> {
        if !self.render_unseen(id) {
            return reply;
        }
        Box::new(move |app, result| {
            app.stop_unseen(id);
            reply(app, result);
        })
    }

    pub fn snapshot(&mut self, id: WebViewId, rect: Option<Rect>, reply: Reply<Image>) {
        match self.access(id) {
            Access::Live(live) => {
                let reply = self.while_rendering(id, reply);
                let width = self.webviews.get(&id).map(|entry| client_size(entry.view).0).unwrap_or(0.0);
                capture::snapshot(&live.webview, rect, width, Pending::new(reply, CAPTURE_TIMEOUT));
            }
            Access::Pending => self.queue(id, Box::new(move |app| app.snapshot(id, rect, reply))),
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn print_pdf(&mut self, id: WebViewId, reply: Reply<Vec<u8>>) {
        match self.access(id) {
            Access::Live(live) => capture::pdf(&live.webview, Pending::new(reply, CAPTURE_TIMEOUT)),
            Access::Pending => self.queue(id, Box::new(move |app| app.print_pdf(id, reply))),
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn find(&mut self, id: WebViewId, text: &str, backwards: bool, reply: Reply<bool>) {
        match self.access(id) {
            Access::Live(live) => {
                let continuing = self.webviews.get_mut(&id).is_some_and(|entry| {
                    let same = entry.find_term.as_deref() == Some(text);
                    entry.find_term = Some(text.to_string());
                    same
                });
                capture::find(&live.webview, text, backwards, continuing, Pending::new(reply, CAPTURE_TIMEOUT));
            }
            Access::Pending => {
                let text = text.to_string();
                self.queue(id, Box::new(move |app| app.find(id, &text, backwards, reply)));
            }
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn end_find(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get_mut(&id) {
            entry.find_term = None;
        }
        if let Access::Live(live) = self.access(id) {
            capture::end_find(&live.webview);
        }
    }

    pub fn session_state(&self, id: WebViewId) -> Option<Vec<u8>> {
        self.webviews.get(&id)?.history.as_ref().map(History::encode)
    }

    pub fn restore_session_state(&mut self, id: WebViewId, state: &[u8]) -> bool {
        let Some(history) = History::decode(state) else {
            return false;
        };
        let Some(entry) = self.webviews.get_mut(&id) else {
            return false;
        };
        let mut plan: std::collections::VecDeque<String> = history.restore_plan().into();
        entry.history = Some(history);
        entry.kept = KeptHistory::default();
        entry.visits += 1;
        match &entry.live {
            Some(live) => {
                let live = live.clone();
                if let Some(first) = plan.pop_front() {
                    entry.restoring = plan;
                    navigate(&live.webview, id, &first);
                }
            }
            None => {
                entry.address = None;
                entry.restoring = plan;
            }
        }
        true
    }

    pub fn cookies(&mut self, store: Store, reply: Reply<Vec<Cookie>>) {
        self.with_store(
            store,
            Box::new(move |_, webview| match webview {
                Ok(webview) => cookies::read_all(&webview, Pending::new(reply, COOKIE_TIMEOUT)),
                Err(error) => dispatch::fail_later(reply, error),
            }),
        );
    }

    pub fn set_cookies(&mut self, store: Store, cookies: Vec<Cookie>, reply: Reply<()>) {
        self.with_store(
            store,
            Box::new(move |_, webview| match webview {
                Ok(webview) => cookies::write(&webview, &cookies, Pending::new(reply, COOKIE_TIMEOUT)),
                Err(error) => dispatch::fail_later(reply, error),
            }),
        );
    }

    pub fn clear_store(&mut self, store: Store, reply: Reply<()>) {
        self.with_store(
            store,
            Box::new(move |_, webview| match webview {
                Ok(webview) => cookies::clear(&webview, Pending::new(reply, COOKIE_TIMEOUT)),
                Err(error) => dispatch::fail_later(reply, error),
            }),
        );
    }

    fn page_point(&self, id: WebViewId, x: f64, y: f64) -> (f64, f64) {
        let zoom = self.webviews.get(&id).map(|entry| entry.zoom).filter(|zoom| *zoom > 0.0).unwrap_or(1.0);
        (x / zoom, y / zoom)
    }

    pub fn native_click(&mut self, id: WebViewId, x: f64, y: f64, button: u8, count: u8) {
        match self.access(id) {
            Access::Live(live) => {
                let (x, y) = self.page_point(id, x, y);
                input::click(&live.webview, x, y, button, count);
            }
            Access::Pending => self.queue(id, Box::new(move |app| app.native_click(id, x, y, button, count))),
            Access::Gone(_) => {}
        }
    }

    pub fn native_key(&mut self, id: WebViewId, key: Key, modifiers: Modifiers) {
        match self.access(id) {
            Access::Live(live) => input::key(&live.webview, key, modifiers),
            Access::Pending => self.queue(id, Box::new(move |app| app.native_key(id, key, modifiers))),
            Access::Gone(_) => {}
        }
    }

    pub fn native_text(&mut self, id: WebViewId, text: &str) {
        match self.access(id) {
            Access::Live(live) => input::text(&live.webview, text),
            Access::Pending => {
                let text = text.to_string();
                self.queue(id, Box::new(move |app| app.native_text(id, &text)));
            }
            Access::Gone(_) => {}
        }
    }

    pub fn native_scroll(&mut self, id: WebViewId, x: f64, y: f64, dx: f64, dy: f64) {
        match self.access(id) {
            Access::Live(live) => {
                let (x, y) = self.page_point(id, x, y);
                input::scroll(&live.webview, x, y, dx, dy);
            }
            Access::Pending => self.queue(id, Box::new(move |app| app.native_scroll(id, x, y, dx, dy))),
            Access::Gone(_) => {}
        }
    }

    pub fn suspend(&mut self, id: WebViewId, reply: Reply<bool>) {
        let Some(entry) = self.webviews.get_mut(&id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let Some(live) = entry.live.clone() else {
            dispatch::fail_later(reply, "web view is not running");
            return;
        };
        let webview = match live.webview.cast::<ICoreWebView2_3>() {
            Ok(webview) => webview,
            Err(error) => {
                dispatch::fail_later(reply, error_text(&error));
                return;
            }
        };
        if entry.sleep == Sleep::Suspended {
            dispatch::settle_later(reply, true);
            return;
        }
        entry.sleep = Sleep::Suspending { wake: false };
        unsafe {
            let _ = live.controller.SetIsVisible(false);
        }
        let pending = Pending::new(reply, CAPTURE_TIMEOUT);
        let settle = pending.clone();
        let handler = TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
            let suspended = result.is_ok() && suspended;
            runtime::schedule(move |app| {
                if let Some(entry) = app.webviews.get_mut(&id) {
                    suspend_finished(entry, suspended);
                }
            });
            settle.settle(result.map(|()| suspended).map_err(|error| error_text(&error)));
            Ok(())
        }));
        if let Err(error) = unsafe { webview.TrySuspend(&handler) } {
            suspend_finished(entry, false);
            pending.settle(Err(error_text(&error)));
        }
    }

    pub fn resume(&mut self, id: WebViewId) {
        if let Access::Live(_) = self.access(id)
            && let Some(entry) = self.webviews.get(&id)
        {
            apply_visibility(entry);
        }
    }

    pub fn open_external(&mut self, url: &str) {
        system::open_external(url);
    }

    pub fn reveal_path(&mut self, path: &Path) {
        system::reveal_path(path);
    }

    pub fn clipboard_set(&mut self, text: &str) {
        system::clipboard_set(text);
    }

    pub fn clipboard_get(&self) -> Option<String> {
        system::clipboard_get()
    }
}
