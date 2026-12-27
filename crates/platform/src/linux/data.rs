use std::ffi::c_uint;
use std::time::Duration;

use super::dispatch::{Pending, fail_later};
use super::ffi::{
    FALSE, GError, GList, Ptr, borrowed, g_list_free, take_error, webkit_network_session_get_website_data_manager,
    webkit_website_data_manager_clear, webkit_website_data_manager_clear_finish,
};
use super::ffi_env::{
    g_list_prepend, webkit_website_data_get_name, webkit_website_data_manager_fetch, webkit_website_data_manager_fetch_finish,
    webkit_website_data_manager_remove, webkit_website_data_manager_remove_finish, webkit_website_data_unref,
};
use crate::slices::data::{SiteData, site_matches};
use crate::types::{Reply, Store};

const DATA_TIMEOUT: Duration = Duration::from_secs(60);

const MEMORY_CACHE: c_uint = 1 << 0;
const DISK_CACHE: c_uint = 1 << 1;
const OFFLINE_APPLICATION_CACHE: c_uint = 1 << 2;
const SESSION_STORAGE: c_uint = 1 << 3;
const LOCAL_STORAGE: c_uint = 1 << 4;
const INDEXED_DB: c_uint = 1 << 5;
const COOKIES: c_uint = 1 << 6;
const DEVICE_ID_HASH_SALT: c_uint = 1 << 7;
const SERVICE_WORKERS: c_uint = 1 << 10;
const HSTS_CACHE: c_uint = 1 << 8;
const DOM_CACHE: c_uint = 1 << 11;

fn type_mask(kinds: &[SiteData]) -> c_uint {
    kinds.iter().fold(0, |mask, kind| {
        mask | match kind {
            SiteData::Cookies => COOKIES | DEVICE_ID_HASH_SALT,
            SiteData::Storage => SESSION_STORAGE | LOCAL_STORAGE | INDEXED_DB | SERVICE_WORKERS,
            SiteData::Cache => MEMORY_CACHE | DISK_CACHE | OFFLINE_APPLICATION_CACHE | DOM_CACHE | HSTS_CACHE,
        }
    })
}

struct Record(Ptr);

impl Record {
    fn name(&self) -> String {
        borrowed(unsafe { webkit_website_data_get_name(self.0) })
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        unsafe { webkit_website_data_unref(self.0) };
    }
}

fn names(records: &[Record]) -> Vec<String> {
    let mut names: Vec<String> = records.iter().map(Record::name).collect();
    names.sort();
    names.dedup();
    names
}

type Fetched = Box<dyn FnOnce(Result<Vec<Record>, String>)>;

unsafe extern "C" fn on_fetched(manager: Ptr, result: Ptr, data: Ptr) {
    let done = unsafe { Box::from_raw(data.cast::<Fetched>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let list = unsafe { webkit_website_data_manager_fetch_finish(manager, result, &mut error) };
    if !error.is_null() {
        return done(Err(take_error(error)));
    }
    let mut records = Vec::new();
    let mut node = list;
    while !node.is_null() {
        records.push(Record(unsafe { (*node).data }));
        node = unsafe { (*node).next };
    }
    unsafe { g_list_free(list) };
    done(Ok(records));
}

fn fetch(manager: Ptr, types: c_uint, done: impl FnOnce(Result<Vec<Record>, String>) + 'static) {
    let done: Fetched = Box::new(done);
    let data = Box::into_raw(Box::new(done)).cast();
    unsafe { webkit_website_data_manager_fetch(manager, types, std::ptr::null_mut(), Some(on_fetched), data) };
}

struct Removal {
    pending: Pending<Vec<String>>,
    names: Vec<String>,
}

impl Removal {
    unsafe fn settle(data: Ptr, succeeded: bool, error: *mut GError) {
        let removal = unsafe { Box::from_raw(data.cast::<Self>()) };
        removal.pending.settle(if succeeded { Ok(removal.names) } else { Err(take_error(error)) });
    }
}

unsafe extern "C" fn on_removed(manager: Ptr, result: Ptr, data: Ptr) {
    let mut error: *mut GError = std::ptr::null_mut();
    let succeeded = unsafe { webkit_website_data_manager_remove_finish(manager, result, &mut error) } != FALSE;
    unsafe { Removal::settle(data, succeeded, error) };
}

unsafe extern "C" fn on_cleared(manager: Ptr, result: Ptr, data: Ptr) {
    let mut error: *mut GError = std::ptr::null_mut();
    let succeeded = unsafe { webkit_website_data_manager_clear_finish(manager, result, &mut error) } != FALSE;
    unsafe { Removal::settle(data, succeeded, error) };
}

fn clear_all(manager: Ptr, types: c_uint, records: &[Record], pending: Pending<Vec<String>>) {
    let data = Box::into_raw(Box::new(Removal { pending, names: names(records) })).cast();
    unsafe { webkit_website_data_manager_clear(manager, types, 0, std::ptr::null_mut(), Some(on_cleared), data) };
}

fn remove(manager: Ptr, types: c_uint, records: &[Record], pending: Pending<Vec<String>>) {
    let names = names(records);
    if records.is_empty() {
        return pending.settle(Ok(names));
    }
    let list = records.iter().fold(std::ptr::null_mut::<GList>(), |list, record| unsafe { g_list_prepend(list, record.0) });
    let data = Box::into_raw(Box::new(Removal { pending, names })).cast();
    unsafe {
        webkit_website_data_manager_remove(manager, types, list, std::ptr::null_mut(), Some(on_removed), data);
        g_list_free(list);
    }
}

impl super::App {
    fn website_data(&mut self, store: Store) -> Ptr {
        unsafe { webkit_network_session_get_website_data_manager(self.session(store)) }
    }

    pub fn site_data_sites(&mut self, store: Store, reply: Reply<Vec<String>>) {
        let pending = Pending::new(reply, DATA_TIMEOUT);
        fetch(self.website_data(store), type_mask(&SiteData::ALL), move |records| {
            pending.settle(records.map(|records| names(&records)));
        });
    }

    pub fn lasting_sites(&mut self, store: Store, reply: Reply<Vec<String>>) {
        self.cookies(
            store,
            Box::new(move |app, cookies| {
                let pending = Pending::new(reply, DATA_TIMEOUT);
                let cookies = match cookies {
                    Ok(cookies) => cookies.into_iter().filter(|cookie| cookie.expires.is_some()),
                    Err(error) => return pending.settle(Err(error)),
                };
                let mut sites: Vec<String> = cookies.map(|cookie| cookie.domain.trim_start_matches('.').to_owned()).collect();
                fetch(app.website_data(store), LOCAL_STORAGE | INDEXED_DB | SERVICE_WORKERS, move |records| {
                    pending.settle(records.map(|records| {
                        sites.extend(names(&records));
                        sites.sort();
                        sites.dedup();
                        sites
                    }));
                });
            }),
        );
    }

    pub fn clear_site_data(&mut self, store: Store, sites: Vec<String>, kinds: Vec<SiteData>, reply: Reply<Vec<String>>) {
        if kinds.is_empty() {
            return fail_later(reply, "no kinds of site data were chosen");
        }
        let pending = Pending::new(reply, DATA_TIMEOUT);
        let manager = self.website_data(store);
        let types = type_mask(&kinds);
        fetch(manager, types, move |records| match records {
            Err(error) => pending.settle(Err(error)),
            Ok(records) if sites.is_empty() => clear_all(manager, types, &records, pending),
            Ok(mut records) => {
                records.retain(|record| sites.iter().any(|site| site_matches(&record.name(), site)));
                remove(manager, types, &records, pending);
            }
        });
    }

    pub fn clear_recent_site_data(&mut self, store: Store, kinds: Vec<SiteData>, since_ms: i64, reply: Reply<()>) {
        if kinds.is_empty() || !kinds.iter().all(|kind| kind.limited_in_time()) {
            return fail_later(reply, "WebKitGTK cannot limit this data to a span of time");
        }
        let pending =
            Pending::new(Box::new(move |app, cleared: Result<Vec<String>, String>| reply(app, cleared.map(|_| ()))), DATA_TIMEOUT);
        clear_span(self.website_data(store), type_mask(&kinds), span_until(since_ms, orbweave_sys::now_ms()), pending);
    }
}

fn span_until(since_ms: i64, now_ms: i64) -> i64 {
    now_ms.saturating_sub(since_ms).max(1).saturating_mul(1000)
}

fn clear_span(manager: Ptr, types: c_uint, span: i64, pending: Pending<Vec<String>>) {
    let data = Box::into_raw(Box::new(Removal { pending, names: Vec::new() })).cast();
    unsafe { webkit_website_data_manager_clear(manager, types, span, std::ptr::null_mut(), Some(on_cleared), data) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_is_in_microseconds_and_never_the_zero_that_means_everything() {
        assert_eq!(span_until(1_000, 4_000), 3_000_000);
        assert_eq!(span_until(4_000, 4_000), 1_000);
        assert_eq!(span_until(5_000, 4_000), 1_000);
        assert!(span_until(i64::MIN, i64::MAX) > 0);
    }

    #[test]
    fn kinds_cover_separate_engine_data_types() {
        let masks = SiteData::ALL.map(|kind| type_mask(&[kind]));
        for (index, mask) in masks.iter().enumerate() {
            assert_ne!(*mask, 0);
            assert!(masks.iter().skip(index + 1).all(|other| mask & other == 0));
        }
        assert_eq!(type_mask(&SiteData::ALL), masks.iter().sum::<c_uint>());
        assert_eq!(type_mask(&[]), 0);
    }
}
