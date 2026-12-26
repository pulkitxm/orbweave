use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_int;
use std::rc::Rc;
use std::time::Duration;

use super::dispatch::{Pending, fail_later};
use super::ffi::{
    GError, GValue, Ptr, borrowed, cstring, g_bytes_new, g_bytes_unref, g_object_new_with_properties, g_object_unref, g_value_init,
    g_value_set_enum, g_value_unset, take_error, webkit_user_script_unref,
};
use super::ffi_filters::{
    g_strfreev, webkit_autoplay_policy_get_type, webkit_policy_decision_use_with_policies,
    webkit_user_content_filter_store_fetch_identifiers, webkit_user_content_filter_store_fetch_identifiers_finish,
    webkit_user_content_filter_store_load, webkit_user_content_filter_store_load_finish, webkit_user_content_filter_store_new,
    webkit_user_content_filter_store_remove, webkit_user_content_filter_store_save, webkit_user_content_filter_store_save_finish,
    webkit_user_content_filter_unref, webkit_user_content_manager_add_filter, webkit_user_content_manager_remove_all_filters,
    webkit_user_content_manager_remove_filter_by_id, webkit_user_content_manager_remove_script, webkit_website_policies_get_type,
};
use super::private::private_dir;
use super::webview::add_user_script;
use crate::Autoplay;
use crate::types::{Reply, UserScript, WebViewId};

const APPLY_TIMEOUT: Duration = Duration::from_secs(30);
const PREPARE_TIMEOUT: Duration = Duration::from_secs(180);

struct Filter(Ptr);

impl Drop for Filter {
    fn drop(&mut self) {
        unsafe { webkit_user_content_filter_unref(self.0) };
    }
}

struct Attached {
    manager: Ptr,
    session: Ptr,
    ids: Vec<String>,
    generation: u64,
    referrer_script: Option<Ptr>,
}

struct Job {
    id: String,
    json: String,
    done: Box<dyn FnOnce(Result<(), String>)>,
}

thread_local! {
    static COMPILED: RefCell<HashMap<String, Filter>> = RefCell::new(HashMap::new());
    static STORE: Cell<Option<Ptr>> = const { Cell::new(None) };
    static ATTACHED: RefCell<HashMap<WebViewId, Attached>> = RefCell::new(HashMap::new());
}

pub(crate) fn attach(webview: WebViewId, manager: Ptr, session: Ptr) {
    let entry = Attached { manager, session, ids: Vec::new(), generation: 0, referrer_script: None };
    ATTACHED.with_borrow_mut(|attached| attached.insert(webview, entry));
}

pub(crate) fn detach(webview: WebViewId) {
    set_referrer_script(webview, None);
    if let Some(entry) = ATTACHED.with_borrow_mut(|attached| attached.remove(&webview)) {
        unsafe { webkit_user_content_manager_remove_all_filters(entry.manager) };
    }
}

pub(crate) fn manager(webview: WebViewId) -> Option<Ptr> {
    ATTACHED.with_borrow(|attached| attached.get(&webview).map(|entry| entry.manager))
}

pub(crate) fn session(webview: WebViewId) -> Option<Ptr> {
    ATTACHED.with_borrow(|attached| attached.get(&webview).map(|entry| entry.session))
}

pub(crate) fn set_referrer_script(webview: WebViewId, script: Option<&UserScript>) {
    ATTACHED.with_borrow_mut(|attached| {
        let Some(entry) = attached.get_mut(&webview) else {
            return;
        };
        if let Some(old) = entry.referrer_script.take() {
            unsafe {
                webkit_user_content_manager_remove_script(entry.manager, old);
                webkit_user_script_unref(old);
            }
        }
        entry.referrer_script = script.map(|script| add_user_script(entry.manager, script));
    });
}

fn website_policies(autoplay: Autoplay) -> Ptr {
    let mut value = GValue::zeroed();
    unsafe {
        g_value_init(&mut value, webkit_autoplay_policy_get_type());
        g_value_set_enum(&mut value, autoplay_policy(autoplay));
        let policies = g_object_new_with_properties(webkit_website_policies_get_type(), 1, [c"autoplay".as_ptr()].as_ptr(), &value);
        g_value_unset(&mut value);
        policies
    }
}

fn autoplay_policy(autoplay: Autoplay) -> c_int {
    match autoplay {
        Autoplay::Allow => 0,
        Autoplay::BlockAudible => 1,
        Autoplay::Block => 2,
    }
}

pub(crate) fn allow_navigation(decision: Ptr, url: &str) {
    let policies = website_policies(crate::protections::autoplay_for(url));
    unsafe {
        webkit_policy_decision_use_with_policies(decision, policies);
        g_object_unref(policies);
    }
}

fn store() -> Result<Ptr, String> {
    if let Some(store) = STORE.get() {
        return Ok(store);
    }
    let dir = orbweave_sys::paths::data_dir().join("content-rules");
    private_dir(&dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let path = cstring(&dir.to_string_lossy());
    let store = unsafe { webkit_user_content_filter_store_new(path.as_ptr()) };
    STORE.set(Some(store));
    Ok(store)
}

fn next_generation(webview: WebViewId) -> Option<u64> {
    ATTACHED.with_borrow_mut(|attached| {
        let entry = attached.get_mut(&webview)?;
        entry.generation += 1;
        Some(entry.generation)
    })
}

fn install(webview: WebViewId, generation: u64, ids: &[String]) {
    ATTACHED.with_borrow_mut(|attached| {
        let Some(entry) = attached.get_mut(&webview).filter(|entry| entry.generation == generation) else {
            return;
        };
        COMPILED.with_borrow(|compiled| {
            let ready: Vec<String> = ids.iter().filter(|id| compiled.contains_key(*id)).cloned().collect();
            for id in ready.iter().filter(|id| !entry.ids.contains(id)) {
                unsafe { webkit_user_content_manager_add_filter(entry.manager, compiled[id].0) };
            }
            for id in entry.ids.iter().filter(|id| !ready.contains(id)) {
                let id = cstring(id);
                unsafe { webkit_user_content_manager_remove_filter_by_id(entry.manager, id.as_ptr()) };
            }
            entry.ids = ready;
        });
    });
}

fn keep(id: String, filter: Ptr) {
    COMPILED.with_borrow_mut(|compiled| compiled.insert(id, Filter(filter)));
}

unsafe extern "C" fn on_loaded(store: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<Job>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let filter = unsafe { webkit_user_content_filter_store_load_finish(store, result, &mut error) };
    if !filter.is_null() {
        keep(job.id, filter);
        (job.done)(Ok(()));
        return;
    }
    let message = take_error(error);
    if job.json.is_empty() {
        (job.done)(Err(format!("the rule list {} is not prepared: {message}", job.id)));
        return;
    }
    let id = cstring(&job.id);
    unsafe {
        let source = g_bytes_new(job.json.as_ptr().cast(), job.json.len());
        let data = Box::into_raw(job).cast();
        webkit_user_content_filter_store_save(store, id.as_ptr(), source, std::ptr::null_mut(), Some(on_saved), data);
        g_bytes_unref(source);
    }
}

unsafe extern "C" fn on_saved(store: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<Job>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let filter = unsafe { webkit_user_content_filter_store_save_finish(store, result, &mut error) };
    if filter.is_null() {
        (job.done)(Err(take_error(error)));
        return;
    }
    keep(job.id, filter);
    (job.done)(Ok(()));
}

fn compile(lists: Vec<(String, String)>, done: impl FnOnce(Result<(), String>) + 'static) {
    let missing: Vec<(String, String)> =
        COMPILED.with_borrow(|compiled| lists.into_iter().filter(|(id, _)| !compiled.contains_key(id)).collect());
    if missing.is_empty() {
        return done(Ok(()));
    }
    let store = match store() {
        Ok(store) => store,
        Err(message) => return done(Err(message)),
    };
    let remaining = Rc::new(Cell::new(missing.len()));
    let failure: Rc<RefCell<Option<String>>> = Rc::default();
    let done = Rc::new(Cell::new(Some(done)));
    for (id, json) in missing {
        let (remaining, failure, done) = (Rc::clone(&remaining), Rc::clone(&failure), Rc::clone(&done));
        let key = cstring(&id);
        let finish = move |result: Result<(), String>| {
            if let Err(message) = result {
                *failure.borrow_mut() = Some(message);
            }
            remaining.set(remaining.get() - 1);
            if remaining.get() == 0
                && let Some(done) = done.take()
            {
                done(failure.take().map_or(Ok(()), Err));
            }
        };
        let data = Box::into_raw(Box::new(Job { id, json, done: Box::new(finish) })).cast();
        unsafe { webkit_user_content_filter_store_load(store, key.as_ptr(), std::ptr::null_mut(), Some(on_loaded), data) };
    }
}

unsafe extern "C" fn on_removed(_store: Ptr, _result: Ptr, _data: Ptr) {}

unsafe extern "C" fn on_identifiers(store: Ptr, result: Ptr, data: Ptr) {
    let mut wanted = *unsafe { Box::from_raw(data.cast::<Vec<String>>()) };
    ATTACHED.with_borrow(|attached| wanted.extend(attached.values().flat_map(|entry| entry.ids.iter().cloned())));
    COMPILED.with_borrow_mut(|compiled| compiled.retain(|id, _| wanted.contains(id)));
    let identifiers = unsafe { webkit_user_content_filter_store_fetch_identifiers_finish(store, result) };
    if identifiers.is_null() {
        return;
    }
    let mut cursor = identifiers;
    while !unsafe { *cursor }.is_null() {
        let id = unsafe { *cursor };
        if !wanted.contains(&borrowed(id)) {
            unsafe { webkit_user_content_filter_store_remove(store, id, std::ptr::null_mut(), Some(on_removed), std::ptr::null_mut()) };
        }
        cursor = unsafe { cursor.add(1) };
    }
    unsafe { g_strfreev(identifiers) };
}

fn prune(wanted: Vec<String>) {
    if let Ok(store) = store() {
        let data = Box::into_raw(Box::new(wanted)).cast();
        unsafe { webkit_user_content_filter_store_fetch_identifiers(store, std::ptr::null_mut(), Some(on_identifiers), data) };
    }
}

pub(crate) fn prepare(lists: Vec<(String, String)>, reply: Reply<()>) {
    let pending = Pending::new(reply, PREPARE_TIMEOUT);
    let ids: Vec<String> = lists.iter().map(|(id, _)| id.clone()).collect();
    compile(lists, move |result| {
        let prepared = result.is_ok();
        pending.settle(result);
        if prepared {
            prune(ids);
        }
        super::dispatch::idle(super::runtime::return_free_memory);
    });
}

pub(crate) fn apply(webview: WebViewId, lists: Vec<(String, String)>, reply: Reply<()>) {
    let Some(generation) = next_generation(webview) else {
        return fail_later(reply, "unknown web view");
    };
    let pending = Pending::new(reply, APPLY_TIMEOUT);
    let ids: Vec<String> = lists.iter().map(|(id, _)| id.clone()).collect();
    install(webview, generation, &ids);
    compile(lists, move |result| {
        install(webview, generation, &ids);
        pending.settle(result);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autoplay_values_match_the_engine() {
        assert_eq!([Autoplay::Allow, Autoplay::BlockAudible, Autoplay::Block].map(autoplay_policy), [0, 1, 2]);
    }
}
