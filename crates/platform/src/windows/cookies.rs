use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_COOKIE_SAME_SITE_KIND, COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX, COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
    COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_13, ICoreWebView2Cookie,
    ICoreWebView2CookieList, ICoreWebView2CookieManager, ICoreWebView2Profile2,
};
use webview2_com::{ClearBrowsingDataCompletedHandler, GetCookiesCompletedHandler};
use windows::core::{BOOL, Interface};

use super::dispatch::{self, Pending};
use super::strings::{error_text, hstring, read};
use crate::cookie_fields::{cookie_path, same_site_name, same_site_property};
use crate::env_sites::cookie_host;
use crate::slices::env::CookieKey;
use crate::types::Cookie;

const REMOVAL_CHECKS: u32 = 40;
const REMOVAL_PAUSE: Duration = Duration::from_millis(50);

fn manager(webview: &ICoreWebView2) -> Result<ICoreWebView2CookieManager, String> {
    let webview = webview.cast::<ICoreWebView2_2>().map_err(|error| error_text(&error))?;
    unsafe { webview.CookieManager() }.map_err(|error| error_text(&error))
}

fn flag(getter: impl FnOnce(*mut BOOL) -> windows::core::Result<()>) -> bool {
    let mut value = BOOL::default();
    getter(&mut value).is_ok() && value.as_bool()
}

fn same_site_text(kind: COREWEBVIEW2_COOKIE_SAME_SITE_KIND) -> Option<&'static str> {
    match kind {
        COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE => Some("none"),
        COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX => Some("lax"),
        COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT => Some("strict"),
        _ => None,
    }
}

fn same_site_kind(text: &str) -> COREWEBVIEW2_COOKIE_SAME_SITE_KIND {
    match text {
        "none" => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
        "strict" => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
        _ => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
    }
}

fn from_native(cookie: &ICoreWebView2Cookie) -> Cookie {
    let mut expires = 0.0;
    let session = flag(|value| unsafe { cookie.IsSession(value) });
    let _ = unsafe { cookie.Expires(&mut expires) };
    let mut kind = COREWEBVIEW2_COOKIE_SAME_SITE_KIND::default();
    let same_site = unsafe { cookie.SameSite(&mut kind) }.ok().and_then(|()| same_site_text(kind));
    Cookie {
        name: read(|value| unsafe { cookie.Name(value) }).unwrap_or_default(),
        value: read(|value| unsafe { cookie.Value(value) }).unwrap_or_default(),
        domain: read(|value| unsafe { cookie.Domain(value) }).unwrap_or_default(),
        path: read(|value| unsafe { cookie.Path(value) }).unwrap_or_default(),
        expires: (!session && expires >= 0.0).then_some(expires),
        secure: flag(|value| unsafe { cookie.IsSecure(value) }),
        http_only: flag(|value| unsafe { cookie.IsHttpOnly(value) }),
        same_site: same_site_name(same_site),
    }
}

fn list(cookies: &ICoreWebView2CookieList) -> Vec<ICoreWebView2Cookie> {
    let mut count = 0u32;
    let _ = unsafe { cookies.Count(&mut count) };
    (0..count).filter_map(|index| unsafe { cookies.GetValueAtIndex(index) }.ok()).collect()
}

type Fetched = Box<dyn FnOnce(Result<Vec<ICoreWebView2Cookie>, String>)>;

fn fetch(webview: &ICoreWebView2, done: impl FnOnce(Result<Vec<ICoreWebView2Cookie>, String>) + 'static) {
    let manager = match manager(webview) {
        Ok(manager) => manager,
        Err(error) => return done(Err(error)),
    };
    let slot: Rc<RefCell<Option<Fetched>>> = Rc::new(RefCell::new(Some(Box::new(done))));
    let callback_slot = Rc::clone(&slot);
    let handler = GetCookiesCompletedHandler::create(Box::new(move |result, cookies| {
        let done = callback_slot.borrow_mut().take();
        if let Some(done) = done {
            done(result.map(|()| cookies.as_ref().map(list).unwrap_or_default()).map_err(|error| error_text(&error)));
        }
        Ok(())
    }));
    if let Err(error) = unsafe { manager.GetCookies(&hstring(""), &handler) } {
        let done = slot.borrow_mut().take();
        if let Some(done) = done {
            done(Err(error_text(&error)));
        }
    }
}

pub(crate) fn read_all(webview: &ICoreWebView2, pending: Pending<Vec<Cookie>>) {
    fetch(webview, move |cookies| pending.settle(cookies.map(|cookies| cookies.iter().map(from_native).collect())));
}

fn key_of(cookie: &ICoreWebView2Cookie) -> CookieKey {
    CookieKey {
        name: read(|value| unsafe { cookie.Name(value) }).unwrap_or_default(),
        domain: read(|value| unsafe { cookie.Domain(value) }).unwrap_or_default(),
        path: read(|value| unsafe { cookie.Path(value) }).unwrap_or_default(),
    }
}

pub(crate) fn hosts(webview: &ICoreWebView2, done: impl FnOnce(Result<Vec<String>, String>) + 'static) {
    fetch(webview, move |cookies| done(cookies.map(|cookies| cookies.iter().map(|cookie| cookie_host(&key_of(cookie).domain)).collect())));
}

pub(crate) fn remove(
    webview: &ICoreWebView2,
    matches: impl Fn(&CookieKey) -> bool + 'static,
    done: impl FnOnce(Result<Vec<CookieKey>, String>) + 'static,
) {
    let target = webview.clone();
    fetch(webview, move |cookies| {
        let mut found = match cookies {
            Ok(cookies) => cookies.into_iter().map(|cookie| (key_of(&cookie), cookie)).collect::<Vec<_>>(),
            Err(error) => return done(Err(error)),
        };
        found.retain(|(key, _)| matches(key));
        if found.is_empty() {
            return done(Ok(Vec::new()));
        }
        let deleted = manager(&target).and_then(|manager| {
            found.iter().try_for_each(|(_, cookie)| unsafe { manager.DeleteCookie(cookie) }).map_err(|error| error_text(&error))
        });
        if let Err(error) = deleted {
            return done(Err(error));
        }
        await_removal(target, found.into_iter().map(|(key, _)| key).collect(), REMOVAL_CHECKS, done);
    });
}

fn await_removal(
    webview: ICoreWebView2,
    removed: Vec<CookieKey>,
    checks: u32,
    done: impl FnOnce(Result<Vec<CookieKey>, String>) + 'static,
) {
    fetch(&webview.clone(), move |cookies| {
        let left: Vec<CookieKey> = match cookies {
            Ok(cookies) => cookies.iter().map(key_of).collect(),
            Err(error) => return done(Err(error)),
        };
        if checks > 0 && removed.iter().any(|key| left.contains(key)) {
            dispatch::after(REMOVAL_PAUSE, move || await_removal(webview, removed, checks - 1, done));
            return;
        }
        done(Ok(removed.into_iter().filter(|key| !left.contains(key)).collect()));
    });
}

fn to_native(manager: &ICoreWebView2CookieManager, cookie: &Cookie) -> windows::core::Result<ICoreWebView2Cookie> {
    unsafe {
        let native = manager.CreateCookie(
            &hstring(&cookie.name),
            &hstring(&cookie.value),
            &hstring(&cookie.domain),
            &hstring(cookie_path(&cookie.path)),
        )?;
        native.SetIsSecure(cookie.secure)?;
        native.SetIsHttpOnly(cookie.http_only)?;
        if let Some(expires) = cookie.expires {
            native.SetExpires(expires)?;
        }
        if let Some(policy) = same_site_property(cookie.same_site.as_deref()) {
            native.SetSameSite(same_site_kind(policy))?;
        }
        Ok(native)
    }
}

pub(crate) fn write(webview: &ICoreWebView2, cookies: &[Cookie], pending: Pending<()>) {
    let manager = match manager(webview) {
        Ok(manager) => manager,
        Err(error) => {
            pending.settle(Err(error));
            return;
        }
    };
    for cookie in cookies {
        let added = to_native(&manager, cookie).and_then(|native| unsafe { manager.AddOrUpdateCookie(&native) });
        if let Err(error) = added {
            pending.settle(Err(format!("cookie {} for {} is invalid: {}", cookie.name, cookie.domain, error_text(&error))));
            return;
        }
    }
    pending.settle(Ok(()));
}

pub(crate) fn clear(webview: &ICoreWebView2, pending: Pending<()>) {
    let profile = webview
        .cast::<ICoreWebView2_13>()
        .and_then(|webview| unsafe { webview.Profile() })
        .and_then(|profile| profile.cast::<ICoreWebView2Profile2>());
    let profile = match profile {
        Ok(profile) => profile,
        Err(error) => {
            pending.settle(Err(error_text(&error)));
            return;
        }
    };
    let settle = pending.clone();
    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
        settle.settle(result.map_err(|error| error_text(&error)));
        Ok(())
    }));
    if let Err(error) = unsafe { profile.ClearBrowsingDataAll(&handler) } {
        pending.settle(Err(error_text(&error)));
    }
}
