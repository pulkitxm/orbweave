use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use orbweave_core::now_ms;
use orbweave_platform::App;
use orbweave_platform::slices::data::SiteData;
use serde_json::json;

use super::forget::share_data;
use crate::browser::Browser;
use crate::commands::browse::zoom::site_key;

const FILE: &str = "passed-sites.json";
const KEEP_MS: i64 = 3_600_000;
const TEST_KEEP_ENV: &str = "ORBWEAVE_TEST_PASSED_SITES_MS";

type Passed = BTreeMap<String, BTreeMap<String, i64>>;

#[derive(Debug, Default)]
pub struct Bounces {
    loading: HashMap<String, BTreeSet<String>>,
    passed: Passed,
    stayed: BTreeSet<(String, String)>,
    scheduled: bool,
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

fn save(browser: &Browser) {
    let lasting = |space: &str| browser.state.space(space).is_some_and(|space| !space.ephemeral);
    let passed: BTreeMap<_, _> = browser.env.bounces.passed.iter().filter(|(space, _)| lasting(space)).collect();
    if let Err(error) = orbweave_sys::paths::write_atomic(&path(browser), json!(passed).to_string().as_bytes()) {
        eprintln!("orbweave: saving the sites passed through failed: {error}");
    }
}

fn person_knows(browser: &Browser, space: &str, site: &str) -> bool {
    let same = |url: &str| site_key(url).is_some_and(|other| share_data(&other, site));
    let visits = browser.browse.history.as_ref().map_or(&[][..], |history| history.visits());
    visits.iter().any(|visit| visit.space == space && same(&visit.url))
        || browser.state.all_tabs().into_iter().any(|(owner, tab)| owner.id == space && same(&tab.url))
        || browser.env.bounces.stayed.iter().any(|(owner, other)| owner == space && share_data(other, site))
        || browser.settings.privacy.shields_off.iter().any(|other| share_data(other, site))
}

fn remembers_visits(browser: &Browser, tab: &str) -> bool {
    let privacy = &browser.settings.privacy;
    let recorded = privacy.record_history && !privacy.clear_history_on_exit;
    let tab = browser.state.find_tab(tab);
    tab.is_some_and(|(space, tab)| space.ephemeral || (recorded && tab.owner.is_none() && !tab.background))
}

pub fn on_address(browser: &mut Browser, tab: &str, url: &str) {
    let wanted = cfg!(target_os = "linux") && browser.settings.privacy.block_third_party_cookies;
    let loading = browser.tabs.live(tab).is_some_and(|live| live.loading);
    if wanted && loading && remembers_visits(browser, tab) {
        browser.env.bounces.loading.entry(tab.to_owned()).or_default().insert(url.to_owned());
    }
}

pub fn on_arrival(browser: &mut Browser, tab: &str, url: &str) {
    let addresses = browser.env.bounces.loading.remove(tab).unwrap_or_default();
    let Some(space) = super::util::space_of_tab(browser, tab) else {
        return;
    };
    if let Some(site) = site_key(url) {
        browser.env.bounces.stayed.insert((space.clone(), site));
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

pub fn on_start(browser: &mut Browser) {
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

    #[test]
    fn only_other_sites_on_the_way_were_passed_through() {
        let way = ["https://shop.test/a", "https://bounce.test/?to=x", "https://www.news.test/go"].map(str::to_owned).into();
        let passed = passed_through(&way, "https://news.test/page");
        assert_eq!(passed.into_iter().collect::<Vec<_>>(), ["bounce.test", "shop.test"]);
        assert!(passed_through(&way, "about:blank").is_empty());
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
