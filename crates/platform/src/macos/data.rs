use std::ptr::NonNull;
use std::time::Duration;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSDate, NSSet, NSString};
use objc2_web_kit::{
    WKWebsiteDataRecord, WKWebsiteDataStore, WKWebsiteDataTypeCookies, WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeFetchCache,
    WKWebsiteDataTypeFileSystem, WKWebsiteDataTypeIndexedDBDatabases, WKWebsiteDataTypeLocalStorage, WKWebsiteDataTypeMemoryCache,
    WKWebsiteDataTypeOfflineWebApplicationCache, WKWebsiteDataTypeServiceWorkerRegistrations, WKWebsiteDataTypeSessionStorage,
    WKWebsiteDataTypeWebSQLDatabases,
};

use super::dispatch::{Pending, fail_later};
use crate::slices::data::{SiteData, site_matches};
use crate::types::{Reply, Store};

const DATA_TIMEOUT: Duration = Duration::from_secs(60);

fn type_names(kinds: &[SiteData]) -> Vec<&'static NSString> {
    let mut names = Vec::new();
    for kind in kinds {
        let more: &[&'static NSString] = unsafe {
            match kind {
                SiteData::Cookies => &[WKWebsiteDataTypeCookies],
                SiteData::Storage => &[
                    WKWebsiteDataTypeLocalStorage,
                    WKWebsiteDataTypeSessionStorage,
                    WKWebsiteDataTypeIndexedDBDatabases,
                    WKWebsiteDataTypeWebSQLDatabases,
                    WKWebsiteDataTypeServiceWorkerRegistrations,
                    WKWebsiteDataTypeFileSystem,
                ],
                SiteData::Cache => &[
                    WKWebsiteDataTypeDiskCache,
                    WKWebsiteDataTypeMemoryCache,
                    WKWebsiteDataTypeOfflineWebApplicationCache,
                    WKWebsiteDataTypeFetchCache,
                ],
            }
        };
        names.extend_from_slice(more);
    }
    names
}

fn type_set(kinds: &[SiteData]) -> Retained<NSSet<NSString>> {
    NSSet::from_slice(&type_names(kinds))
}

fn fetch(store: &WKWebsiteDataStore, kinds: &[SiteData], done: impl Fn(Vec<Retained<WKWebsiteDataRecord>>) + 'static) {
    let block = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
        let records = unsafe { records.as_ref() };
        done(records.iter().collect());
    });
    unsafe { store.fetchDataRecordsOfTypes_completionHandler(&type_set(kinds), &block) };
}

fn record_name(record: &WKWebsiteDataRecord) -> String {
    unsafe { record.displayName() }.to_string()
}

impl super::App {
    pub fn site_data_sites(&mut self, store: Store, reply: Reply<Vec<String>>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return fail_later(reply, "site data is read on the main thread");
        };
        let pending = Pending::new(mtm, reply, DATA_TIMEOUT);
        let data_store = self.data_store(store);
        fetch(&data_store, &SiteData::ALL, move |records| {
            let mut sites: Vec<String> = records.iter().map(|record| record_name(record)).collect();
            sites.sort();
            sites.dedup();
            pending.settle(Ok(sites));
        });
    }

    pub fn clear_site_data(&mut self, store: Store, sites: Vec<String>, kinds: Vec<SiteData>, reply: Reply<Vec<String>>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return fail_later(reply, "site data is cleared on the main thread");
        };
        if kinds.is_empty() {
            return fail_later(reply, "no kinds of site data were chosen");
        }
        let pending = Pending::new(mtm, reply, DATA_TIMEOUT);
        let data_store = self.data_store(store);
        let remover = data_store.clone();
        let types = type_set(&kinds);
        fetch(&data_store, &kinds, move |records| {
            let chosen: Vec<Retained<WKWebsiteDataRecord>> = records
                .into_iter()
                .filter(|record| sites.is_empty() || sites.iter().any(|site| site_matches(&record_name(record), site)))
                .collect();
            let mut names: Vec<String> = chosen.iter().map(|record| record_name(record)).collect();
            names.sort();
            names.dedup();
            if chosen.is_empty() {
                pending.settle(Ok(names));
                return;
            }
            let array = NSArray::from_retained_slice(&chosen);
            let pending = pending.clone();
            let block = RcBlock::new(move || pending.settle(Ok(names.clone())));
            unsafe { remover.removeDataOfTypes_forDataRecords_completionHandler(&types, &array, &block) };
        });
    }

    pub fn clear_recent_site_data(&mut self, store: Store, kinds: Vec<SiteData>, since_ms: i64, reply: Reply<()>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return fail_later(reply, "site data is cleared on the main thread");
        };
        if kinds.is_empty() || !kinds.iter().all(|kind| kind.limited_in_time()) {
            return fail_later(reply, "WebKit cannot limit this data to a span of time");
        }
        let pending = Pending::new(mtm, reply, DATA_TIMEOUT);
        let since = NSDate::dateWithTimeIntervalSince1970(since_ms as f64 / 1000.0);
        let block = RcBlock::new(move || pending.settle(Ok(())));
        unsafe { self.data_store(store).removeDataOfTypes_modifiedSince_completionHandler(&type_set(&kinds), &since, &block) };
    }
}
