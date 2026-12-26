use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::types::WebViewId;

pub(crate) const ANSWER_LIMIT: Duration = Duration::from_secs(4);
pub(crate) const SCRIPT: &str = include_str!("https_upgrade.js");
const LOCAL_ZONES: &[&str] = &["local", "test", "localhost", "internal", "onion"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Entry {
    #[default]
    New,
    Replace,
}

impl Entry {
    pub(crate) fn parse(answer: &str) -> Option<Self> {
        match answer {
            "push" => Some(Self::New),
            "replace" => Some(Self::Replace),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Load {
    pub address: String,
    pub referrer: Option<String>,
    pub entry: Entry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Secure {
    pub number: u64,
    pub load: Load,
}

struct Attempt {
    number: u64,
    host: String,
    plain: Load,
    started: bool,
    answered: bool,
}

#[derive(Default)]
struct View {
    attempt: Option<Attempt>,
    tried: Vec<String>,
    opening: bool,
    untouched: bool,
    moving: bool,
    fell_back: Option<String>,
}

#[derive(Default)]
pub(crate) struct Upgrades {
    insecure: HashSet<String>,
    views: HashMap<WebViewId, View>,
    last: u64,
}

thread_local! {
    static UPGRADES: RefCell<Upgrades> = RefCell::new(Upgrades::default());
}

pub(crate) fn upgrades<R>(act: impl FnOnce(&mut Upgrades) -> R) -> R {
    UPGRADES.with_borrow_mut(act)
}

fn upgradable_host(url: &str) -> Option<String> {
    let scheme = url.get(..7)?;
    if !scheme.eq_ignore_ascii_case("http://") {
        return None;
    }
    let authority = url[7..].split(['/', '?', '#', '\\']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let plain = |letter: char| !letter.is_ascii() || letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | '.');
    let (name, zone) = host.rsplit_once('.')?;
    let numeric = !zone.chars().any(char::is_alphabetic) || zone.starts_with("0x");
    let public = !name.is_empty() && !numeric && !LOCAL_ZONES.contains(&zone) && host.chars().all(plain);
    public.then(|| host.to_owned())
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn webkit_failure_counts(domain: &str, code: i32) -> bool {
    const CANCELLED: i32 = 302;
    domain != "WebKitPolicyError" && (domain != "WebKitNetworkError" || code != CANCELLED)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn answer_counts_as_failure(status: u32, readable: bool) -> bool {
    matches!(status, 502..=504) || (status >= 400 && !readable)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn webview2_failure_counts(status: i32, http: i32) -> bool {
    const CANCELED: i32 = 14;
    const SIGN_IN_NEEDED: i32 = 17;
    const PROXY_SIGN_IN_NEEDED: i32 = 18;
    http == 0 && !matches!(status, CANCELED | SIGN_IN_NEEDED | PROXY_SIGN_IN_NEEDED)
}

impl Upgrades {
    fn begin(&mut self, id: WebViewId, host: String, plain: Load) -> Secure {
        self.last += 1;
        let number = self.last;
        let secure = Load { address: format!("https://{}", &plain.address[7..]), ..plain.clone() };
        let view = self.views.entry(id).or_default();
        view.tried.push(host.clone());
        view.fell_back = None;
        view.attempt = Some(Attempt { number, host, plain, started: false, answered: false });
        Secure { number, load: secure }
    }

    pub(crate) fn open(&mut self, id: WebViewId, address: &str, enabled: bool) -> Option<Secure> {
        self.views.insert(id, View { opening: true, ..View::default() });
        let host = upgradable_host(address).filter(|host| enabled && !self.insecure.contains(host))?;
        Some(self.begin(id, host, Load { address: address.to_owned(), ..Load::default() }))
    }

    pub(crate) fn open_untouched(&mut self, id: WebViewId) {
        self.views.insert(id, View { opening: true, untouched: true, ..View::default() });
    }

    pub(crate) fn user_acted(&mut self, id: WebViewId) {
        if let Some(view) = self.views.get_mut(&id)
            && view.attempt.as_ref().is_none_or(|attempt| attempt.started)
        {
            view.tried.clear();
        }
    }

    pub(crate) fn applies_to(&self, address: &str, enabled: bool) -> bool {
        enabled && upgradable_host(address).is_some_and(|host| !self.insecure.contains(&host))
    }

    pub(crate) fn follow(&mut self, id: WebViewId, load: Load, enabled: bool) -> Option<Secure> {
        let view = self.views.entry(id).or_default();
        if view.opening {
            return None;
        }
        view.untouched = false;
        self.step(id, load, enabled)
    }

    pub(crate) fn redirect(&mut self, id: WebViewId, mut load: Load, enabled: bool) -> Option<Secure> {
        let view = self.views.entry(id).or_default();
        if view.untouched {
            return None;
        }
        if let Some(attempt) = &view.attempt {
            load.entry = attempt.plain.entry;
        }
        self.step(id, load, enabled)
    }

    fn step(&mut self, id: WebViewId, load: Load, enabled: bool) -> Option<Secure> {
        let host = upgradable_host(&load.address).filter(|host| enabled && !self.insecure.contains(host))?;
        let view = self.views.entry(id).or_default();
        if view.tried.contains(&host) {
            view.attempt = None;
            self.insecure.insert(host);
            return None;
        }
        Some(self.begin(id, host, load))
    }

    pub(crate) fn started(&mut self, id: WebViewId) {
        let view = self.views.entry(id).or_default();
        view.opening = false;
        view.moving = true;
        view.attempt.take_if(|attempt| attempt.started);
        if let Some(attempt) = &mut view.attempt {
            attempt.started = true;
        }
    }

    pub(crate) fn answered(&mut self, id: WebViewId) {
        if let Some(attempt) = self.views.get_mut(&id).and_then(|view| view.attempt.as_mut()) {
            attempt.answered = true;
        }
    }

    pub(crate) fn arrived(&mut self, id: WebViewId) {
        if let Some(view) = self.views.get_mut(&id) {
            view.attempt = None;
            view.fell_back = None;
            view.moving = false;
        }
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn moving(&self, id: WebViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.moving)
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn untouched(&self, id: WebViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.untouched)
    }

    pub(crate) fn running(&self, id: WebViewId) -> Option<u64> {
        self.views.get(&id)?.attempt.as_ref().filter(|attempt| attempt.started).map(|attempt| attempt.number)
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn waiting(&mut self, id: WebViewId, number: u64) -> Option<&mut Load> {
        let attempt = self.views.get_mut(&id)?.attempt.as_mut()?;
        (attempt.number == number && !attempt.started).then_some(&mut attempt.plain)
    }

    pub(crate) fn falling_back(&self, id: WebViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.fell_back.is_some())
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn superseded(&self, id: WebViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.fell_back.is_some() || view.attempt.is_some())
    }

    fn take(&mut self, id: WebViewId, number: u64, wanted: impl Fn(&Attempt) -> bool) -> Option<Attempt> {
        self.views.get_mut(&id)?.attempt.take_if(|attempt| attempt.number == number && wanted(attempt))
    }

    pub(crate) fn cancelled(&mut self, id: WebViewId, number: u64) {
        self.take(id, number, |_| true);
    }

    fn fall_back(&mut self, id: WebViewId, attempt: Attempt) -> Load {
        self.insecure.insert(attempt.host.clone());
        self.views.entry(id).or_default().fell_back = Some(attempt.host);
        attempt.plain
    }

    pub(crate) fn failed(&mut self, id: WebViewId, number: Option<u64>) -> Option<Load> {
        if let Some(attempt) = number.and_then(|number| self.take(id, number, |_| true)) {
            return Some(self.fall_back(id, attempt));
        }
        if let Some(host) = self.views.get_mut(&id).and_then(|view| view.fell_back.take()) {
            self.insecure.remove(&host);
        }
        None
    }

    pub(crate) fn timed_out(&mut self, id: WebViewId, number: u64) -> Option<Load> {
        let attempt = self.take(id, number, |attempt| !attempt.answered)?;
        Some(self.fall_back(id, attempt))
    }

    pub(crate) fn forget(&mut self, id: WebViewId) {
        self.views.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAB: WebViewId = WebViewId(1);
    const OTHER_TAB: WebViewId = WebViewId(2);

    fn load(address: &str) -> Load {
        Load { address: address.to_owned(), ..Load::default() }
    }

    fn address(secure: Option<Secure>) -> Option<String> {
        secure.map(|secure| secure.load.address)
    }

    fn opened(upgrades: &mut Upgrades, url: &str) -> u64 {
        let secure = upgrades.open(TAB, url, true).unwrap_or_else(|| panic!("{url} is upgraded"));
        upgrades.started(TAB);
        secure.number
    }

    #[test]
    fn public_names_on_the_default_port_are_upgraded() {
        let mut upgrades = Upgrades::default();
        for (from, to) in [
            ("http://example.com/", "https://example.com/"),
            ("HTTP://Shop.Example.com", "https://Shop.Example.com"),
            ("http://example.com./a?b=http://x#c", "https://example.com./a?b=http://x#c"),
            ("http://user@example.com/", "https://user@example.com/"),
            ("http://example.com?q=a:b", "https://example.com?q=a:b"),
            ("http://b\u{fc}cher.example/", "https://b\u{fc}cher.example/"),
            ("http://test.example.com/", "https://test.example.com/"),
        ] {
            assert_eq!(address(upgrades.open(TAB, from, true)).as_deref(), Some(to), "{from}");
        }
    }

    #[test]
    fn local_and_unusual_addresses_are_never_touched() {
        let mut upgrades = Upgrades::default();
        for url in [
            "https://example.com/",
            "about:blank",
            "",
            "http://",
            "http:///path",
            "http://.com/",
            "http://localhost/",
            "http://LOCALHOST./",
            "http://intranet/",
            "http://127.0.0.1/",
            "http://10.0.0.1./",
            "http://127.1/",
            "http://1.0x7f/",
            "http://[::1]/",
            "http://[2001:db8::1.2.3.4]/",
            "http://printer.local/",
            "http://shop.test/",
            "http://app.localhost/",
            "http://db.internal/",
            "http://hidden.ONION/",
            "http://hidden.onion./",
            "http://example.com:80/",
            "http://example.com:8080/",
            "http://example.com:/",
            "http://user:pass@example.com:81/",
            "http://%31%32%37.example.com/",
            "http://exa mple.com/",
        ] {
            assert_eq!(upgrades.open(TAB, url, true), None, "{url}");
            assert!(!upgrades.applies_to(url, true), "{url}");
        }
    }

    #[test]
    fn nothing_is_upgraded_while_the_setting_is_off() {
        let mut upgrades = Upgrades::default();
        assert_eq!(upgrades.open(TAB, "http://example.com/", false), None);
        upgrades.started(TAB);
        assert_eq!(upgrades.follow(TAB, load("http://example.com/"), false), None);
        assert_eq!(upgrades.redirect(TAB, load("http://example.com/"), false), None);
        assert!(!upgrades.applies_to("http://example.com/", false));
        assert!(upgrades.applies_to("http://example.com/", true));
    }

    #[test]
    fn an_attempt_reported_as_a_user_action_is_not_repeated() {
        let mut upgrades = Upgrades::default();
        assert!(upgrades.open(TAB, "http://bounce.example.com/", true).is_some());
        upgrades.user_acted(TAB);
        upgrades.started(TAB);
        assert_eq!(upgrades.redirect(TAB, load("http://bounce.example.com/"), true), None);
        assert!(!upgrades.applies_to("http://bounce.example.com/", true));
    }

    #[test]
    fn a_failure_opens_http_once_and_is_remembered_in_every_tab() {
        let mut upgrades = Upgrades::default();
        let number = opened(&mut upgrades, "http://example.com/a");
        assert_eq!(upgrades.failed(TAB, Some(number)), Some(load("http://example.com/a")));
        upgrades.started(TAB);
        upgrades.arrived(TAB);
        assert_eq!(upgrades.open(TAB, "http://EXAMPLE.com/b", true), None);
        assert_eq!(upgrades.open(OTHER_TAB, "http://example.com/", true), None);
        assert!(upgrades.open(OTHER_TAB, "http://www.example.com/", true).is_some());
    }

    #[test]
    fn a_host_that_fails_on_http_too_is_tried_again() {
        let mut upgrades = Upgrades::default();
        let number = opened(&mut upgrades, "http://example.com/");
        assert!(upgrades.failed(TAB, Some(number)).is_some());
        upgrades.started(TAB);
        assert_eq!(upgrades.failed(TAB, upgrades.running(TAB)), None);
        assert!(upgrades.open(TAB, "http://example.com/", true).is_some());
    }

    #[test]
    fn only_silence_times_out() {
        let mut upgrades = Upgrades::default();
        let first = opened(&mut upgrades, "http://example.com/");
        upgrades.answered(TAB);
        assert_eq!(upgrades.timed_out(TAB, first), None);
        assert_eq!(upgrades.failed(TAB, Some(first)), Some(load("http://example.com/")), "a later failure still counts");

        let arrived = opened(&mut upgrades, "http://a.example.com/");
        upgrades.arrived(TAB);
        assert_eq!(upgrades.timed_out(TAB, arrived), None);
        assert_eq!(upgrades.failed(TAB, Some(arrived)), None, "a page that arrived does not fall back");

        let old = opened(&mut upgrades, "http://b.example.com/");
        let silent = opened(&mut upgrades, "http://b.example.com/");
        assert_eq!(upgrades.timed_out(TAB, old), None);
        assert_eq!(upgrades.timed_out(TAB, silent), Some(load("http://b.example.com/")));
        assert_eq!(upgrades.timed_out(TAB, silent), None);
    }

    #[test]
    fn a_cancelled_attempt_is_neither_a_failure_nor_remembered() {
        let mut upgrades = Upgrades::default();
        let old = opened(&mut upgrades, "http://example.com/");
        let secure = upgrades.open(TAB, "http://example.com/", true);
        assert_eq!(upgrades.running(TAB), None, "the new attempt has not started");
        upgrades.cancelled(TAB, old);
        upgrades.started(TAB);
        assert_eq!(upgrades.running(TAB), secure.map(|secure| secure.number));
        let number = upgrades.running(TAB).unwrap_or_default();
        upgrades.cancelled(TAB, number);
        assert_eq!(upgrades.failed(TAB, Some(number)), None);
        assert!(upgrades.open(TAB, "http://example.com/", true).is_some());
    }

    #[test]
    fn a_site_that_sends_https_back_to_http_loads() {
        let mut upgrades = Upgrades::default();
        opened(&mut upgrades, "http://example.com/");
        assert_eq!(upgrades.redirect(TAB, load("http://example.com/"), true), None);
        assert_eq!(upgrades.running(TAB), None);
        assert_eq!(upgrades.open(TAB, "http://example.com/", true), None);

        opened(&mut upgrades, "http://a.example.com/");
        upgrades.arrived(TAB);
        assert_eq!(upgrades.follow(TAB, load("http://a.example.com/home"), true), None, "a script sent the page back");
        assert_eq!(upgrades.open(TAB, "http://a.example.com/", true), None);
    }

    #[test]
    fn a_loop_over_several_hosts_ends() {
        let mut upgrades = Upgrades::default();
        opened(&mut upgrades, "http://example.com/");
        assert_eq!(address(upgrades.redirect(TAB, load("http://www.example.com/"), true)).as_deref(), Some("https://www.example.com/"));
        upgrades.started(TAB);
        assert_eq!(upgrades.redirect(TAB, load("http://example.com/"), true), None);
        assert_eq!(upgrades.redirect(TAB, load("http://www.example.com/"), true), None);
    }

    #[test]
    fn a_link_the_person_clicks_is_upgraded_again() {
        let mut upgrades = Upgrades::default();
        opened(&mut upgrades, "http://example.com/");
        upgrades.arrived(TAB);
        upgrades.user_acted(TAB);
        assert_eq!(address(upgrades.follow(TAB, load("http://example.com/next"), true)).as_deref(), Some("https://example.com/next"));
    }

    #[test]
    fn loads_with_their_own_headers_are_left_alone_through_redirects() {
        let mut upgrades = Upgrades::default();
        upgrades.open_untouched(TAB);
        assert_eq!(upgrades.follow(TAB, load("http://example.com/"), true), None);
        upgrades.started(TAB);
        assert_eq!(upgrades.redirect(TAB, load("http://www.example.com/"), true), None);
        upgrades.arrived(TAB);
        assert!(upgrades.follow(TAB, load("http://example.com/next"), true).is_some());
    }

    #[test]
    fn referrer_and_history_entry_survive_the_fallback() {
        let mut upgrades = Upgrades::default();
        let plain = Load { address: "http://example.com/".into(), referrer: Some("http://a.example.com/".into()), entry: Entry::Replace };
        let secure = upgrades.follow(TAB, plain.clone(), true).unwrap_or_else(|| panic!("upgraded"));
        assert_eq!(secure.load, Load { address: "https://example.com/".into(), ..plain.clone() });
        upgrades.started(TAB);
        let next = upgrades.redirect(TAB, load("http://b.example.com/"), true).unwrap_or_else(|| panic!("upgraded"));
        assert_eq!(next.load.entry, Entry::Replace, "a redirect keeps the entry of the load it belongs to");
        let mut upgrades = Upgrades::default();
        let secure = upgrades.follow(TAB, plain.clone(), true).unwrap_or_else(|| panic!("upgraded"));
        assert_eq!(upgrades.failed(TAB, Some(secure.number)), Some(plain));
    }

    #[test]
    fn a_closed_tab_is_forgotten() {
        let mut upgrades = Upgrades::default();
        let number = opened(&mut upgrades, "http://example.com/");
        upgrades.forget(TAB);
        assert_eq!(upgrades.timed_out(TAB, number), None);
        assert_eq!(upgrades.failed(TAB, Some(number)), None);
    }

    #[test]
    fn a_newer_load_replaces_the_attempt_and_its_fallback() {
        let mut upgrades = Upgrades::default();
        let first = upgrades.open(TAB, "http://example.com/", true).map(|secure| secure.number).unwrap_or_default();
        assert!(upgrades.waiting(TAB, first).is_some());
        upgrades.started(TAB);
        assert!(upgrades.waiting(TAB, first).is_none());
        upgrades.started(TAB);
        assert_eq!(upgrades.failed(TAB, Some(first)), None, "the page went somewhere else");

        let second = opened(&mut upgrades, "http://example.com/");
        assert!(upgrades.failed(TAB, Some(second)).is_some());
        assert!(upgrades.falling_back(TAB) && upgrades.superseded(TAB));
        assert!(upgrades.open(TAB, "http://a.example.com/", true).is_some());
        assert!(!upgrades.falling_back(TAB) && upgrades.superseded(TAB));
        upgrades.started(TAB);
        upgrades.arrived(TAB);
        assert!(!upgrades.superseded(TAB));
    }

    #[test]
    fn a_load_moves_until_its_page_arrives() {
        let mut upgrades = Upgrades::default();
        assert!(!upgrades.moving(TAB));
        upgrades.started(TAB);
        assert!(upgrades.moving(TAB));
        upgrades.arrived(TAB);
        assert!(!upgrades.moving(TAB));
    }

    #[test]
    fn a_proxy_that_cannot_reach_the_site_is_a_failure() {
        for (status, readable) in [(502, true), (503, true), (504, false), (403, false)] {
            assert!(answer_counts_as_failure(status, readable), "{status}");
        }
        for (status, readable) in [(200, false), (200, true), (403, true), (404, true), (500, true)] {
            assert!(!answer_counts_as_failure(status, readable), "{status}");
        }
    }

    #[test]
    fn stops_downloads_and_sign_in_are_not_failures() {
        assert!(webkit_failure_counts("g-tls-error-quark", 2));
        assert!(webkit_failure_counts("g-io-error-quark", 39));
        assert!(webkit_failure_counts("WebKitNetworkError", 300));
        assert!(!webkit_failure_counts("WebKitNetworkError", 302));
        assert!(!webkit_failure_counts("WebKitPolicyError", 102));
        for status in [0, 1, 2, 5, 6, 7, 10, 12, 13] {
            assert!(webview2_failure_counts(status, 0), "{status}");
        }
        for status in [14, 17, 18] {
            assert!(!webview2_failure_counts(status, 0), "{status}");
        }
        assert!(!webview2_failure_counts(9, 200));
    }
}
