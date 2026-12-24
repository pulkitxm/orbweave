use std::collections::HashMap;

use orbweave_core::{Node, Section, State, Tab, store_key_bytes};
use orbweave_platform::{App, Content, Event, Parent, Rect, Store, WebViewId, WebViewOptions, World};

use super::Browser;
use crate::commands::{env, page};
use crate::error::{CommandError, ErrorCode};

pub type LoadWaiter = Box<dyn FnOnce(&mut Browser, &mut App, Result<String, String>)>;

pub struct LiveTab {
    pub webview: WebViewId,
    pub parent: Parent,
    pub loading: bool,
    pub progress: f64,
    pub audible: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    waiters: Vec<LoadWaiter>,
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
        let highest = state.all_tabs().iter().filter_map(|(_, tab)| short_number(&tab.id)).max().unwrap_or(0);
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

    fn insert(&mut self, tab: String, live: LiveTab) {
        self.by_webview.insert(live.webview, tab.clone());
        self.live.insert(tab, live);
    }

    fn remove(&mut self, tab: &str) -> Option<LiveTab> {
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

    pub fn wake_tab(&mut self, app: &mut App, tab: &str, parent: Parent, frame: Rect) -> Option<WebViewId> {
        if let Some(webview) = self.tabs.webview(tab) {
            return Some(webview);
        }
        let (space, entry) = self.state.find_tab(tab)?;
        let space_id = space.id.clone();
        let url = entry.url.clone();
        let store = self.space_store(&space_id)?;
        let mut user_scripts = page::user_scripts(self, tab);
        user_scripts.extend(env::user_scripts(self, tab));
        let webview = app.create_webview(WebViewOptions {
            parent,
            frame,
            store,
            content: Content::Url(url),
            user_scripts,
            transparent: false,
            agent: matches!(parent, Parent::Host(_)),
            user_agent: self.settings.general.user_agent.clone(),
        });
        self.tabs.insert(
            tab.to_owned(),
            LiveTab {
                webview,
                parent,
                loading: true,
                progress: 0.0,
                audible: false,
                can_go_back: false,
                can_go_forward: false,
                waiters: Vec::new(),
            },
        );
        env::on_webview(self, app, tab, webview);
        Some(webview)
    }

    pub fn close_tab(&mut self, app: &mut App, tab: &str) -> Result<(), CommandError> {
        if self.state.find_tab(tab).is_none() {
            return Err(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
        }
        if let Some(mut live) = self.tabs.remove(tab) {
            app.destroy_webview(live.webview);
            for waiter in std::mem::take(&mut live.waiters) {
                waiter(self, app, Err("the tab was closed".into()));
            }
        }
        self.state.close_tab(tab);
        self.agents.forget_tab(tab);
        self.changed();
        Ok(())
    }

    pub fn release_webview(&mut self, app: &mut App, tab: &str) {
        if let Some(mut live) = self.tabs.remove(tab) {
            app.destroy_webview(live.webview);
            for waiter in std::mem::take(&mut live.waiters) {
                waiter(self, app, Err("the tab went to sleep".into()));
            }
        }
        self.changed();
    }

    pub fn when_loaded(&mut self, app: &mut App, tab: &str, waiter: LoadWaiter) {
        match self.tabs.live_mut(tab) {
            Some(live) if live.loading => live.waiters.push(waiter),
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

fn settle(browser: &mut Browser, app: &mut App, tab: &str, result: Result<String, String>) {
    let waiters = match browser.tabs.live_mut(tab) {
        Some(live) => {
            live.loading = false;
            std::mem::take(&mut live.waiters)
        }
        None => Vec::new(),
    };
    for waiter in waiters {
        waiter(browser, app, result.clone());
    }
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
    match event {
        Event::NavigationStarted { .. } => {
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.loading = true;
                live.progress = 0.0;
            }
        }
        Event::NavigationCommitted { url, .. } | Event::UrlChanged { url, .. } => {
            if let Some(entry) = browser.state.find_tab_mut(&tab) {
                entry.url = url.clone();
            }
        }
        Event::TitleChanged { title, .. } => {
            if let Some(entry) = browser.state.find_tab_mut(&tab) {
                entry.title = title.clone();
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
            if let Some(entry) = browser.state.find_tab_mut(&tab) {
                entry.url = url.clone();
            }
            let (back, forward) = (app.can_go_back(webview), app.can_go_forward(webview));
            if let Some(live) = browser.tabs.live_mut(&tab) {
                live.progress = 1.0;
                live.can_go_back = back;
                live.can_go_forward = forward;
            }
            let url = url.clone();
            app.eval(
                webview,
                World::Page,
                "return document.title;",
                Box::new(move |app, title| {
                    super::with(app, move |browser, app| {
                        if let Ok(title) = title
                            && let Some(entry) = browser.state.find_tab_mut(&tab)
                        {
                            entry.title = title;
                        }
                        browser.changed();
                        settle(browser, app, &tab, Ok(url));
                    });
                }),
            );
            browser.changed();
            return;
        }
        Event::LoadFailed { error, .. } => settle(browser, app, &tab, Err(error.clone())),
        _ => {}
    }
    browser.changed();
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
