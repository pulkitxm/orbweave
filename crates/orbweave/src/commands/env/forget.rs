use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use orbweave_platform::slices::data::SiteData;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use orbweave_sys::public_suffix::is_public_suffix;
use serde_json::json;

use super::shields::{site_arg, status_shape, status_text, status_value};
use super::util::text;
use super::{spec, tab_param};
use crate::browser::Browser;
use crate::command::Command;
use crate::commands::browse::zoom::site_key;
use crate::error::{CommandError, ErrorCode};

const FILE: &str = "forget-sites.json";
const DELAY: Duration = Duration::from_secs(1);

type Held = BTreeSet<(String, String)>;

#[derive(Debug, Default)]
pub struct Forget {
    held: Held,
    visited: HashMap<String, BTreeSet<String>>,
    scheduled: bool,
}

struct OpenTab {
    space: String,
    sites: BTreeSet<String>,
}

fn registrable<'a>(host: &'a str, is_suffix: &impl Fn(&str) -> Option<bool>) -> &'a str {
    if host.starts_with('[') || host.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.') {
        return host;
    }
    let own = |domain: &&str| domain.contains('.') && is_suffix(domain) != Some(true);
    host.rmatch_indices('.').map(|(dot, _)| &host[dot + 1..]).find(own).unwrap_or(host)
}

pub fn share_data(a: &str, b: &str) -> bool {
    a == b || registrable(a, &is_public_suffix) == registrable(b, &is_public_suffix)
}

fn closed_sites(held: &Held, open: &[OpenTab]) -> Held {
    let in_use =
        |space: &str, site: &str| open.iter().any(|tab| tab.space == space && tab.sites.iter().any(|other| share_data(other, site)));
    held.iter().filter(|(space, site)| !in_use(space, site)).cloned().collect()
}

fn open_tabs(browser: &Browser) -> Vec<OpenTab> {
    let visited = &browser.env.forget.visited;
    browser
        .state
        .all_tabs()
        .into_iter()
        .map(|(space, tab)| {
            let mut sites = visited.get(&tab.id).cloned().unwrap_or_default();
            sites.extend(site_key(&tab.url));
            OpenTab { space: space.id.clone(), sites }
        })
        .collect()
}

fn path(browser: &Browser) -> PathBuf {
    browser.persist.dir().join(FILE)
}

fn save(browser: &Browser) {
    let lasting = |space: &str| browser.state.space(space).is_some_and(|space| !space.ephemeral);
    let held: Vec<_> = browser.env.forget.held.iter().filter(|(space, _)| lasting(space)).collect();
    if let Err(error) = orbweave_sys::paths::write_atomic(&path(browser), json!(held).to_string().as_bytes()) {
        eprintln!("orbweave: saving the sites to forget failed: {error}");
    }
}

fn hold(browser: &mut Browser, pairs: Held) {
    let before = browser.env.forget.held.len();
    browser.env.forget.held.extend(pairs);
    if browser.env.forget.held.len() != before {
        save(browser);
    }
}

pub fn sites_changed(browser: &mut Browser) {
    let listed = browser.settings.privacy.forget_on_close.clone();
    let open: Held = open_tabs(browser)
        .into_iter()
        .flat_map(|tab| tab.sites.into_iter().map(move |site| (tab.space.clone(), site)))
        .filter(|(_, site)| listed.contains(site))
        .collect();
    browser.env.forget.held.retain(|(_, site)| listed.contains(site));
    browser.env.forget.held.extend(open);
    save(browser);
}

pub fn on_start(browser: &mut Browser) {
    let saved = std::fs::read(path(browser)).ok().and_then(|bytes| serde_json::from_slice::<Held>(&bytes).ok());
    if let Some(mut saved) = saved {
        saved.retain(|(_, site)| browser.settings.privacy.forget_on_close.contains(site));
        browser.env.forget.held.extend(saved);
        on_tab_closed(browser);
    }
}

pub fn on_navigation(browser: &mut Browser, tab: &str, url: &str) {
    let Some(site) = site_key(url).filter(|site| browser.settings.privacy.forget_on_close.contains(site)) else {
        return;
    };
    let Some(space) = super::util::space_of_tab(browser, tab) else {
        return;
    };
    browser.env.forget.visited.entry(tab.to_owned()).or_default().insert(site.clone());
    hold(browser, Held::from([(space, site)]));
}

pub fn on_tab_closed(browser: &mut Browser) {
    if browser.env.forget.held.is_empty() || browser.env.forget.scheduled {
        return;
    }
    browser.env.forget.scheduled = true;
    browser.timers.after(DELAY, Box::new(sweep));
}

fn sweep(browser: &mut Browser, app: &mut orbweave_platform::App) {
    browser.env.forget.scheduled = false;
    let state = &browser.state;
    browser.env.forget.visited.retain(|tab, _| state.find_tab(tab).is_some());
    let closed = closed_sites(&browser.env.forget.held, &open_tabs(browser));
    browser.env.forget.held.retain(|pair| !closed.contains(pair));
    let mut spaces: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (space, site) in closed {
        spaces.entry(space).or_default().push(site);
    }
    for (space, sites) in spaces {
        let Some(store) = browser.space_store(&space) else {
            continue;
        };
        let kinds = vec![SiteData::Cookies, SiteData::Storage];
        let names: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
        let cleared = json!({ "space": space, "types": names, "sites": sites, "permissions": 0 });
        app.clear_site_data(
            store,
            sites.clone(),
            kinds,
            Box::new(move |app, result| {
                crate::browser::with(app, move |browser, app| match result {
                    Ok(_) => {
                        save(browser);
                        super::bounce::after_data_cleared(browser, app, &space);
                        crate::commands::browse::translate::clear(browser, &space);
                        browser.events.emit("data.cleared", cleared);
                    }
                    Err(error) => {
                        eprintln!("orbweave: forgetting closed sites failed: {error}");
                        browser.env.forget.held.extend(sites.into_iter().map(|site| (space.clone(), site)));
                    }
                });
            }),
        );
    }
}

pub fn commands() -> Vec<Command> {
    let spec = spec(
        "shields.forget",
        "Forget a site when closed",
        "Remove a site's cookies and storage in a Space whenever its last tab there closes",
        "Use when the user wants no sign-in or tracking data kept for one site after they leave it",
        "network",
        &["shields", "forget"],
        &["site"],
        vec![
            Field::optional("site", "Site such as example.com; defaults to the current tab's site", Shape::string()),
            tab_param(),
            Field::required("state", "on forgets the site when its last tab closes, off keeps its data", Shape::one_of(&["on", "off"])),
        ],
        status_shape(),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example {
                summary: "Forget a site when it is closed",
                args: r#"{"site":"example.com","state":"on"}"#,
                cli: "shields forget example.com --state on",
            },
            Example {
                summary: "Keep its data again",
                args: r#"{"site":"example.com","state":"off"}"#,
                cli: "shields forget example.com --state off",
            },
        ],
    );
    let command = Command::new(spec, |ctx, args, responder| {
        let site = match site_arg(ctx, &args) {
            Ok(Some(site)) => site,
            Ok(None) => return responder.fail(CommandError::new(ErrorCode::NotFound, "name a site or a tab with a web page")),
            Err(error) => return responder.fail(error),
        };
        let sites = &mut ctx.browser.settings.privacy.forget_on_close;
        sites.retain(|listed| listed != &site);
        if text(&args, "state") == Some("on") {
            sites.push(site.clone());
            sites.sort();
        }
        sites_changed(ctx.browser);
        ctx.browser.changed();
        ctx.browser.events.emit("settings.changed", json!({ "key": "privacy.forget_on_close" }));
        responder.ok(status_value(ctx.browser, Some(site)));
    })
    .with_text(status_text);
    vec![command]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(pairs: &[(&str, &str)]) -> Held {
        pairs.iter().map(|(space, site)| ((*space).to_owned(), (*site).to_owned())).collect()
    }

    fn open(space: &str, sites: &[&str]) -> OpenTab {
        OpenTab { space: space.into(), sites: sites.iter().map(|site| (*site).to_owned()).collect() }
    }

    #[test]
    fn a_site_is_closed_when_no_tab_of_its_space_uses_it() {
        let all = held(&[("home", "a.test"), ("work", "a.test")]);
        assert_eq!(closed_sites(&all, &[open("home", &["a.test"]), open("work", &["b.test"])]), held(&[("work", "a.test")]));
        assert_eq!(closed_sites(&all, &[open("home", &["b.test", "a.test"]), open("work", &["a.test"])]), held(&[]));
        assert_eq!(closed_sites(&all, &[]), all);
    }

    #[test]
    fn a_site_that_shares_its_data_with_an_open_one_is_kept() {
        let all = held(&[("home", "app.example.com")]);
        assert!(closed_sites(&all, &[open("home", &["mail.example.com"])]).is_empty());
        assert!(closed_sites(&all, &[open("home", &["example.com"])]).is_empty());
        assert_eq!(closed_sites(&all, &[open("home", &["example.org", "notexample.com"])]), all);
    }

    #[test]
    fn registrable_domains_use_the_suffix_list_or_the_last_two_labels() {
        let listed = |domain: &str| Some(["com", "uk", "co.uk"].contains(&domain));
        assert_eq!(registrable("a.b.example.com", &listed), "example.com");
        assert_eq!(registrable("a.example.co.uk", &listed), "example.co.uk");
        assert_eq!(registrable("co.uk", &listed), "co.uk");
        assert_eq!(registrable("a.wiki.internal", &listed), "wiki.internal");
        assert_eq!(registrable("a.b.example.com", &|_| None), "example.com");
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            assert_eq!(registrable(host, &|_| None), host);
        }
    }

    #[test]
    fn held_sites_round_trip_through_their_file() {
        let all = held(&[("s_a", "a.test"), ("s_b", "127.0.0.1")]);
        assert_eq!(serde_json::from_str::<Held>(&json!(all).to_string()).unwrap(), all);
    }
}
