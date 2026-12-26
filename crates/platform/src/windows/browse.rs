use std::path::Path;

use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::{COREWEBVIEW2_PRINT_DIALOG_KIND_SYSTEM, ICoreWebView2_16};
use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Interface, PCWSTR, w};

use super::app::Access;
use super::cdp;
use super::dispatch;
use super::page_download;
use super::strings::{error_text, hstring};
use crate::hidden::is_hidden;
use crate::launch::has_scheme;
use crate::page_rules::runs_as_program;
use crate::slices::browse::Destination;
use crate::types::{Reply, WebViewId, WindowId};

impl super::App {
    pub fn open_path(&mut self, path: &Path) -> bool {
        if is_hidden() || !path.is_absolute() || !path.is_file() || runs_as_program(path) {
            return false;
        }
        let file = hstring(&path.to_string_lossy());
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..SHELLEXECUTEINFOW::default()
        };
        match unsafe { ShellExecuteExW(&mut request) } {
            Ok(()) => true,
            Err(error) => {
                eprintln!("orbweave-platform: {} was not opened: {}", path.display(), error_text(&error));
                false
            }
        }
    }

    pub fn hard_reload(&mut self, id: WebViewId) {
        if let Access::Live(live) = self.access(id) {
            cdp::fire(&live.webview, "Page.reload", &json!({ "ignoreCache": true }));
        }
    }

    pub fn print(&mut self, id: WebViewId, _window: Option<WindowId>, reply: Reply<()>) {
        if is_hidden() {
            dispatch::fail_later(reply, "printing needs a visible window");
            return;
        }
        match self.access(id) {
            Access::Live(live) => {
                let shown = live
                    .webview
                    .cast::<ICoreWebView2_16>()
                    .and_then(|webview| unsafe { webview.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_SYSTEM) });
                match shown {
                    Ok(()) => dispatch::settle_later(reply, ()),
                    Err(error) => dispatch::fail_later(reply, error_text(&error)),
                }
            }
            Access::Pending => dispatch::fail_later(reply, "the page has not started yet"),
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn start_download(&mut self, id: WebViewId, url: &str) -> bool {
        self.start_download_to(id, url, None)
    }

    pub fn start_download_to(&mut self, id: WebViewId, url: &str, decided: Option<Destination>) -> bool {
        let Some(store) = self.webviews.get(&id).map(|entry| entry.store).filter(|_| has_scheme(url)) else {
            return false;
        };
        match self.access(id) {
            Access::Live(live) => page_download::begin(&live.webview, store, id, url, decided),
            Access::Pending => {
                let url = url.to_string();
                self.queue(
                    id,
                    Box::new(move |app| {
                        if !app.start_download_to(id, &url, decided) {
                            super::download::refuse(id, url, "the download could not start".to_string());
                        }
                    }),
                );
                true
            }
            Access::Gone(_) => false,
        }
    }
}
