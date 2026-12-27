use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use orbweave_core::now_ms;
use orbweave_platform::App;
use orbweave_platform::slices::data::{SiteData, site_matches};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::forget::share_data;
use crate::browser::Browser;
use crate::commands::browse::zoom::site_key;

const FILE: &str = "passed-sites.json";
const KEPT_FILE: &str = "kept-sites.json";
const KEEP_MS: i64 = 3_600_000;
const TRACKED: bool = cfg!(target_os = "linux");
const TEST_KEEP_ENV: &str = "ORBWEAVE_TEST_PASSED_SITES_MS";

type Passed = BTreeMap<String, BTreeMap<String, i64>>;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    unsure: BTreeSet<String>,
    sites: BTreeMap<String, BTreeSet<String>>,
}

impl Kept {
    fn knows(&self, space: &str, site: &str) -> bool {
        self.sites.get(space).is_some_and(|sites| sites.iter().any(|kept| share_data(kept, site)))
    }

    fn settle(&mut self, space: &str, on_disk: BTreeSet<String>, passed: &Passed) {
        let passing = |site: &str| passed.get(space).is_some_and(|sites| sites.keys().any(|other| share_data(other, site)));
        let kept = self.sites.entry(space.to_owned()).or_default();
        if self.unsure.remove(space) {
            *kept = on_disk.into_iter().filter(|site| kept.contains(site) || !passing(site)).collect();
        } else {
            kept.retain(|site| on_disk.contains(site));
        }
        self.sites.retain(|_, sites| !sites.is_empty());
    }

    fn forget(&mut self, space: &str, gone: &[String]) {
        if let Some(sites) = self.sites.get_mut(space) {
            sites.retain(|kept| !gone.is_empty() && !gone.iter().any(|site| site_matches(kept, site)));
        }
        self.sites.retain(|_, sites| !sites.is_empty());
    }

    fn only(&mut self, lasting: impl Fn(&str) -> bool) {
        self.unsure.retain(|space| lasting(space));
        self.sites.retain(|space, _| lasting(space));
    }
}

#[derive(Debug, Default)]
pub struct Bounces {
    loading: HashMap<String, BTreeSet<String>>,
    passed: Passed,
    cleared: BTreeMap<String, BTreeSet<String>>,
    stayed: BTreeSet<(String, String)>,
    kept: Kept,
    checked: BTreeSet<String>,
    scheduled: bool,
}

impl Bounces {
    fn clears(&mut self, space: &str, sites: &[String]) {
        self.cleared.entry(space.to_owned()).or_default().extend(sites.iter().cloned());
    }

    fn visited(&mut self, space: &str, site: &str) {
        if let Some(cleared) = self.cleared.get_mut(space) {
            cleared.retain(|other| !share_data(other, site));
        }
    }

    fn settle(&mut self, space: &str, mut on_disk: BTreeSet<String>) {
        if let Some(cleared) = self.cleared.get(space) {
            on_disk.retain(|site| !cleared.iter().any(|other| share_data(other, site)));
        }
        self.kept.settle(space, on_disk, &self.passed);
    }
}

fn keep_ms() -> i64 {
    let shorter = std::env::var(TEST_KEEP_ENV).ok().filter(|_| cfg!(debug_assertions));
    shorter.and_then(|value| value.parse().ok()).unwrap_or(KEEP_MS)
}

fn passed_through(addresses: &BTreeSet<String>, arrived: &str) -> BTreeSet<String> {
    let arrived = site_key(arrived);
    let sites = addresses.iter().filter_map(|address| site_key(address));
    sites.filter(|site| arrived.as_ref().is_some_and(|arrived| !share_data(site, arrived))).collect()
}

fn due(passed: &mut Passed, before: i64) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (space, sites) in passed.iter_mut() {
        let old: Vec<String> = sites.iter().filter(|(_, at)| **at <= before).map(|(site, _)| site.clone()).collect();
        sites.retain(|_, at| *at > before);
        if !old.is_empty() {
            out.push((space.clone(), old));
        }
    }
    passed.retain(|_, sites| !sites.is_empty());
    out
}

fn path(browser: &Browser) -> PathBuf {
    browser.persist.dir().join(FILE)
}

fn lasting(browser: &Browser, space: &str) -> bool {
    browser.state.space(space).is_some_and(|space| !space.ephemeral)
}

fn save_kept(browser: &mut Browser) {
    let state = &browser.state;
    let kept = &mut browser.env.bounces.kept;
    kept.only(|space| state.space(space).is_some_and(|space| !space.ephemeral));
    let (path, kept) = (browser.persist.dir().join(KEPT_FILE), json!(kept).to_string());
    browser.persist.save_later("the sites with kept data", move |_| orbweave_sys::paths::write_atomic(&path, kept.as_bytes()));
}

fn save(browser: &Browser) {
    let passed: BTreeMap<_, _> = browser.env.bounces.passed.iter().filter(|(space, _)| lasting(browser, space)).collect();
    let (path, passed) = (path(browser), json!(passed).to_string());
    browser.persist.save_later("the sites passed through", move |_| orbweave_sys::paths::write_atomic(&path, passed.as_bytes()));
}

fn person_knows(browser: &Browser, space: &str, site: &str) -> bool {
    let same = |url: &str| site_key(url).is_some_and(|other| share_data(&other, site));
    let visits = browser.browse.history.get().visits();
    visits.iter().any(|visit| visit.space == space && same(&visit.url))
        || browser.state.all_tabs().into_iter().any(|(owner, tab)| owner.id == space && same(&tab.url))
        || browser.env.bounces.stayed.iter().any(|(owner, other)| owner == space && share_data(other, site))
        || browser.env.bounces.kept.knows(space, site)
        || browser.settings.privacy.shields_off.iter().any(|other| share_data(other, site))
}

fn history_lasts(browser: &Browser) -> bool {
    browser.settings.privacy.record_history && !browser.settings.privacy.clear_history_on_exit
}

fn by_person(browser: &Browser, tab: &str) -> bool {
    browser.state.find_tab(tab).is_some_and(|(_, tab)| tab.owner.is_none() && !tab.background)
}

fn remembers_visits(browser: &Browser, tab: &str) -> bool {
    let private = browser.state.find_tab(tab).is_some_and(|(space, _)| space.ephemeral);
    private || (history_lasts(browser) && by_person(browser, tab))
}

fn lose_track(browser: &mut Browser, spaces: BTreeSet<String>) {
    let before = browser.env.bounces.kept.unsure.len();
    let fresh: Vec<String> = spaces.into_iter().filter(|space| TRACKED && lasting(browser, space)).collect();
    browser.env.bounces.kept.unsure.extend(fresh);
    if browser.env.bounces.kept.unsure.len() != before {
        save_kept(browser);
    }
}

pub fn before_history_clears(browser: &mut Browser, spaces: Option<&[String]>) {
    let visits = browser.browse.history.get().visits().iter();
    let affected = visits.filter(|visit| spaces.is_none_or(|spaces| spaces.contains(&visit.space)));
    let affected = affected.map(|visit| visit.space.clone()).collect();
    lose_track(browser, affected);
}

pub fn settle(browser: &mut Browser, app: &mut App) {
    if history_lasts(browser) {
        browser.env.bounces.kept.unsure.clone().iter().for_each(|space| compare_with_disk(browser, app, space));
    }
}

fn compare_with_disk(browser: &Browser, app: &mut App, space: &str) {
    let Some(store) = browser.space_store(space).filter(|_| TRACKED && lasting(browser, space)) else {
        return;
    };
    let space = space.to_owned();
    app.lasting_sites(
        store,
        Box::new(move |app, found| {
            crate::browser::with(app, move |browser, _| match found {
                Ok(sites) => {
                    browser.env.bounces.settle(&space, sites.into_iter().collect());
                    save_kept(browser);
                }
                Err(error) => eprintln!("orbweave: reading the sites with kept data failed: {error}"),
            });
        }),
    );
}

pub fn before_data_clears(browser: &mut Browser, space: &str, sites: &[String], kinds: &[SiteData]) {
    if kinds.contains(&SiteData::Cookies) && kinds.contains(&SiteData::Storage) {
        browser.env.bounces.kept.forget(space, sites);
        save_kept(browser);
        browser.persist.settle();
    }
}

pub fn after_data_cleared(browser: &mut Browser, app: &mut App, space: &str) {
    if browser.env.bounces.kept.sites.contains_key(space) {
        compare_with_disk(browser, app, space);
    }
}

pub fn on_space_removed(browser: &mut Browser) {
    save(browser);
    save_kept(browser);
}

pub fn on_address(browser: &mut Browser, tab: &str, url: &str) {
    let wanted = TRACKED && browser.settings.privacy.block_third_party_cookies;
    let loading = browser.tabs.live(tab).is_some_and(|live| live.loading);
    if wanted && loading && remembers_visits(browser, tab) {
        browser.env.bounces.loading.entry(tab.to_owned()).or_default().insert(url.to_owned());
    }
}

pub fn on_arrival(browser: &mut Browser, app: &mut App, tab: &str, url: &str) {
    let addresses = browser.env.bounces.loading.remove(tab).unwrap_or_default();
    let Some(space) = super::util::space_of_tab(browser, tab) else {
        return;
    };
    if let Some(site) = site_key(url) {
        if let Some(passed) = browser.env.bounces.passed.get_mut(&space) {
            let before = passed.len();
            passed.retain(|other, _| !share_data(other, &site));
            if passed.len() != before {
                save(browser);
            }
        }
        browser.env.bounces.visited(&space, &site);
        browser.env.bounces.stayed.insert((space.clone(), site));
    }
    if browser.env.bounces.checked.insert(space.clone()) {
        after_data_cleared(browser, app, &space);
    }
    if !history_lasts(browser) && by_person(browser, tab) {
        lose_track(browser, BTreeSet::from([space.clone()]));
    }
    if browser.env.bounces.kept.unsure.contains(&space) {
        return;
    }
    let sites: Vec<String> = passed_through(&addresses, url).into_iter().filter(|site| !person_knows(browser, &space, site)).collect();
    if sites.is_empty() {
        return;
    }
    let passed = browser.env.bounces.passed.entry(space).or_default();
    sites.into_iter().for_each(|site| _ = passed.entry(site).or_insert_with(now_ms));
    save(browser);
    schedule(browser);
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    let kept = std::fs::read(browser.persist.dir().join(KEPT_FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    browser.env.bounces.kept = kept.unwrap_or_default();
    settle(browser, app);
    let saved = std::fs::read(path(browser)).ok().and_then(|bytes| serde_json::from_slice::<Passed>(&bytes).ok());
    browser.env.bounces.passed = saved.unwrap_or_default();
    schedule(browser);
}

fn schedule(browser: &mut Browser) {
    let first = browser.env.bounces.passed.values().flat_map(BTreeMap::values).min().copied();
    let Some(first) = first.filter(|_| !browser.env.bounces.scheduled) else {
        return;
    };
    browser.env.bounces.scheduled = true;
    let wait = u64::try_from(first + keep_ms() - now_ms()).unwrap_or(0).max(100);
    browser.timers.after(Duration::from_millis(wait), Box::new(sweep));
}

fn sweep(browser: &mut Browser, app: &mut App) {
    browser.env.bounces.scheduled = false;
    for (space, mut sites) in due(&mut browser.env.bounces.passed, now_ms() - keep_ms()) {
        sites.retain(|site| !person_knows(browser, &space, site));
        let Some(store) = browser.space_store(&space).filter(|_| !sites.is_empty()) else {
            continue;
        };
        browser.env.bounces.clears(&space, &sites);
        let types: Vec<&str> = SiteData::ALL.iter().map(|kind| kind.as_str()).collect();
        let cleared = json!({ "space": space, "types": types, "sites": sites, "permissions": 0 });
        app.clear_site_data(
            store,
            sites,
            SiteData::ALL.to_vec(),
            Box::new(move |app, result| {
                crate::browser::with(app, move |browser, _| match result {
                    Ok(_) => {
                        browser.events.emit("data.cleared", cleared);
                    }
                    Err(error) => eprintln!("orbweave: clearing sites passed through failed: {error}"),
                });
            }),
        );
    }
    save(browser);
    schedule(browser);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    fn kept(unsure: &[&str], sites: &[(&str, &[&str])]) -> Kept {
        Kept { unsure: names(unsure), sites: sites.iter().map(|(space, sites)| ((*space).to_owned(), names(sites))).collect() }
    }

    #[test]
    fn the_sites_with_data_are_known_once_the_history_is_gone() {
        let passed = Passed::from([("a".to_owned(), BTreeMap::from([("bounce.test".to_owned(), 10)]))]);
        let mut list = kept(&["a", "b"], &[]);
        list.settle("a", names(&["login.test", "www.bounce.test"]), &passed);
        assert_eq!(list, kept(&["b"], &[("a", &["login.test"])]));
        assert!(list.knows("a", "accounts.login.test") && !list.knows("b", "login.test") && !list.knows("a", "bounce.test"));
        list.settle("a", names(&["login.test", "later.test"]), &passed);
        assert_eq!(list, kept(&["b"], &[("a", &["login.test"])]), "only a cleared history adds sites");
        list.settle("a", names(&["later.test"]), &passed);
        assert_eq!(list, kept(&["b"], &[]), "a site without data leaves the list");
    }

    #[test]
    fn cleared_sites_leave_the_list_in_their_space_only() {
        let full: &[&str] = &["login.test", "shop.test"];
        let mut list = kept(&[], &[("a", full), ("b", full)]);
        list.forget("a", &["accounts.login.test".to_owned()]);
        assert_eq!(list, kept(&[], &[("a", &["shop.test"]), ("b", full)]));
        list.forget("b", &[]);
        assert_eq!(list, kept(&[], &[("a", &["shop.test"])]));
    }

    #[test]
    fn private_and_removed_spaces_are_never_written() {
        let mut list = kept(&["a", "private"], &[("a", &["login.test"]), ("private", &["login.test"])]);
        list.only(|space| space == "a");
        assert_eq!(list, kept(&["a"], &[("a", &["login.test"])]));
    }

    #[test]
    fn only_other_sites_on_the_way_were_passed_through() {
        let way = ["https://shop.test/a", "https://bounce.test/?to=x", "https://www.news.test/go"].map(str::to_owned).into();
        let passed = passed_through(&way, "https://news.test/page");
        assert_eq!(passed.into_iter().collect::<Vec<_>>(), ["bounce.test", "shop.test"]);
        assert!(passed_through(&way, "about:blank").is_empty());
    }

    #[test]
    fn a_site_being_cleared_is_not_kept_by_a_late_look_at_the_disk() {
        let passed = Passed::from([("a".to_owned(), BTreeMap::from([("bounce.test".to_owned(), 10)]))]);
        let mut bounces = Bounces { passed, kept: kept(&["a"], &[]), ..Bounces::default() };
        for (space, sites) in due(&mut bounces.passed, 20) {
            bounces.clears(&space, &sites);
        }
        bounces.settle("a", names(&["login.test", "bounce.test"]));
        assert_eq!(bounces.kept, kept(&[], &[("a", &["login.test"])]));
        bounces.visited("a", "bounce.test");
        bounces.kept.unsure = names(&["a"]);
        bounces.settle("a", names(&["login.test", "bounce.test"]));
        assert_eq!(bounces.kept, kept(&[], &[("a", &["login.test", "bounce.test"])]), "a visit makes it a site like any other");
    }

    #[test]
    fn sites_are_due_once_their_time_is_over() {
        let sites = |list: &[(&str, i64)]| list.iter().map(|(site, at)| ((*site).to_owned(), *at)).collect::<BTreeMap<_, _>>();
        let mut passed =
            Passed::from([("a".to_owned(), sites(&[("old.test", 10), ("new.test", 30)])), ("b".to_owned(), sites(&[("old.test", 20)]))]);
        let found = due(&mut passed, 20);
        assert_eq!(found, [("a".to_owned(), vec!["old.test".to_owned()]), ("b".to_owned(), vec!["old.test".to_owned()])]);
        assert_eq!(passed, Passed::from([("a".to_owned(), sites(&[("new.test", 30)]))]));
        assert!(due(&mut passed, 20).is_empty());
    }
}
