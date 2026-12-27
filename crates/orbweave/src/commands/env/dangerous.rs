use std::collections::HashMap;

use orbweave_platform::{App, CertificateFault, Parent, WebViewId, World};
use serde_json::{Value, json};

use super::util::host_of;
use crate::browser::Browser;
use crate::browser::tabs::{LiveTab, chrome_page, page_url};
use crate::browser::windows::present;
use crate::command::Caller;
use crate::commands::browse::lifecycle::wake_hidden;
use crate::commands::page::{engine, stopped};
use crate::error::{CommandError, ErrorCode};

pub const WARNING_PAGE: &str = "warning.html";
pub const CERTIFICATE_PAGE: &str = "certificate.html";

enum Reason {
    Dangerous,
    Certificate(Vec<CertificateFault>),
}

impl Reason {
    fn error(&self) -> String {
        let said = |fault: &CertificateFault| match fault {
            CertificateFault::Expired => "the certificate of the site has expired",
            CertificateFault::WrongName => "the certificate of the site is for another address",
            CertificateFault::NotTrusted => "the certificate of the site is not trusted",
            CertificateFault::ClockWrong => "the certificate of the site is not valid yet, or the clock of this computer is wrong",
        };
        match self {
            Self::Dangerous => "the site is on a list of dangerous sites".to_owned(),
            Self::Certificate(faults) => faults.iter().map(said).collect::<Vec<_>>().join("; "),
        }
    }
}

struct Warning {
    url: String,
    reason: Reason,
    held: LiveTab,
    died: bool,
    previous: Option<(String, String)>,
}

#[derive(Default)]
pub struct Warnings {
    tabs: HashMap<String, Warning>,
    returning: HashMap<WebViewId, String>,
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
    Some(match &warning.reason {
        Reason::Dangerous => format!("{WARNING_PAGE}#{}", host_of(&warning.url).unwrap_or_default()),
        Reason::Certificate(faults) => {
            let names: Vec<&str> = faults.iter().map(|fault| fault.name()).collect();
            format!("{CERTIFICATE_PAGE}#{};{}", names.join(","), warning.url)
        }
    })
}

pub fn refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    stopped::refusal(browser, tab).or_else(|| warning_refusal(browser, tab))
}

fn warning_refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    let warning = browser.env.warnings.tabs.get(tab)?;
    let host = host_of(&warning.url).unwrap_or_default();
    if let Reason::Certificate(_) = warning.reason {
        let message = format!("{host} did not open in {tab}: {}", warning.reason.error());
        return Some(CommandError::new(ErrorCode::NavigationFailed, message).with_hint("navigate"));
    }
    let message = format!("{host} is on a list of dangerous sites, so {tab} shows a warning that only a person can pass");
    Some(CommandError::denied(message).with_hint("ask_human"))
}

pub fn agent_refusal(browser: &Browser, caller: &Caller, tab: &str) -> Option<CommandError> {
    let refused = || warning_refusal(browser, tab).or_else(|| built_in_refusal(browser, tab)).filter(|_| caller.is_agent());
    stopped::refusal(browser, tab).or_else(refused)
}

pub fn built_in_refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    chrome_page(&browser.tab_url(tab))?;
    Some(CommandError::denied(format!("{tab} shows one of the browser's own pages, which page commands cannot use")).with_hint("ask_human"))
}

pub fn script_refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    let (_, entry) = browser.state.find_tab(tab)?;
    let owned = entry.owner.is_some();
    let warning = || warning_refusal(browser, tab).filter(|_| owned || entry.background);
    stopped::refusal(browser, tab).or_else(warning).or_else(|| built_in_refusal(browser, tab).filter(|_| owned))
}

pub fn blocked(browser: &mut Browser, app: &mut App, webview: WebViewId, url: &str) {
    replace(browser, app, webview, url, Reason::Dangerous);
}

pub fn distrusted(browser: &mut Browser, app: &mut App, webview: WebViewId, url: &str, faults: Vec<CertificateFault>) {
    replace(browser, app, webview, url, Reason::Certificate(faults));
}

fn replace(browser: &mut Browser, app: &mut App, webview: WebViewId, url: &str, reason: Reason) {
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
    let error = reason.error();
    browser.env.warnings.tabs.insert(tab.clone(), Warning { url: url.to_owned(), reason, held, died: false, previous });
    match window {
        Some(window) => present(browser, app, window),
        None => {
            wake_hidden(browser, app, &tab);
        }
    }
    browser.page.tab(&tab).last_navigation = Some(json!({ "url": url, "state": "failed", "error": error }));
    browser.events.emit("load_failed", json!({ "tab": tab, "url": url, "owner": owner, "error": error }));
    if let Some(refusal) = refusal(browser, &tab) {
        engine::fail_calls(browser, app, &tab, &refusal);
    }
    for waiter in waiters {
        waiter(browser, app, Err(error.clone()));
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

pub fn held_ended(browser: &mut Browser, webview: WebViewId) {
    if let Some(warning) = browser.env.warnings.tabs.values_mut().find(|warning| warning.held.webview == webview) {
        warning.died = true;
    }
}

pub fn found_dead(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId) -> bool {
    let returning = browser.env.warnings.returning.remove(&webview);
    returning.is_some_and(|url| browser.navigate_tab(app, tab, &url))
}

pub fn go_back(browser: &mut Browser, app: &mut App, tab: &str) {
    let warning = browser.env.warnings.tabs.get(tab);
    let returns = warning.and_then(|warning| Some((warning.held.webview, warning.url.clone(), warning.died, warning.previous.clone()?.0)));
    if let Some((webview, url, died, previous)) = returns {
        dismiss(browser, app, tab);
        if died {
            browser.navigate_tab(app, tab, &previous);
        } else {
            app.leave_failed_page(webview, &url);
            browser.env.warnings.returning.insert(webview, previous);
            let answered = move |app: &mut App, result: Result<String, String>| {
                crate::browser::with(app, move |browser, _| {
                    if result.is_ok() {
                        browser.env.warnings.returning.remove(&webview);
                    }
                });
            };
            app.eval(webview, World::Agent, "return true;", Box::new(answered));
        }
    } else {
        browser.navigate_tab(app, tab, &page_url("start"));
    }
}

pub fn try_again(browser: &mut Browser, app: &mut App, tab: &str) -> bool {
    let warning = browser.env.warnings.tabs.get(tab).filter(|warning| matches!(warning.reason, Reason::Certificate(_)));
    let Some(url) = warning.map(|warning| warning.url.clone()) else {
        return false;
    };
    browser.navigate_tab(app, tab, &url)
}

fn open_anyway(browser: &mut Browser, app: &mut App, tab: &str) {
    let warning = browser.env.warnings.tabs.get(tab).filter(|warning| matches!(warning.reason, Reason::Dangerous));
    let Some(url) = warning.map(|warning| warning.url.clone()) else {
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
        Some("retry") => {
            try_again(browser, app, &tab);
        }
        _ => {}
    }
}
