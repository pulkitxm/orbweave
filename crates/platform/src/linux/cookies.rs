use std::cell::Cell;
use std::ffi::c_int;
use std::rc::Rc;
use std::time::Duration;

use super::dispatch::Pending;
use super::ffi::{
    FALSE, GError, GList, Ptr, borrowed, cstring, g_date_time_new_from_unix_utc, g_date_time_to_unix, g_date_time_unref, g_list_free,
    gbool, soup_cookie_free, soup_cookie_get_domain, soup_cookie_get_expires, soup_cookie_get_http_only, soup_cookie_get_name,
    soup_cookie_get_path, soup_cookie_get_same_site_policy, soup_cookie_get_secure, soup_cookie_get_value, soup_cookie_new,
    soup_cookie_set_expires, soup_cookie_set_http_only, soup_cookie_set_same_site_policy, soup_cookie_set_secure, take_error,
    webkit_cookie_manager_add_cookie, webkit_cookie_manager_add_cookie_finish, webkit_cookie_manager_get_all_cookies,
    webkit_cookie_manager_get_all_cookies_finish, webkit_website_data_manager_clear, webkit_website_data_manager_clear_finish,
};
use super::ffi_env::{webkit_cookie_manager_delete_cookie, webkit_cookie_manager_delete_cookie_finish};
use crate::cookie_fields::{cookie_path, same_site_name, same_site_property};
use crate::slices::env::CookieKey;
use crate::types::{Cookie, Reply};

const COOKIE_TIMEOUT: Duration = Duration::from_secs(30);
const SESSION_COOKIE: c_int = -1;
const WEBSITE_DATA_ALL: u32 = 4095;

pub(crate) fn same_site_policy(name: &str) -> Option<c_int> {
    match name {
        "none" => Some(0),
        "lax" => Some(1),
        "strict" => Some(2),
        _ => None,
    }
}

pub(crate) fn same_site_label(policy: c_int) -> Option<&'static str> {
    match policy {
        0 => Some("none"),
        1 => Some("lax"),
        2 => Some("strict"),
        _ => None,
    }
}

fn from_native(cookie: Ptr) -> Cookie {
    let expires = unsafe { soup_cookie_get_expires(cookie) };
    Cookie {
        name: borrowed(unsafe { soup_cookie_get_name(cookie) }),
        value: borrowed(unsafe { soup_cookie_get_value(cookie) }),
        domain: borrowed(unsafe { soup_cookie_get_domain(cookie) }),
        path: borrowed(unsafe { soup_cookie_get_path(cookie) }),
        expires: (!expires.is_null()).then(|| unsafe { g_date_time_to_unix(expires) } as f64),
        secure: unsafe { soup_cookie_get_secure(cookie) } != FALSE,
        http_only: unsafe { soup_cookie_get_http_only(cookie) } != FALSE,
        same_site: same_site_name(same_site_label(unsafe { soup_cookie_get_same_site_policy(cookie) })),
    }
}

fn to_native(cookie: &Cookie) -> Ptr {
    let (name, value, domain, path) =
        (cstring(&cookie.name), cstring(&cookie.value), cstring(&cookie.domain), cstring(cookie_path(&cookie.path)));
    let native = unsafe { soup_cookie_new(name.as_ptr(), value.as_ptr(), domain.as_ptr(), path.as_ptr(), SESSION_COOKIE) };
    unsafe {
        if let Some(expires) = cookie.expires {
            let date = g_date_time_new_from_unix_utc(expires.floor() as i64);
            if !date.is_null() {
                soup_cookie_set_expires(native, date);
                g_date_time_unref(date);
            }
        }
        soup_cookie_set_secure(native, gbool(cookie.secure));
        soup_cookie_set_http_only(native, gbool(cookie.http_only));
        if let Some(policy) = same_site_property(cookie.same_site.as_deref()).and_then(same_site_policy) {
            soup_cookie_set_same_site_policy(native, policy);
        }
    }
    native
}

unsafe extern "C" fn on_cookies(source: Ptr, result: Ptr, data: Ptr) {
    let pending = unsafe { Pending::<Vec<Cookie>>::from_raw(data) };
    let mut error: *mut GError = std::ptr::null_mut();
    let list = unsafe { webkit_cookie_manager_get_all_cookies_finish(source, result, &mut error) };
    if list.is_null() && !error.is_null() {
        pending.settle(Err(take_error(error)));
        return;
    }
    let mut cookies = Vec::new();
    let mut node: *mut GList = list;
    while !node.is_null() {
        let cookie = unsafe { (*node).data };
        if !cookie.is_null() {
            cookies.push(from_native(cookie));
            unsafe { soup_cookie_free(cookie) };
        }
        node = unsafe { (*node).next };
    }
    if !list.is_null() {
        unsafe { g_list_free(list) };
    }
    pending.settle(Ok(cookies));
}

pub(crate) fn read(manager: Ptr, reply: Reply<Vec<Cookie>>) {
    let data = Pending::new(reply, COOKIE_TIMEOUT).into_raw();
    unsafe { webkit_cookie_manager_get_all_cookies(manager, std::ptr::null_mut(), Some(on_cookies), data) };
}

struct WriteJob {
    pending: Pending<()>,
    remaining: Rc<Cell<usize>>,
}

unsafe extern "C" fn on_cookie_added(source: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<WriteJob>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    if unsafe { webkit_cookie_manager_add_cookie_finish(source, result, &mut error) } == FALSE {
        job.pending.settle(Err(take_error(error)));
        return;
    }
    job.remaining.set(job.remaining.get().saturating_sub(1));
    if job.remaining.get() == 0 {
        job.pending.settle(Ok(()));
    }
}

pub(crate) fn write(manager: Ptr, cookies: &[Cookie], reply: Reply<()>) {
    let pending = Pending::new(reply, COOKIE_TIMEOUT);
    if let Some(bad) = cookies.iter().find(|cookie| cookie.name.is_empty() || cookie.domain.is_empty()) {
        pending.settle(Err(format!("cookie {} for {} is invalid", bad.name, bad.domain)));
        return;
    }
    if cookies.is_empty() {
        pending.settle(Ok(()));
        return;
    }
    let remaining = Rc::new(Cell::new(cookies.len()));
    for cookie in cookies {
        let native = to_native(cookie);
        let job = Box::new(WriteJob { pending: pending.clone(), remaining: Rc::clone(&remaining) });
        let data = Box::into_raw(job).cast();
        unsafe {
            webkit_cookie_manager_add_cookie(manager, native, std::ptr::null_mut(), Some(on_cookie_added), data);
            soup_cookie_free(native);
        }
    }
}

struct DeleteJob {
    pending: Pending<usize>,
    remaining: Rc<Cell<usize>>,
    total: usize,
}

unsafe extern "C" fn on_cookie_deleted(source: Ptr, result: Ptr, data: Ptr) {
    let job = unsafe { Box::from_raw(data.cast::<DeleteJob>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    if unsafe { webkit_cookie_manager_delete_cookie_finish(source, result, &mut error) } == FALSE {
        job.pending.settle(Err(take_error(error)));
        return;
    }
    job.remaining.set(job.remaining.get().saturating_sub(1));
    if job.remaining.get() == 0 {
        job.pending.settle(Ok(job.total));
    }
}

pub(crate) fn matches_key(cookie: &Cookie, key: &CookieKey) -> bool {
    key.name == cookie.name && key.domain == cookie.domain && key.path == cookie.path
}

fn delete_all(manager: Ptr, cookies: &[Cookie], pending: Pending<usize>) {
    let total = cookies.len();
    if total == 0 {
        return pending.settle(Ok(0));
    }
    let remaining = Rc::new(Cell::new(total));
    for cookie in cookies {
        let native = to_native(cookie);
        let job = Box::new(DeleteJob { pending: pending.clone(), remaining: Rc::clone(&remaining), total });
        let data = Box::into_raw(job).cast();
        unsafe {
            webkit_cookie_manager_delete_cookie(manager, native, std::ptr::null_mut(), Some(on_cookie_deleted), data);
            soup_cookie_free(native);
        }
    }
}

pub(crate) fn delete(manager: Ptr, keys: Vec<CookieKey>, reply: Reply<usize>) {
    let pending = Pending::new(reply, COOKIE_TIMEOUT);
    read(
        manager,
        Box::new(move |_, result| match result {
            Ok(mut cookies) => {
                cookies.retain(|cookie| keys.iter().any(|key| matches_key(cookie, key)));
                delete_all(manager, &cookies, pending);
            }
            Err(error) => pending.settle(Err(error)),
        }),
    );
}

unsafe extern "C" fn on_cleared(source: Ptr, result: Ptr, data: Ptr) {
    let pending = unsafe { Pending::<()>::from_raw(data) };
    let mut error: *mut GError = std::ptr::null_mut();
    if unsafe { webkit_website_data_manager_clear_finish(source, result, &mut error) } == FALSE {
        pending.settle(Err(take_error(error)));
    } else {
        pending.settle(Ok(()));
    }
}

pub(crate) fn clear(manager: Ptr, reply: Reply<()>) {
    let data = Pending::new(reply, COOKIE_TIMEOUT).into_raw();
    unsafe { webkit_website_data_manager_clear(manager, WEBSITE_DATA_ALL, 0, std::ptr::null_mut(), Some(on_cleared), data) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_site_policies_round_trip() {
        for name in ["none", "lax", "strict"] {
            assert_eq!(same_site_policy(name).and_then(same_site_label), Some(name));
        }
        assert_eq!(same_site_policy("other"), None);
        assert_eq!(same_site_label(7), None);
    }

    #[test]
    fn cookies_match_their_exact_key() {
        let cookie = Cookie {
            name: "sid".into(),
            value: "synthetic".into(),
            domain: ".example.com".into(),
            path: "/".into(),
            expires: None,
            secure: false,
            http_only: true,
            same_site: None,
        };
        let key = |name: &str, domain: &str, path: &str| CookieKey { name: name.into(), domain: domain.into(), path: path.into() };
        assert!(matches_key(&cookie, &key("sid", ".example.com", "/")));
        assert!(!matches_key(&cookie, &key("theme", ".example.com", "/")));
        assert!(!matches_key(&cookie, &key("sid", "example.com", "/")));
        assert!(!matches_key(&cookie, &key("sid", ".example.com", "/app")));
    }
}
