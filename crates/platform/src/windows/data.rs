use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use serde_json::json;
use webview2_com::ClearBrowsingDataCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_BROWSING_DATA_KINDS, COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE, COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES,
    COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, COREWEBVIEW2_BROWSING_DATA_KINDS_FILE_SYSTEMS,
    COREWEBVIEW2_BROWSING_DATA_KINDS_INDEXED_DB, COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE,
    COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS, COREWEBVIEW2_BROWSING_DATA_KINDS_WEB_SQL, ICoreWebView2, ICoreWebView2_13,
    ICoreWebView2Profile, ICoreWebView2Profile2,
};
use windows::core::Interface;

use super::cdp::{self, Countdown};
use super::cookies;
use super::dispatch::{Pending, fail_later};
use super::strings::{error_text, read};
use super::visited_ports;
use crate::env_sites::{chosen, cookie_host, database_origin, holds_data, origin_host, origins_to_clear, page_origin, storage_types};
use crate::slices::data::SiteData;
use crate::types::{Reply, Store};

const DATA_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct Space {
    webview: ICoreWebView2,
    pages: Vec<(ICoreWebView2, String)>,
    databases: Vec<String>,
    ports: Vec<String>,
}

fn profile(webview: &ICoreWebView2) -> windows::core::Result<ICoreWebView2Profile> {
    unsafe { webview.cast::<ICoreWebView2_13>()?.Profile() }
}

pub(crate) fn profile_folder(webview: &ICoreWebView2) -> Option<PathBuf> {
    profile(webview).ok().and_then(|profile| read(|value| unsafe { profile.ProfilePath(value) })).map(PathBuf::from)
}

fn databases(webview: &ICoreWebView2) -> Vec<String> {
    let entries = profile_folder(webview).and_then(|folder| std::fs::read_dir(folder.join("IndexedDB")).ok());
    entries.into_iter().flatten().flatten().filter_map(|entry| database_origin(&entry.file_name().to_string_lossy())).collect()
}

fn page(webview: ICoreWebView2) -> Option<(ICoreWebView2, String)> {
    let origin = page_origin(&read(|value| unsafe { webview.Source(value) })?)?;
    Some((webview, origin))
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names.dedup();
    names
}

fn with_data(webview: &ICoreWebView2, origins: Vec<String>, kinds: &[SiteData], done: impl FnOnce(Vec<String>) + 'static) {
    let found = Rc::new(RefCell::new(Vec::new()));
    let result = Rc::clone(&found);
    let countdown = Countdown::new(move || done(result.take()));
    if !storage_types(kinds).is_empty() {
        for origin in origins {
            countdown.add();
            let (countdown, found, kinds) = (Rc::clone(&countdown), Rc::clone(&found), kinds.to_vec());
            cdp::call(webview, "Storage.getUsageAndQuota", &json!({ "origin": origin }), move |response| {
                if response.is_ok_and(|response| holds_data(&response, &kinds)) {
                    found.borrow_mut().push(origin_host(&origin));
                }
                countdown.tick();
            });
        }
    }
    countdown.tick();
}

fn profile_kinds(kinds: &[SiteData]) -> COREWEBVIEW2_BROWSING_DATA_KINDS {
    let parts = kinds.iter().flat_map(|kind| match kind {
        SiteData::Cookies => vec![COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES],
        SiteData::Storage => vec![
            COREWEBVIEW2_BROWSING_DATA_KINDS_FILE_SYSTEMS,
            COREWEBVIEW2_BROWSING_DATA_KINDS_INDEXED_DB,
            COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE,
            COREWEBVIEW2_BROWSING_DATA_KINDS_WEB_SQL,
            COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS,
        ],
        SiteData::Cache => vec![COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE, COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE],
    });
    COREWEBVIEW2_BROWSING_DATA_KINDS(parts.fold(0, |all, part| all | part.0))
}

fn clear_profile(webview: &ICoreWebView2, kinds: &[SiteData], names: Vec<String>, pending: Pending<Vec<String>>) {
    let settle = pending.clone();
    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
        settle.settle(result.map(|()| names).map_err(|error| error_text(&error)));
        Ok(())
    }));
    let started = profile(webview)
        .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
        .and_then(|profile| unsafe { profile.ClearBrowsingData(profile_kinds(kinds), &handler) });
    if let Err(error) = started {
        pending.settle(Err(error_text(&error)));
    }
}

fn clear_profile_since(webview: &ICoreWebView2, kinds: &[SiteData], since_ms: i64, pending: Pending<()>) {
    let settle = pending.clone();
    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
        settle.settle(result.map_err(|error| error_text(&error)));
        Ok(())
    }));
    let (start, end) = (since_ms as f64 / 1000.0, orbweave_sys::now_ms() as f64 / 1000.0 + 1.0);
    let started = profile(webview)
        .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
        .and_then(|profile| unsafe { profile.ClearBrowsingDataInTimeRange(profile_kinds(kinds), start, end, &handler) });
    if let Err(error) = started {
        pending.settle(Err(error_text(&error)));
    }
}

fn clear_origins(
    webview: &ICoreWebView2,
    sites: Vec<String>,
    kinds: &[SiteData],
    origins: Vec<String>,
    names: Vec<String>,
    pending: Pending<Vec<String>>,
) {
    let outcome = Rc::new(RefCell::new(Ok(names)));
    let result = Rc::clone(&outcome);
    let countdown = Countdown::new(move || pending.settle(result.replace(Ok(Vec::new())).map(sorted)));
    let run = |method: &'static str, params: serde_json::Value| {
        countdown.add();
        let (countdown, outcome) = (Rc::clone(&countdown), Rc::clone(&outcome));
        cdp::call(webview, method, &params, move |response| {
            if let Err(error) = response {
                *outcome.borrow_mut() = Err(format!("{method}: {error}"));
            }
            countdown.tick();
        });
    };
    let types = storage_types(kinds);
    if !types.is_empty() {
        for origin in origins {
            run("Storage.clearDataForOrigin", json!({ "origin": origin, "storageTypes": types }));
        }
    }
    if kinds.contains(&SiteData::Cache) {
        run("Network.clearBrowserCache", json!({}));
    }
    if kinds.contains(&SiteData::Cookies) {
        countdown.add();
        let (countdown, outcome) = (Rc::clone(&countdown), Rc::clone(&outcome));
        cookies::remove(
            webview,
            move |key| chosen(&cookie_host(&key.domain), &sites),
            move |removed| {
                match removed {
                    Ok(removed) => {
                        if let Ok(names) = outcome.borrow_mut().as_mut() {
                            names.extend(removed.iter().map(|key| cookie_host(&key.domain)));
                        }
                    }
                    Err(error) => *outcome.borrow_mut() = Err(error),
                }
                countdown.tick();
            },
        );
    }
    countdown.tick();
}

impl Space {
    fn origins(&self) -> Vec<String> {
        sorted(self.databases.iter().chain(self.pages.iter().map(|(_, origin)| origin)).cloned().collect())
    }

    fn sites(self, pending: Pending<Vec<String>>) {
        let webview = self.webview.clone();
        cookies::hosts(&webview.clone(), move |hosts| {
            let mut names = match hosts {
                Ok(hosts) => hosts,
                Err(error) => return pending.settle(Err(error)),
            };
            names.extend(self.databases.iter().map(|origin| origin_host(origin)));
            with_data(&webview, self.origins(), &SiteData::ALL, move |found| {
                names.extend(found);
                pending.settle(Ok(sorted(names)));
            });
        });
    }

    fn clear(self, sites: Vec<String>, kinds: Vec<SiteData>, pending: Pending<Vec<String>>) {
        let webview = self.webview.clone();
        cookies::hosts(&webview.clone(), move |hosts| {
            let hosts = match hosts {
                Ok(hosts) => hosts,
                Err(error) => return pending.settle(Err(error)),
            };
            let known = [self.origins(), self.ports.clone()].concat();
            let origins = origins_to_clear(&sites, &known, &hosts);
            let mut names = Vec::new();
            if kinds.contains(&SiteData::Storage) {
                names.extend(self.origins().iter().map(|origin| origin_host(origin)).filter(|host| chosen(host, &sites)));
                for (page, origin) in self.pages.iter().filter(|(_, origin)| chosen(&origin_host(origin), &sites)) {
                    let session = json!({ "storageId": { "securityOrigin": origin, "isLocalStorage": false } });
                    cdp::fire(page, "DOMStorage.clear", &session);
                }
            }
            let target = webview.clone();
            with_data(&webview, origins.clone(), &kinds.clone(), move |found| {
                names.extend(found);
                if sites.is_empty() {
                    if kinds.contains(&SiteData::Cookies) {
                        names.extend(hosts);
                    }
                    clear_profile(&target, &kinds, sorted(names), pending);
                } else {
                    clear_origins(&target, sites, &kinds, origins, names, pending);
                }
            });
        });
    }
}

impl super::App {
    fn with_space(&mut self, store: Store, reply: Reply<Vec<String>>, act: impl FnOnce(Space, Pending<Vec<String>>) + 'static) {
        let pending = Pending::new(reply, DATA_TIMEOUT);
        self.with_store(
            store,
            Box::new(move |app, webview| match webview {
                Ok(webview) => {
                    let pages = app.store_pages(store).into_iter().filter_map(page).collect();
                    let databases = if matches!(store, Store::Persistent(_)) { databases(&webview) } else { Vec::new() };
                    let ports = visited_ports::known(store, &webview);
                    act(Space { webview, pages, databases, ports }, pending);
                }
                Err(error) => pending.settle(Err(error)),
            }),
        );
    }

    pub fn site_data_sites(&mut self, store: Store, reply: Reply<Vec<String>>) {
        self.with_space(store, reply, Space::sites);
    }

    pub fn clear_site_data(&mut self, store: Store, sites: Vec<String>, kinds: Vec<SiteData>, reply: Reply<Vec<String>>) {
        if kinds.is_empty() {
            return fail_later(reply, "no kinds of site data were chosen");
        }
        self.with_space(store, reply, move |space, pending| {
            if kinds.contains(&SiteData::Storage) {
                let open: Vec<String> = space.pages.iter().map(|(_, origin)| origin.clone()).collect();
                visited_ports::forget(store, &space.webview, &sites, &open);
            }
            space.clear(sites, kinds, pending);
        });
    }

    pub fn clear_recent_site_data(&mut self, store: Store, kinds: Vec<SiteData>, since_ms: i64, reply: Reply<()>) {
        if kinds.is_empty() {
            return fail_later(reply, "no kinds of site data were chosen");
        }
        let pending = Pending::new(reply, DATA_TIMEOUT);
        self.with_store(
            store,
            Box::new(move |_app, webview| match webview {
                Ok(webview) => clear_profile_since(&webview, &kinds, since_ms, pending),
                Err(error) => pending.settle(Err(error)),
            }),
        );
    }
}
