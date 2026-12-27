use std::collections::HashMap;
use std::time::{Duration, Instant};

use orbweave_core::PageSettings;
use orbweave_platform::{App, UserScript, WebViewId, World};
use serde_json::{Value, json};

use super::vault_queue;
use super::vault_store::{Login, existing_login, never_saves, save_login, site_origin, stored_secret};
use crate::browser::Browser;
use crate::commands::browse::prompts;
use crate::commands::env::util::{eval, js_literal};
use crate::commands::env::{AGENT_HANDLER, js, push_config};
use crate::error::CommandError;

const LOGIN_WATCH: &str = include_str!("js/login_watch.js");
pub const HOLD: Duration = Duration::from_secs(120);
const NAME_HOLD: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(500);

struct EnteredName {
    origin: String,
    username: String,
    at: Instant,
}

struct Candidate {
    id: u64,
    login: Login,
    address: String,
    navigations: u64,
    sent_away: u64,
    settled: bool,
}

#[derive(Default)]
pub struct Logins {
    names: HashMap<String, EnteredName>,
    held: HashMap<String, Candidate>,
    next: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Wait,
    Drop,
    Offer,
}

#[derive(Debug, Clone, Copy, Default)]
struct PageStatus {
    ready: bool,
    field: bool,
    error: bool,
    failed: bool,
}

impl PageStatus {
    fn parse(value: &Value) -> PageStatus {
        let flag = |key: &str| value.get(key).and_then(Value::as_bool) == Some(true);
        PageStatus { ready: flag("ready"), field: flag("field"), error: flag("error"), failed: flag("failed") }
    }
}

struct Visit {
    address: String,
    navigations: u64,
    sent_away: u64,
}

impl Visit {
    fn of(browser: &Browser, tab: &str) -> Visit {
        Visit {
            address: browser.tab_url(tab),
            navigations: browser.page.tabs.get(tab).map_or(0, |state| state.navigations),
            sent_away: browser.tabs.live(tab).map_or(0, |live| live.sent_away),
        }
    }
}

fn path_of(address: &str) -> &str {
    address.split(['?', '#']).next().unwrap_or_default()
}

impl Logins {
    fn record(&mut self, settings: &PageSettings, tab: &str, origin: &str, visit: Visit, record: &Value, now: Instant) -> Option<u64> {
        let field = |key: &str| record.get(key).and_then(Value::as_str).unwrap_or_default();
        let (mut username, password) = (field("username").trim().to_owned(), field("password"));
        if password.is_empty() {
            if !username.is_empty() {
                self.names.insert(tab.to_owned(), EnteredName { origin: origin.to_owned(), username, at: now });
            }
            return None;
        }
        if username.is_empty() {
            username = self
                .names
                .get(tab)
                .filter(|name| name.origin == origin && now.duration_since(name.at) < NAME_HOLD)
                .map(|name| name.username.clone())
                .or_else(|| only_username(settings, origin))
                .unwrap_or_default();
        }
        self.next += 1;
        let login = Login { origin: origin.to_owned(), username, password: password.to_owned(), totp: None };
        let Visit { address, navigations, sent_away } = visit;
        let candidate = Candidate { id: self.next, login, address, navigations, sent_away, settled: false };
        self.held.insert(tab.to_owned(), candidate);
        Some(self.next)
    }

    fn holds(&self, tab: &str, id: u64) -> bool {
        self.held.get(tab).is_some_and(|candidate| candidate.id == id)
    }

    fn take(&mut self, tab: &str, id: u64) -> Option<Login> {
        if self.holds(tab, id) { self.held.remove(tab).map(|candidate| candidate.login) } else { None }
    }

    fn judge(&mut self, tab: &str, visit: &Visit, status: PageStatus) -> Verdict {
        let Some(candidate) = self.held.get_mut(tab) else {
            return Verdict::Drop;
        };
        if visit.sent_away != candidate.sent_away {
            return Verdict::Drop;
        }
        let moved = visit.navigations != candidate.navigations;
        if !status.ready || (status.field && !moved) {
            candidate.settled = false;
            return Verdict::Wait;
        }
        if moved && status.failed {
            return Verdict::Drop;
        }
        if status.field && (status.error || path_of(&visit.address) == path_of(&candidate.address)) {
            return Verdict::Drop;
        }
        if std::mem::replace(&mut candidate.settled, true) { Verdict::Offer } else { Verdict::Wait }
    }

    pub fn forget_tab(&mut self, tab: &str) {
        self.names.remove(tab);
        self.held.remove(tab);
    }
}

fn only_username(settings: &PageSettings, origin: &str) -> Option<String> {
    let mut known = settings.vault.iter().filter(|entry| site_origin(&entry.origin).as_deref() == Some(origin));
    let first = known.next()?;
    known.next().is_none().then(|| first.username.clone())
}

fn offer_kind(
    settings: &PageSettings,
    login: &Login,
    stored: impl FnOnce(&str) -> Result<Option<String>, CommandError>,
) -> Option<&'static str> {
    if !settings.save_passwords || never_saves(settings, &login.origin) {
        return None;
    }
    let Some(entry) = existing_login(settings, &login.origin, &login.username) else {
        return Some("save_password");
    };
    match stored(&entry.id) {
        Ok(known) if known.as_deref() == Some(login.password.as_str()) => None,
        _ => Some("update_password"),
    }
}

fn stored_password(id: &str) -> Result<Option<String>, CommandError> {
    stored_secret(id, "password")
}

fn watched(browser: &Browser, tab: &str) -> bool {
    browser.settings.page.save_passwords && browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.owner.is_none() && !entry.background)
}

fn shared_origin(addresses: &[Option<String>]) -> Option<String> {
    let mut origins = addresses.iter().flatten().map(|address| site_origin(address));
    let first = origins.next()??;
    origins.all(|origin| origin.as_ref() == Some(&first)).then_some(first)
}

pub fn page_origin(browser: &Browser, app: &App, tab: &str, webview: WebViewId) -> Option<String> {
    let committed = browser.page.tabs.get(tab).and_then(|state| state.last_navigation.as_ref()).and_then(|last| last.get("url"));
    let committed = committed.and_then(Value::as_str).map(str::to_owned);
    shared_origin(&[Some(browser.tab_url(tab)), app.url(webview), committed])
}

pub fn scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    if !watched(browser, tab) {
        return Vec::new();
    }
    let never: Vec<String> = browser.settings.page.never_save.iter().filter_map(|site| site_origin(site)).collect();
    let config = json!({ "channel": browser.env.channel, "handler": AGENT_HANDLER, "never": never });
    vec![UserScript { source: js::installer(LOGIN_WATCH, &config), world: World::Agent, all_frames: true }]
}

pub fn on_record(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId, record: &Value) {
    if !watched(browser, tab) {
        return;
    }
    let Some(origin) = page_origin(browser, app, tab, webview) else {
        return;
    };
    if never_saves(&browser.settings.page, &origin) {
        return;
    }
    let visit = Visit::of(browser, tab);
    let Some(id) = browser.browse.prompts.logins.record(&browser.settings.page, tab, &origin, visit, record, Instant::now()) else {
        return;
    };
    let holder = tab.to_owned();
    browser.timers.after(
        HOLD,
        Box::new(move |browser, _app| {
            browser.browse.prompts.logins.take(&holder, id);
        }),
    );
    check_later(browser, tab, id);
}

fn check_later(browser: &mut Browser, tab: &str, id: u64) {
    let tab = tab.to_owned();
    browser.timers.after(POLL, Box::new(move |browser, app| check(browser, app, tab, id)));
}

fn check(browser: &mut Browser, app: &mut App, tab: String, id: u64) {
    if !browser.browse.prompts.logins.holds(&tab, id) {
        return;
    }
    let Some(webview) = browser.tabs.webview(&tab) else {
        return browser.browse.prompts.logins.forget_tab(&tab);
    };
    check_later(browser, &tab, id);
    let asked = Visit::of(browser, &tab).navigations;
    let hook = js_literal(&json!(format!("{}:login", browser.env.channel)));
    let script = format!(
        "const probe = window[{hook}]; return JSON.stringify(typeof probe === \"function\" ? probe() : {{ ready: document.readyState !== \"loading\" }});"
    );
    eval(
        app,
        webview,
        World::Agent,
        &script,
        Box::new(move |browser, _app, result| {
            if !browser.browse.prompts.logins.holds(&tab, id) {
                return;
            }
            let visit = Visit::of(browser, &tab);
            let Some(status) = result.ok().filter(|_| visit.navigations == asked) else {
                return;
            };
            let verdict = browser.browse.prompts.logins.judge(&tab, &visit, PageStatus::parse(&status));
            if verdict == Verdict::Wait {
                return;
            }
            let login = browser.browse.prompts.logins.take(&tab, id);
            if verdict == Verdict::Offer
                && watched(browser, &tab)
                && let Some(login) = login
            {
                let settings = browser.settings.page.clone();
                vault_queue::read(
                    browser,
                    move || (offer_kind(&settings, &login, stored_password), login),
                    move |browser, _app, (kind, login)| {
                        let wanted = watched(browser, &tab) && !never_saves(&browser.settings.page, &login.origin);
                        if let Some(kind) = kind.filter(|_| wanted) {
                            prompts::offer_login(browser, &tab, kind, login, HOLD);
                        }
                    },
                );
            }
        }),
    );
}

pub fn save(browser: &mut Browser, login: Login, done: impl FnOnce(&mut Browser, &mut App, Result<(), CommandError>) + 'static) {
    vault_queue::change(browser, move |settings| save_login(settings, &login).map(|_| ()), done);
}

pub fn never_save(browser: &mut Browser, app: &mut App, origin: &str) {
    if never_saves(&browser.settings.page, origin) {
        return;
    }
    browser.settings.page.never_save.push(origin.to_owned());
    browser.changed();
    for tab in browser.tabs.live_ids() {
        push_config(browser, app, &tab);
    }
}

#[cfg(test)]
mod tests {
    use orbweave_core::VaultEntry;

    use super::*;

    const SITE: &str = "https://example.com";

    fn settings(usernames: &[&str]) -> PageSettings {
        let vault = usernames
            .iter()
            .enumerate()
            .map(|(index, username)| VaultEntry {
                id: format!("c{index}"),
                origin: SITE.into(),
                username: (*username).into(),
                totp: false,
                last_used_ms: None,
            })
            .collect();
        PageSettings { vault, ..PageSettings::default() }
    }

    fn visit(path: &str, navigations: u64) -> Visit {
        Visit { address: format!("{SITE}{path}"), navigations, sent_away: 0 }
    }

    fn entered(username: &str, password: &str) -> Value {
        json!({ "ow": "env", "k": "login", "username": username, "password": password })
    }

    fn holding() -> Logins {
        let mut logins = Logins::default();
        let id = logins.record(&settings(&[]), "t1", SITE, visit("/login?next=1", 1), &entered("ada", "pw-one"), Instant::now());
        assert!(id.is_some_and(|id| logins.holds("t1", id)));
        logins
    }

    fn login(username: &str, password: &str) -> Login {
        Login { origin: SITE.into(), username: username.into(), password: password.into(), totp: None }
    }

    const GONE: PageStatus = PageStatus { ready: true, field: false, error: false, failed: false };
    const SHOWN: PageStatus = PageStatus { ready: true, field: true, error: false, failed: false };
    const REFUSED: PageStatus = PageStatus { ready: true, field: true, error: true, failed: false };

    #[test]
    fn a_sign_in_that_loads_another_page_is_offered_once_the_page_settles() {
        let mut logins = holding();
        assert_eq!(logins.judge("t1", &visit("/home", 2), PageStatus::default()), Verdict::Wait);
        assert_eq!(logins.judge("t1", &visit("/home", 2), GONE), Verdict::Wait);
        assert_eq!(logins.judge("t1", &visit("/home", 2), GONE), Verdict::Offer);
    }

    #[test]
    fn a_sign_in_without_a_load_is_offered_when_the_field_stays_away() {
        let mut logins = holding();
        assert_eq!(logins.judge("t1", &visit("/login", 1), SHOWN), Verdict::Wait);
        assert_eq!(logins.judge("t1", &visit("/login", 1), GONE), Verdict::Wait);
        assert_eq!(logins.judge("t1", &visit("/login", 1), REFUSED), Verdict::Wait);
        assert_eq!(logins.judge("t1", &visit("/login", 1), GONE), Verdict::Wait);
        assert_eq!(logins.judge("t1", &visit("/login", 1), GONE), Verdict::Offer);
    }

    #[test]
    fn a_refused_sign_in_is_dropped_after_the_load() {
        assert_eq!(holding().judge("t1", &visit("/session", 2), REFUSED), Verdict::Drop);
        assert_eq!(holding().judge("t1", &visit("/login?failed", 2), SHOWN), Verdict::Drop);
        assert_eq!(holding().judge("t1", &visit("/session", 2), PageStatus { failed: true, ..GONE }), Verdict::Drop);
    }

    #[test]
    fn a_sign_in_without_an_answer_is_dropped_when_the_tab_is_sent_elsewhere() {
        let mut logins = holding();
        let elsewhere = Visit { sent_away: 1, ..visit("/home", 2) };
        assert_eq!(logins.judge("t1", &elsewhere, PageStatus::default()), Verdict::Drop);
        assert_eq!(logins.judge("t1", &elsewhere, GONE), Verdict::Drop);
    }

    #[test]
    fn a_name_from_an_earlier_step_of_the_same_site_is_used() {
        let mut logins = Logins::default();
        let (none, now) = (settings(&[]), Instant::now());
        assert_eq!(logins.record(&none, "t1", SITE, visit("/name", 1), &entered(" ada ", ""), now), None);
        let username = |logins: &mut Logins, tab: &str, origin: &str, at: Instant| {
            let id = logins.record(&none, tab, origin, visit("/password", 2), &entered("", "pw-one"), at).expect("a candidate");
            logins.take(tab, id).expect("a login").username
        };
        assert_eq!(username(&mut logins, "t1", SITE, now), "ada");
        assert_eq!(username(&mut logins, "t2", SITE, now), "");
        assert_eq!(username(&mut logins, "t1", "https://other.test", now), "");
        assert_eq!(username(&mut logins, "t1", SITE, now + NAME_HOLD), "");
    }

    #[test]
    fn a_nameless_change_goes_to_the_only_saved_login() {
        assert_eq!(only_username(&settings(&["ada"]), SITE).as_deref(), Some("ada"));
        assert_eq!(only_username(&settings(&["ada", "grace"]), SITE), None);
        assert_eq!(only_username(&settings(&["ada"]), "https://other.test"), None);
    }

    #[test]
    fn a_newer_sign_in_replaces_the_held_one_and_closing_the_tab_forgets_it() {
        let mut logins = holding();
        let first = logins.next;
        let second = logins.record(&settings(&[]), "t1", SITE, visit("/login", 1), &entered("ada", "pw-two"), Instant::now());
        assert!(!logins.holds("t1", first));
        assert!(logins.take("t1", first).is_none());
        assert!(second.is_some_and(|id| logins.holds("t1", id)));
        logins.forget_tab("t1");
        assert!(logins.held.is_empty() && logins.names.is_empty());
    }

    #[test]
    fn only_new_or_changed_logins_are_offered() {
        let known = settings(&["ada"]);
        let stored = |_: &str| Ok(Some("pw-one".to_owned()));
        assert_eq!(offer_kind(&known, &login("grace", "pw-one"), stored), Some("save_password"));
        assert_eq!(offer_kind(&known, &login("ada", "pw-two"), stored), Some("update_password"));
        assert_eq!(offer_kind(&known, &login("ada", "pw-one"), stored), None);
        let unreadable = |_: &str| Err(CommandError::new(crate::error::ErrorCode::NeedsHuman, "the keyring did not answer"));
        assert_eq!(offer_kind(&known, &login("ada", "pw-two"), unreadable), Some("update_password"));
        let never = PageSettings { never_save: vec![SITE.into()], ..settings(&[]) };
        assert_eq!(offer_kind(&never, &login("ada", "pw-one"), stored), None);
        let off = PageSettings { save_passwords: false, ..settings(&[]) };
        assert_eq!(offer_kind(&off, &login("ada", "pw-one"), stored), None);
    }

    #[test]
    fn the_site_needs_every_record_of_the_browser_to_agree() {
        let at = |address: &str| Some(address.to_owned());
        assert_eq!(shared_origin(&[at("https://example.com/a"), at("https://example.com/b"), None]).as_deref(), Some(SITE));
        assert_eq!(shared_origin(&[at("https://other.test/"), at("https://example.com/")]), None);
        assert_eq!(shared_origin(&[at("file:///etc/hosts"), at("https://example.com/")]), None);
        assert_eq!(shared_origin(&[None]), None);
    }

    #[test]
    fn the_watcher_is_an_installer_that_checks_every_event() {
        assert!(LOGIN_WATCH.starts_with("(function (config) {") && LOGIN_WATCH.trim_end().ends_with("})"));
        assert_eq!(LOGIN_WATCH.matches("isTrusted").count(), 3);
    }
}
