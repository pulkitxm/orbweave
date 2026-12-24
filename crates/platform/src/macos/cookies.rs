use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSDate, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookiePropertyKey,
    NSHTTPCookieSameSitePolicy, NSHTTPCookieSecure, NSHTTPCookieValue, NSMutableDictionary, ns_string,
};
use objc2_web_kit::WKWebsiteDataStore;

use super::dispatch::Pending;
use super::strings::ns;
use crate::cookie_fields::{cookie_path, same_site_name, same_site_property};
use crate::types::{Cookie, Reply};

const COOKIE_TIMEOUT: Duration = Duration::from_secs(30);

fn from_native(cookie: &NSHTTPCookie) -> Cookie {
    let same_site = cookie.sameSitePolicy().map(|policy| policy.to_string());
    Cookie {
        name: cookie.name().to_string(),
        value: cookie.value().to_string(),
        domain: cookie.domain().to_string(),
        path: cookie.path().to_string(),
        expires: cookie.expiresDate().map(|date| date.timeIntervalSince1970()),
        secure: cookie.isSecure(),
        http_only: cookie.isHTTPOnly(),
        same_site: same_site_name(same_site.as_deref()),
    }
}

fn to_native(cookie: &Cookie) -> Option<Retained<NSHTTPCookie>> {
    let properties: Retained<NSMutableDictionary<NSHTTPCookiePropertyKey, AnyObject>> = NSMutableDictionary::new();
    let insert = |key: &NSHTTPCookiePropertyKey, value: &AnyObject| properties.insert(key, value);
    unsafe {
        insert(NSHTTPCookieName, ns(&cookie.name).as_ref());
        insert(NSHTTPCookieValue, ns(&cookie.value).as_ref());
        insert(NSHTTPCookieDomain, ns(&cookie.domain).as_ref());
        insert(NSHTTPCookiePath, ns(cookie_path(&cookie.path)).as_ref());
        if cookie.secure {
            insert(NSHTTPCookieSecure, ns_string!("TRUE").as_ref());
        }
        if let Some(expires) = cookie.expires {
            insert(NSHTTPCookieExpires, NSDate::dateWithTimeIntervalSince1970(expires).as_ref());
        }
        if let Some(policy) = same_site_property(cookie.same_site.as_deref()) {
            insert(NSHTTPCookieSameSitePolicy, ns(policy).as_ref());
        }
    }
    if cookie.http_only {
        insert(ns_string!("HttpOnly"), ns_string!("TRUE").as_ref());
    }
    unsafe { NSHTTPCookie::cookieWithProperties(&properties) }
}

pub(crate) fn read(mtm: MainThreadMarker, store: &WKWebsiteDataStore, reply: Reply<Vec<Cookie>>) {
    let pending = Pending::new(mtm, reply, COOKIE_TIMEOUT);
    let block = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
        let cookies = unsafe { cookies.as_ref() };
        pending.settle(Ok(cookies.iter().map(|cookie| from_native(&cookie)).collect()));
    });
    unsafe { store.httpCookieStore().getAllCookies(&block) };
}

pub(crate) fn write(mtm: MainThreadMarker, store: &WKWebsiteDataStore, cookies: &[Cookie], reply: Reply<()>) {
    let pending = Pending::new(mtm, reply, COOKIE_TIMEOUT);
    let mut native = Vec::with_capacity(cookies.len());
    for cookie in cookies {
        match to_native(cookie) {
            Some(cookie) => native.push(cookie),
            None => {
                pending.settle(Err(format!("cookie {} for {} is invalid", cookie.name, cookie.domain)));
                return;
            }
        }
    }
    if native.is_empty() {
        pending.settle(Ok(()));
        return;
    }
    let remaining = Rc::new(Cell::new(native.len()));
    let cookie_store = unsafe { store.httpCookieStore() };
    for cookie in native {
        let pending = pending.clone();
        let remaining = Rc::clone(&remaining);
        let block = RcBlock::new(move || {
            remaining.set(remaining.get().saturating_sub(1));
            if remaining.get() == 0 {
                pending.settle(Ok(()));
            }
        });
        unsafe { cookie_store.setCookie_completionHandler(&cookie, Some(&block)) };
    }
}

pub(crate) fn clear(mtm: MainThreadMarker, store: &WKWebsiteDataStore, reply: Reply<()>) {
    let pending = Pending::new(mtm, reply, COOKIE_TIMEOUT);
    let block = RcBlock::new(move || pending.settle(Ok(())));
    unsafe {
        store.removeDataOfTypes_modifiedSince_completionHandler(
            &WKWebsiteDataStore::allWebsiteDataTypes(mtm),
            &NSDate::distantPast(),
            &block,
        );
    }
}
