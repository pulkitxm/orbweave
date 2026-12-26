use std::collections::HashMap;

use orbweave_platform::{App, Parent, WebViewId};
use serde_json::{Value, json};

use super::util::host_of;
use crate::browser::Browser;
use crate::browser::tabs::{LiveTab, chrome_page, page_url};
use crate::browser::windows::present;
use crate::command::Caller;
use crate::commands::browse::lifecycle::wake_hidden;
use crate::commands::page::engine;
use crate::error::CommandError;

pub const WARNING_PAGE: &str = "warning.html";

struct Warning {
    url: String,
    held: LiveTab,
    previous: Option<(String, String)>,
}

#[derive(Default)]
pub struct Warnings {
    tabs: HashMap<String, Warning>,
}

impl std::fmt::Debug for Warnings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.tabs.keys()).finish()
    }
}

pub fn warned(browser: &Browser, tab: &str) -> bool {
    browser.env.warnings.tabs.contains_key(tab)
}

pub fn page(browser: &Browser, tab: &str) -> Option<String> {
    let warning = browser.env.warnings.tabs.get(tab)?;
    Some(format!("{WARNING_PAGE}#{}", host_of(&warning.url).unwrap_or_default()))
}

pub fn refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    let host = host_of(&browser.env.warnings.tabs.get(tab)?.url).unwrap_or_default();
    let message = format!("{host} is on a list of dangerous sites, so {tab} shows a warning that only a person can pass");
    Some(CommandError::denied(message).with_hint("ask_human"))
}

pub fn agent_refusal(browser: &Browser, caller: &Caller, tab: &str) -> Option<CommandError> {
    refusal(browser, tab).or_else(|| built_in_refusal(browser, tab)).filter(|_| caller.is_agent())
}

fn built_in_refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    chrome_page(&browser.tab_url(tab))?;
    Some(CommandError::denied(format!("{tab} shows one of the browser's own pages, which only a person can use")).with_hint("ask_human"))
}

pub fn script_refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    let (_, entry) = browser.state.find_tab(tab)?;
    let owned = entry.owner.is_some();
    refusal(browser, tab).filter(|_| owned || entry.background).or_else(|| built_in_refusal(browser, tab).filter(|_| owned))
}

pub fn blocked(browser: &mut Browser, app: &mut App, webview: WebViewId, url: &str) {
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return;
    };
    let Some((space, owner)) = browser.state.find_tab(&tab).map(|(space, entry)| (space.id.clone(), entry.owner.clone())) else {
        return;
    };
    let window = browser.windows.showing(&tab).map(|window| window.id);
    let host = browser.hosts.for_space(app, &space);
    let title = browser.tab_title(&tab);
    let Some(mut held) = browser.tabs.detach(&tab) else {
        return;
    };
    let waiters = held.take_waiters();
    app.stop(webview);
    app.set_visible(webview, false);
    app.reparent(webview, Parent::Host(host));
    held.parent = Parent::Host(host);
    held.end_load();
    let previous = held.page_url.clone().filter(|previous| previous != url && !previous.starts_with("about:")).map(|page| (page, title));
    if let Some(entry) = browser.state.find_tab_mut(&tab) {
        entry.url = url.to_owned();
        entry.favicon = None;
    }
    browser.env.warnings.tabs.insert(tab.clone(), Warning { url: url.to_owned(), held, previous });
    match window {
        Some(window) => present(browser, app, window),
        None => {
            wake_hidden(browser, app, &tab);
        }
    }
    let error = "the site is on a list of dangerous sites";
    browser.page.tab(&tab).last_navigation = Some(json!({ "url": url, "state": "failed", "error": error }));
    browser.events.emit("load_failed", json!({ "tab": tab, "url": url, "owner": owner, "error": error }));
    if let Some(refusal) = refusal(browser, &tab) {
        engine::fail_calls(browser, app, &tab, &refusal);
    }
    for waiter in waiters {
        waiter(browser, app, Err(error.to_owned()));
    }
    browser.changed();
}

pub fn dismiss(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(warning) = browser.env.warnings.tabs.remove(tab) else {
        return;
    };
    let window = browser.windows.showing(tab).map(|window| window.id);
    if let Some(page) = browser.tabs.detach(tab) {
        browser.windows.pages.retain(|webview| *webview != page.webview);
        app.destroy_webview(page.webview);
    }
    if let (Some(entry), Some((url, title))) = (browser.state.find_tab_mut(tab), warning.previous) {
        entry.url = url;
        entry.title = title;
    }
    browser.tabs.attach(tab, warning.held);
    if let Some(window) = window {
        present(browser, app, window);
    }
    browser.changed();
}

pub fn forget(browser: &mut Browser, app: &mut App, tab: &str) {
    if let Some(warning) = browser.env.warnings.tabs.remove(tab) {
        app.destroy_webview(warning.held.webview);
    }
}

pub fn go_back(browser: &mut Browser, app: &mut App, tab: &str) {
    let returns = browser.env.warnings.tabs.get(tab).is_some_and(|warning| warning.previous.is_some());
    if returns {
        dismiss(browser, app, tab);
    } else {
        browser.navigate_tab(app, tab, &page_url("start"));
    }
}

fn open_anyway(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(url) = browser.env.warnings.tabs.get(tab).map(|warning| warning.url.clone()) else {
        return;
    };
    let store = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()).and_then(|space| browser.space_store(&space));
    if let Some(store) = store {
        orbweave_platform::allow_dangerous_site(store, &url);
        browser.navigate_tab(app, tab, &url);
    }
}

pub fn on_choice(browser: &mut Browser, app: &mut App, webview: WebViewId, message: &Value) {
    let Some(tab) = browser.tabs.tab_of(webview).filter(|tab| warned(browser, tab)).map(str::to_owned) else {
        return;
    };
    match message.get("choice").and_then(Value::as_str) {
        Some("back") => go_back(browser, app, &tab),
        Some("open") => open_anyway(browser, app, &tab),
        _ => {}
    }
}
