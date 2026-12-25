use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_TIP, NIIF_NONE, NIIF_RESPECT_QUIET_TIME, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};

use super::app::Access;
use super::dispatch::{self, Pending, message_window};
use super::{cdp, cookies, download};
use crate::env_plan::{Emulation, ZONE_IDENTIFIER, balloon_text, fixed_units, marked_as_downloaded};
use crate::slices::env::{CookieKey, NativeEmulation};
use crate::types::{Reply, Store, WebViewId};

const COOKIE_TIMEOUT: Duration = Duration::from_secs(30);
const NOTIFICATION_LIFETIME: Duration = Duration::from_secs(15);
const NOTIFICATION_ICON: u32 = 1;

#[derive(Default)]
struct Tracked {
    wanted: Emulation,
    applied: Emulation,
}

thread_local! {
    static EMULATIONS: RefCell<HashMap<WebViewId, Tracked>> = RefCell::new(HashMap::new());
    static NOTIFICATIONS: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn sync_emulation(id: WebViewId, webview: &ICoreWebView2) {
    let calls = EMULATIONS.with_borrow_mut(|emulations| {
        let Some(tracked) = emulations.get_mut(&id) else {
            return Vec::new();
        };
        let calls = tracked.wanted.calls_after(&tracked.applied);
        tracked.applied = tracked.wanted.clone();
        calls
    });
    for (method, params) in calls {
        cdp::call(webview, method, &params, move |result| {
            if let Err(error) = result {
                eprintln!("orbweave-platform: {method}: {error}");
            }
        });
    }
}

pub(crate) fn forget(id: WebViewId) {
    EMULATIONS.with_borrow_mut(|emulations| emulations.remove(&id));
    download::set_directory(id, None);
}

fn notification() -> Option<NOTIFYICONDATAW> {
    Some(NOTIFYICONDATAW {
        cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).ok()?,
        hWnd: message_window()?,
        uID: NOTIFICATION_ICON,
        ..NOTIFYICONDATAW::default()
    })
}

fn send_notification(title: &str, body: &str) -> bool {
    let Some(mut data) = notification() else {
        return false;
    };
    let (title, body) = balloon_text(title, body);
    data.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
    data.hIcon = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    data.szTip = fixed_units("orbweave");
    data.szInfoTitle = fixed_units(title);
    data.szInfo = fixed_units(body);
    data.dwInfoFlags = NIIF_NONE | NIIF_RESPECT_QUIET_TIME;
    let shown = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() || Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
    if shown {
        let current = NOTIFICATIONS.get() + 1;
        NOTIFICATIONS.set(current);
        dispatch::after(NOTIFICATION_LIFETIME, move || {
            if NOTIFICATIONS.get() == current
                && let Some(data) = notification()
            {
                let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
            }
        });
    }
    shown
}

fn quarantine(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    if std::fs::read(&stream).is_ok_and(|existing| marked_as_downloaded(&String::from_utf8_lossy(&existing))) {
        return true;
    }
    std::fs::write(&stream, ZONE_IDENTIFIER).is_ok()
}

impl super::App {
    pub fn env_emulate(&mut self, webview: WebViewId, emulation: &NativeEmulation) -> Vec<&'static str> {
        let access = self.access(webview);
        if matches!(access, Access::Gone(_)) {
            return vec!["tab"];
        }
        let unsupported = EMULATIONS.with_borrow_mut(|emulations| emulations.entry(webview).or_default().wanted.merge(emulation));
        match access {
            Access::Live(live) => sync_emulation(webview, &live.webview),
            _ => self.queue(
                webview,
                Box::new(move |app| {
                    if let Access::Live(live) = app.access(webview) {
                        sync_emulation(webview, &live.webview);
                    }
                }),
            ),
        }
        unsupported
    }

    pub fn env_set_download_directory(&mut self, webview: WebViewId, dir: Option<PathBuf>) {
        download::set_directory(webview, dir);
    }

    pub fn env_cancel_download(&mut self, id: u32) -> bool {
        download::cancel(id)
    }

    pub fn env_quarantine(&mut self, path: &Path) -> bool {
        quarantine(path)
    }

    pub fn env_notify(&mut self, title: &str, body: &str) -> bool {
        !crate::hidden::is_hidden() && send_notification(title, body)
    }

    pub fn env_pdf_text(&mut self, _path: &Path) -> Option<String> {
        None
    }

    pub fn env_delete_cookies(&mut self, store: Store, keys: Vec<CookieKey>, reply: Reply<usize>) {
        let pending = Pending::new(reply, COOKIE_TIMEOUT);
        self.with_store(
            store,
            Box::new(move |_, webview| match webview {
                Ok(webview) => cookies::remove(
                    &webview,
                    move |key| keys.contains(key),
                    move |removed| pending.settle(removed.map(|removed| removed.len())),
                ),
                Err(error) => pending.settle(Err(error)),
            }),
        );
    }
}
