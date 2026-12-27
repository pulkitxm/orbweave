use std::collections::HashMap;

use orbweave_core::{Node, Section, State, Tab, store_key_bytes};
use orbweave_platform::{App, Content, Event, Parent, Rect, Store, WebViewId, WebViewOptions, WindowId, World};

use super::Browser;
use crate::commands::browse::util::{MAX_TITLE, clipped};
use crate::commands::{browse, env, page};
use crate::error::{CommandError, ErrorCode};

pub const IMPORT_PAGE: &str = "import.html";
pub const CHROME_PAGES: &[(&str, &str)] = &[
    ("settings", "settings.html"),
    ("library", "library.html"),
    ("start", "start.html"),
    ("tasks", "tasks.html"),
    ("import", IMPORT_PAGE),
];

pub fn chrome_page(url: &str) -> Option<&'static str> {
    let rest = url.strip_prefix("orbweave://")?;
    let rest = rest.strip_prefix("chrome/").unwrap_or(rest);
    let name = rest.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').trim_end_matches(".html");
    CHROME_PAGES.iter().find(|(page, _)| *page == name).map(|(_, path)| *path)
}

pub fn page_url(name: &str) -> String {
    format!("orbweave://{name}")
}

pub fn may_open(opener: &str, url: &str) -> bool {
    let scheme = |address: &str| address.trim_start().split(':').next().unwrap_or_default().to_ascii_lowercase();
    let wanted = scheme(url);
    !matches!(wanted.as_str(), "orbweave" | "file") || scheme(opener) == wanted
}

pub type LoadWaiter = Box<dyn FnOnce(&mut Browser, &mut App, Result<String, String>)>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loads {
    current: u64,
    awaiting_start: bool,
}

impl Loads {
    fn requested(&mut self) {
        self.current += 1;
        self.awaiting_start = true;
    }

    fn started(&mut self) {
        if !std::mem::take(&mut self.awaiting_start) {
            self.current += 1;
        }
    }

    fn finished(&self) -> Option<u64> {
        (!self.awaiting_start).then_some(self.current)
    }

    fn ended(&mut self) {
        self.awaiting_start = false;
    }
}

pub struct LiveTab {
    pub webview: WebViewId,
    pub parent: Parent,
    pub loading: bool,
    pub arriving: bool,
    pub failed: bool,
    pub progress: f64,
    pub audible: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub page_url: Option<String>,
    pub sent_away: u64,
    waiters: Vec<LoadWaiter>,
    loads: Loads,
}

impl LiveTab {
    fn new(webview: WebViewId, parent: Parent) -> LiveTab {
        LiveTab {
            webview,
            parent,
            loading: true,
            arriving: true,
            failed: false,
            progress: 0.0,
            audible: false,
            can_go_back: false,
            can_go_forward: false,
            page_url: None,
            sent_away: 0,
            waiters: Vec::new(),
            loads: Loads::default(),
        }
    }

    pub fn begin_load(&mut self) {
        self.loading = true;
        self.arriving = true;
        self.failed = false;
        self.sent_away += 1;
        self.loads.requested();
    }

    pub fn end_load(&mut self) {
        self.loading = false;
        self.arriving = false;
        self.loads.ended();
    }

    fn shows(&mut self, url: &str, committed: bool) {
        if !url.is_empty() && (committed || !self.loading) {
            self.page_url = Some(url.to_owned());
        }
        self.arriving &= !committed;
    }

    pub fn has_waiters(&self) -> bool {
        !self.waiters.is_empty()
    }

    pub fn take_waiters(&mut self) -> Vec<LoadWaiter> {
        std::mem::take(&mut self.waiters)
    }
}

#[derive(Default)]
pub struct Tabs {
    live: HashMap<String, LiveTab>,
    by_webview: HashMap<WebViewId, String>,
    next: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenTab {
    pub url: String,
    pub space: Option<String>,
    pub background: bool,
    pub owner: Option<String>,
    pub section: Option<Section>,
}

pub fn short_number(id: &str) -> Option<u64> {
    id.strip_prefix('t').filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())).and_then(|rest| rest.parse().ok())
}

fn renumber(nodes: &mut [Node], next: &mut u64) {
    for node in nodes {
        match node {
            Node::Tab(tab) => {
                if short_number(&tab.id).is_none() {
                    *next += 1;
                    tab.id = format!("t{next}");
                }
            }
            Node::Folder(folder) => renumber(&mut folder.children, next),
        }
    }
}

impl Tabs {
    pub fn adopt(&mut self, state: &mut State) {
        let open = state.all_tabs().into_iter().map(|(_, tab)| tab);
        let highest = open.chain(state.closed.iter().map(|entry| &entry.tab)).filter_map(|tab| short_number(&tab.id)).max().unwrap_or(0);
        self.next = self.next.max(highest);
        for space in &mut state.spaces {
            let before: Vec<String> = space.tabs().iter().map(|tab| tab.id.clone()).collect();
            renumber(&mut space.pinned, &mut self.next);
            renumber(&mut space.today, &mut self.next);
            let after: Vec<String> = space.tabs().iter().map(|tab| tab.id.clone()).collect();
            if let Some(active) = &space.active_tab
                && let Some(position) = before.iter().position(|id| id == active)
            {
                space.active_tab = after.get(position).cloned();
            }
        }
    }

    pub fn next_id(&mut self) -> String {
        self.next += 1;
        format!("t{}", self.next)
    }

    pub fn live(&self, tab: &str) -> Option<&LiveTab> {
        self.live.get(tab)
    }

    pub fn live_mut(&mut self, tab: &str) -> Option<&mut LiveTab> {
        self.live.get_mut(tab)
    }

    pub fn webview(&self, tab: &str) -> Option<WebViewId> {
        self.live.get(tab).map(|live| live.webview)
    }

    pub fn tab_of(&self, webview: WebViewId) -> Option<&str> {
        self.by_webview.get(&webview).map(String::as_str)
    }

    pub fn is_live(&self, tab: &str) -> bool {
        self.live.contains_key(tab)
    }

    pub fn live_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.live.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn attach(&mut self, tab: &str, live: LiveTab) {
        self.by_webview.insert(live.webview, tab.to_owned());
        self.live.insert(tab.to_owned(), live);
    }

    pub fn detach(&mut self, tab: &str) -> Option<LiveTab> {
        let live = self.live.remove(tab)?;
        self.by_webview.remove(&live.webview);
        Some(live)
    }
}

fn ephemeral_number(space_id: &str) -> u32 {
    let digest = orbweave_sys::sha256(space_id.as_bytes());
    u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]])
}

impl Browser {
    pub fn space_store(&self, space_id: &str) -> Option<Store> {
        let space = self.state.space(space_id)?;
        Some(if space.ephemeral {
            Store::Ephemeral(ephemeral_number(&space.id))
        } else {
            Store::Persistent(store_key_bytes(&space.store_key))
        })
    }

    pub fn resolve_space(&self, space: Option<&str>) -> Result<String, CommandError> {
        match space {
            None => Ok(self.state.active().id.clone()),
            Some(name) => self
                .state
                .space(name)
                .map(|space| space.id.clone())
                .ok_or_else(|| CommandError::not_found(format!("no Space named {name}")).with_hint("spaces_list")),
        }
    }

    pub fn open_tab(&mut self, app: &mut App, request: OpenTab) -> Result<String, CommandError> {
        let space_id = self.resolve_space(request.space.as_deref())?;
        let mut tab = Tab::new(request.url.clone());
        tab.id = self.tabs.next_id();
        tab.owner = request.owner.clone();
        tab.background = request.background;
        let section = request.section.unwrap_or(Section::Today);
        let id = self
            .state
            .open_tab(&space_id, tab, section, None, None)
            .ok_or_else(|| CommandError::new(ErrorCode::ResourceLimit, "the tab could not be added to the Space"))?;
        if request.background {
            let host = self.hosts.for_space(app, &space_id);
            self.wake_tab(app, &id, Parent::Host(host), Rect::new(0.0, 0.0, super::hosts::HOST_SIZE.0, super::hosts::HOST_SIZE.1));
        } else {
            super::windows::show_tab(self, app, &id);
        }
        self.changed();
        Ok(id)
    }

    pub fn open_tab_hidden(&mut self, _app: &mut App, request: OpenTab) -> Result<String, CommandError> {
        let space_id = self.resolve_space(request.space.as_deref())?;
        let mut tab = Tab::new(request.url.clone());
        tab.id = self.tabs.next_id();
        tab.owner = request.owner.clone();
        let section = request.section.unwrap_or(Section::Today);
        let id = self
            .state
            .open_tab(&space_id, tab, section, None, None)
            .ok_or_else(|| CommandError::new(ErrorCode::ResourceLimit, "the tab could not be added to the Space"))?;
        self.changed();
        Ok(id)
    }

    pub fn open_transient(&mut self, _app: &mut App, url: &str) -> Result<String, CommandError> {
        let space_id = self.state.active().id.clone();
        let mut tab = Tab::new(url.to_owned());
        tab.id = self.tabs.next_id();
        tab.transient = true;
        let id = self
            .state
            .open_tab(&space_id, tab, Section::Today, None, None)
            .ok_or_else(|| CommandError::new(ErrorCode::ResourceLimit, "the tab could not be added to the Space"))?;
        self.changed();
        Ok(id)
    }

    pub fn built_in_page(&self, tab: &str) -> Option<String> {
        page::stopped::page(self, tab).or_else(|| env::dangerous::page(self, tab)).or_else(|| {
            let url = self.tab_url(tab);
            chrome_page(&url).map(|path| format!("{path}{}", url.find('#').map_or("", |at| &url[at..])))
        })
    }

    pub fn wake_tab(&mut self, app: &mut App, tab: &str, parent: Parent, frame: Rect) -> Option<WebViewId> {
        if let Some(webview) = self.tabs.webview(tab) {
            return Some(webview);
        }
        let (space, entry) = self.state.find_tab(tab)?;
        let space_id = space.id.clone();
        let url = entry.url.clone();
        let (muted, zoom) = (entry.muted, browse::zoom::effective(self, &space_id, &url));
        let store = self.space_store(&space_id)?;
        let (content, user_scripts) = match self.built_in_page(tab) {
            Some(path) => (Content::Chrome { path }, Vec::new()),
            None => (Content::Url(url), env::tab_scripts(self, tab)),
        };
        let session = if page::stopped::stopped(self, tab) { None } else { browse::lifecycle::take_session(self, tab) };
        let webview = app.create_webview(WebViewOptions {
            parent,
            frame,
            store,
            content,
            user_scripts,
            transparent: false,
            agent: matches!(parent, Parent::Host(_)),
            user_agent: self.settings.general.user_agent.clone(),
            session,
            https_upgrade: self.settings.privacy.https_upgrade,
        });
        if let Some(color) = browse::lifecycle::color_of(self, tab) {
            app.set_waiting_color(webview, color);
        }
        if muted {
            app.set_muted(webview, true);
        }
        if (zoom - 1.0).abs() > f64::EPSILON {
            app.set_zoom(webview, zoom);
        }
        crate::bench::mark_with("tab_created", || serde_json::json!({ "tab": tab }));
        browse::lifecycle::woke(self, tab);
        self.tabs.attach(tab, LiveTab::new(webview, parent));
        env::on_webview(self, app, tab, webview);
        Some(webview)
    }

    pub fn close_tab(&mut self, app: &mut App, tab: &str) -> Result<(), CommandError> {
        let Some((space, entry)) = self.state.find_tab(tab) else {
            return Err(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
        };
        let (user, pinned) = (entry.is_user_tab(), space.is_pinned(tab));
        if user && pinned {
            self.release_webview(app, tab);
            self.state.rest_pinned(tab);
            self.after_removal(app, tab);
            return Ok(());
        }
        self.free_webview(app, tab, "the tab was closed");
        if user {
            self.state.archive_with(tab, orbweave_sys::now_ms(), true);
        } else {
            self.state.remove_tab(tab, false);
        }
        self.agents.forget_tab(tab);
        self.events.emit("tab.closed", serde_json::json!({ "tab": tab }));
        self.after_removal(app, tab);
        Ok(())
    }

    pub fn discard_tab(&mut self, app: &mut App, tab: &str) -> Result<(), CommandError> {
        if self.state.find_tab(tab).is_none() {
            return Err(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
        }
        self.free_webview(app, tab, "the tab was closed");
        self.state.remove_tab(tab, false);
        self.agents.forget_tab(tab);
        self.after_removal(app, tab);
        Ok(())
    }

    pub fn forget_archived(&mut self, app: &mut App, tab: &str) {
        self.free_webview(app, tab, "the tab was archived");
        self.agents.forget_tab(tab);
        self.events.emit("tab.closed", serde_json::json!({ "tab": tab }));
        self.after_removal(app, tab);
    }

    fn free_webview(&mut self, app: &mut App, tab: &str, reason: &str) {
        browse::prompts::forget_tab(self, tab);
        self.browse.find.forget_tab(tab);
        env::dangerous::forget(self, app, tab);
        page::stopped::free_held(self, app, tab);
        if let Some(mut live) = self.tabs.detach(tab) {
            self.windows.pages.retain(|webview| *webview != live.webview);
            app.destroy_webview(live.webview);
            for waiter in live.take_waiters() {
                waiter(self, app, Err(reason.into()));
            }
        }
    }

    fn next_for(&self, window: WindowId, gone: &str) -> Option<String> {
        let space = self.state.active();
        let elsewhere = |id: &str| self.windows.list.iter().any(|entry| entry.id != window && entry.shown.iter().any(|shown| shown == id));
        let free = |id: &str| id != gone && space.tab(id).is_some() && !elsewhere(id);
        let beside = || space.tabs().into_iter().find(|entry| entry.is_user_tab() && free(&entry.id)).map(|entry| entry.id.clone());
        space.active_tab.clone().filter(|id| free(id)).or_else(beside)
    }

    pub fn refill_windows(&mut self, app: &mut App) {
        let empty: Vec<_> = self.windows.list.iter().filter(|window| window.active_tab.is_none()).map(|window| window.id).collect();
        for window in empty {
            let next = self.next_for(window, "");
            if let Some(entry) = self.windows.by_id_mut(window) {
                entry.active_tab = next;
            }
            super::windows::present(self, app, window);
        }
    }

    fn after_removal(&mut self, app: &mut App, tab: &str) {
        let windows: Vec<_> = self
            .windows
            .list
            .iter()
            .filter(|window| {
                window.active_tab.as_deref() == Some(tab)
                    || window.shown.iter().any(|shown| shown == tab)
                    || window.peek.as_deref() == Some(tab)
            })
            .map(|window| window.id)
            .collect();
        for window in windows {
            let next = self.next_for(window, tab);
            if let Some(entry) = self.windows.by_id_mut(window) {
                if entry.peek.as_deref() == Some(tab) {
                    entry.peek = None;
                } else {
                    entry.active_tab = next.clone();
                }
                entry.shown.retain(|shown| shown != tab);
            }
            match next {
                Some(next) if self.windows.by_id(window).is_some_and(|entry| entry.active_tab.as_deref() == Some(next.as_str())) => {
                    super::windows::show_in(self, app, window, &next);
                }
                _ => super::windows::present(self, app, window),
            }
        }
        browse::lifecycle::forget(self, tab);
        page::stopped::dismiss(self, app, tab);
        env::forget::on_tab_closed(self);
        self.changed();
    }

    pub fn park_in_host(&mut self, app: &mut App, tab: &str) {
        let Some(space_id) = self.state.find_tab(tab).map(|(space, _)| space.id.clone()) else {
            return;
        };
        let Some(webview) = self.tabs.webview(tab) else {
            return;
        };
        let host = self.hosts.for_space(app, &space_id);
        app.reparent(webview, Parent::Host(host));
        app.set_frame(webview, Rect::new(0.0, 0.0, super::hosts::HOST_SIZE.0, super::hosts::HOST_SIZE.1));
        app.set_visible(webview, true);
        if let Some(live) = self.tabs.live_mut(tab) {
            live.parent = Parent::Host(host);
        }
    }

    pub fn navigate_tab(&mut self, app: &mut App, tab: &str, url: &str) -> bool {
        self.browse.openers.remove(tab);
        env::dangerous::dismiss(self, app, tab);
        let was_chrome = page::stopped::dismiss(self, app, tab) || self.built_in_page(tab).is_some();
        if let Some(entry) = self.state.find_tab_mut(tab) {
            entry.url = url.to_owned();
        }
        let rebuild = chrome_page(url).is_some() || was_chrome;
        match self.tabs.webview(tab) {
            Some(webview) if !rebuild => {
                if let Some(live) = self.tabs.live_mut(tab) {
                    live.begin_load();
                }
                app.load_url(webview, url);
                true
            }
            Some(_) => {
                let shown = self.windows.showing(tab).is_some();
                self.release_webview(app, tab);
                if shown {
                    super::windows::show_tab(self, app, tab);
                } else {
                    browse::lifecycle::wake_hidden(self, app, tab);
                }
                true
            }
            None => false,
        }
    }

    pub fn release_webview(&mut self, app: &mut App, tab: &str) {
        if self.tabs.is_live(tab) {
            browse::lifecycle::slept(self, tab);
        }
        self.free_webview(app, tab, "the tab went to sleep");
        self.changed();
    }

    pub fn when_loaded(&mut self, app: &mut App, tab: &str, waiter: LoadWaiter) {
        if let Some(refusal) = env::dangerous::refusal(self, tab) {
            return waiter(self, app, Err(refusal.message));
        }
        match self.tabs.live_mut(tab) {
            Some(live) if live.loading => {
                live.waiters.push(waiter);
                page::stopped::watch(self, tab);
            }
            Some(_) => {
                let url = self.tab_url(tab);
                waiter(self, app, Ok(url));
            }
            None => waiter(self, app, Err(format!("tab {tab} is not loaded"))),
        }
    }

    pub fn tab_url(&self, tab: &str) -> String {
        self.state.find_tab(tab).map(|(_, entry)| entry.url.clone()).unwrap_or_default()
    }

    pub fn tab_title(&self, tab: &str) -> String {
        self.state.find_tab(tab).map(|(_, entry)| entry.title.clone()).unwrap_or_default()
    }
}

pub fn stands_in(browser: &Browser, tab: &str) -> bool {
    env::dangerous::warned(browser, tab) || page::stopped::stopped(browser, tab)
}

fn settle(browser: &mut Browser, app: &mut App, tab: &str, result: Result<String, String>) {
    let waiters = match browser.tabs.live_mut(tab) {
        Some(live) => {
            live.end_load();
            live.take_waiters()
        }
        None => Vec::new(),
    };
    for waiter in waiters {
        waiter(browser, app, result.clone());
    }
}

pub fn became_download(browser: &mut Browser, app: &mut App, tab: &str) {
    settle(browser, app, tab, Ok(browser.tab_url(tab)));
    let tab = tab.to_owned();
    browser.timers.after(std::time::Duration::ZERO, Box::new(move |browser, app| browse::downloads::left_empty(browser, app, &tab)));
    browser.changed();
}

pub fn observe(browser: &mut Browser, app: &mut App, event: &Event) {
    let webview = match event {
        Event::NavigationStarted { webview, .. }
        | Event::NavigationCommitted { webview, .. }
        | Event::LoadFinished { webview, .. }
        | Event::LoadFailed { webview, .. }
        | Event::TitleChanged { webview, .. }
        | Event::UrlChanged { webview, .. }
        | Event::ProgressChanged { webview, .. }
        | Event::AudioChanged { webview, .. } => *webview,
        _ => return,
    };
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return;
    };
    let warned = env::dangerous::warned(browser, &tab);
    let stopped = page::stopped::stopped(browser, &tab);
    let stand_in = warned || stopped;
    match event {
        Event::NavigationStarted { .. } => {
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.loading = true;
                live.arriving = true;
                live.failed = false;
                live.loads.started();
                live.progress = 0.0;
            }
        }
        Event::NavigationCommitted { url, .. } | Event::UrlChanged { url, .. } if !stand_in && !url.is_empty() => {
            let committed = matches!(event, Event::NavigationCommitted { .. });
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.shows(url, committed);
            }
            if let Some(entry) = browser.state.find_tab_mut(&tab) {
                entry.url = url.clone();
            }
        }
        Event::TitleChanged { title, .. } if !stopped => {
            if let Some(entry) = browser.state.find_tab_mut(&tab) {
                entry.title = clipped(title, MAX_TITLE).to_owned();
            }
        }
        Event::ProgressChanged { progress, .. } => {
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.progress = *progress;
            }
        }
        Event::AudioChanged { playing, .. } => {
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.audible = *playing;
            }
        }
        Event::LoadFinished { url, .. } => {
            if let Some(entry) = browser.state.find_tab_mut(&tab).filter(|_| !stand_in) {
                entry.url = url.clone();
            }
            let (back, forward) = (app.can_go_back(webview), app.can_go_forward(webview));
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.progress = 1.0;
                live.can_go_back = back || warned;
                live.can_go_forward = forward;
            }
            let load = browser.tabs.live(&tab).and_then(|live| live.loads.finished());
            let url = url.clone();
            app.eval(
                webview,
                World::Page,
                "return document.title;",
                Box::new(move |app, title| {
                    super::with(app, move |browser, app| {
                        if let Ok(title) = title
                            && !page::stopped::stopped(browser, &tab)
                            && let Some(entry) = browser.state.find_tab_mut(&tab)
                        {
                            entry.title = clipped(&title, MAX_TITLE).to_owned();
                        }
                        if !stands_in(browser, &tab) {
                            browse::loaded(browser, app, &tab);
                        }
                        browser.changed();
                        if load.is_some() && load == browser.tabs.live(&tab).and_then(|live| live.loads.finished()) {
                            settle(browser, app, &tab, Ok(url));
                        }
                    });
                }),
            );
            browser.changed();
            return;
        }
        Event::LoadFailed { error, .. } => {
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.failed = true;
            }
            settle(browser, app, &tab, Err(error.clone()));
        }
        _ => {}
    }
    browser.changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_browsers_own_pages_open_its_own_pages() {
        let page = "https://example.com/";
        for url in ["orbweave://settings", " ORBWEAVE://import", "file:///etc/hostname", "FILE:///C:/"] {
            assert!(!may_open(page, url), "{url}");
        }
        for url in ["https://example.com/next", "about:blank", "mailto:ada@example.com", ""] {
            assert!(may_open(page, url), "{url}");
        }
        assert!(may_open("orbweave://settings", "orbweave://import"));
        assert!(may_open("file:///tmp/a.html", "file:///tmp/b.html"));
    }

    #[test]
    fn a_finish_belongs_to_the_load_that_started_last() {
        let mut loads = Loads::default();
        loads.started();
        let first = loads.finished();
        assert!(first.is_some());
        loads.requested();
        assert_eq!(loads.finished(), None, "the old page finished before the new load started");
        loads.started();
        assert_ne!(loads.finished(), first, "an answer that was late for the old page does not match");
        let second = loads.finished();
        loads.started();
        assert_ne!(loads.finished(), second, "the page moved on by itself");
    }

    #[test]
    fn an_address_that_goes_away_late_leaves_no_page_behind() {
        let mut live = LiveTab::new(WebViewId(1), Parent::Window(orbweave_platform::WindowId(1)));
        live.end_load();
        live.shows("", false);
        assert_eq!(live.page_url, None, "the load became a download before anything was shown");
        live.shows("https://example.com/", true);
        live.shows("", false);
        assert_eq!(live.page_url.as_deref(), Some("https://example.com/"));
    }

    #[test]
    fn a_stopped_request_does_not_swallow_the_next_finish() {
        let mut loads = Loads::default();
        loads.requested();
        loads.ended();
        assert!(loads.finished().is_some());
    }

    #[test]
    fn short_numbers_are_parsed_only_from_t_and_digits() {
        assert_eq!(short_number("t7"), Some(7));
        assert_eq!(short_number("t_ab12"), None);
        assert_eq!(short_number("t"), None);
        assert_eq!(short_number("s7"), None);
    }

    #[test]
    fn adopted_state_gets_short_tab_ids_and_keeps_the_active_tab() {
        let mut state = State::default();
        let space = state.spaces[0].id.clone();
        let first = state.open_tab(&space, Tab::new("https://a.test/"), Section::Today, None, None).unwrap();
        let kept = Tab { id: "t4".into(), ..Tab::new("https://b.test/") };
        state.open_tab(&space, kept, Section::Pinned, None, None).unwrap();
        state.spaces[0].active_tab = Some(first.clone());
        let mut tabs = Tabs::default();
        tabs.adopt(&mut state);
        let ids: Vec<String> = state.all_tabs().iter().map(|(_, tab)| tab.id.clone()).collect();
        assert!(ids.contains(&"t4".to_string()));
        assert!(ids.contains(&"t5".to_string()));
        assert_eq!(state.spaces[0].active_tab.as_deref(), Some("t5"));
        assert_eq!(tabs.next_id(), "t6");
        state.closed.push(orbweave_core::ClosedTab {
            tab: Tab { id: "t9".into(), ..Tab::new("https://c.test/") },
            space_id: space,
            section: Section::Today,
            folder: None,
            closed_ms: 0,
            index: None,
        });
        tabs.adopt(&mut state);
        assert_eq!(tabs.next_id(), "t10", "a reopened tab keeps its id, so nothing else may take it");
    }
}
