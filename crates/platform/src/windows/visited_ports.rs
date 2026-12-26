use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use super::data::profile_folder;
use crate::env_sites::{chosen, origin_host, origin_with_port};
use crate::types::Store;

const FILE: &str = "orbweave-ports.json";

thread_local! {
    static VISITED: RefCell<HashMap<Store, BTreeSet<String>>> = RefCell::new(HashMap::new());
}

fn file(store: Store, webview: &ICoreWebView2) -> Option<PathBuf> {
    matches!(store, Store::Persistent(_)).then(|| profile_folder(webview).map(|folder| folder.join(FILE))).flatten()
}

fn load(store: Store, webview: &ICoreWebView2) -> BTreeSet<String> {
    let bytes = file(store, webview).and_then(|path| std::fs::read(path).ok());
    bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn change(store: Store, webview: &ICoreWebView2, act: impl FnOnce(&mut BTreeSet<String>)) {
    let changed = VISITED.with_borrow_mut(|visited| {
        let origins = visited.entry(store).or_insert_with(|| load(store, webview));
        let before = origins.clone();
        act(origins);
        (*origins != before).then(|| serde_json::json!(origins).to_string())
    });
    if let Some((text, path)) = changed.zip(file(store, webview))
        && let Err(error) = std::fs::write(&path, text)
    {
        eprintln!("orbweave-platform: saving the visited ports failed: {error}");
    }
}

pub(crate) fn remember(store: Store, webview: &ICoreWebView2, url: &str) {
    if let Some(origin) = origin_with_port(url) {
        change(store, webview, |origins| {
            origins.insert(origin);
        });
    }
}

pub(crate) fn forget(store: Store, webview: &ICoreWebView2, sites: &[String], open: &[String]) {
    change(store, webview, |origins| origins.retain(|origin| open.contains(origin) || !chosen(&origin_host(origin), sites)));
}

pub(crate) fn known(store: Store, webview: &ICoreWebView2) -> Vec<String> {
    VISITED.with_borrow_mut(|visited| visited.entry(store).or_insert_with(|| load(store, webview)).iter().cloned().collect())
}
