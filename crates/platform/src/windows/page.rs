use std::path::Path;
use std::time::Duration;

use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_7, ICoreWebView2Environment2,
    ICoreWebView2Environment6, ICoreWebView2PrintSettings,
};
use webview2_com::PrintToPdfCompletedHandler;
use windows::Win32::System::Com::IStream;
use windows::core::{Interface, Result as WinResult};

use super::app::Access;
use super::cdp;
use super::dispatch::{self, Pending};
use super::page_auth;
use super::page_image;
use super::page_process;
use super::scripting;
use super::strings::{error_text, hstring};
use crate::https_upgrade::upgrades;
use crate::launch::has_scheme;
use crate::page_rules::{archive_bytes, header_block, page_inches};
use crate::slices::page::{AuthAnswer, ImageFormat, PageUsage, PrintOptions, Rgba};
use crate::types::{Reply, UserScript, WebViewId};

const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(60);
const PRINT_TIMEOUT: Duration = Duration::from_secs(120);

fn print_settings(webview: &ICoreWebView2, options: &PrintOptions) -> WinResult<ICoreWebView2PrintSettings> {
    let page = page_inches(options);
    let [top, right, bottom, left] = page.margins;
    unsafe {
        let environment = webview.cast::<ICoreWebView2_2>()?.Environment()?.cast::<ICoreWebView2Environment6>()?;
        let settings = environment.CreatePrintSettings()?;
        settings.SetOrientation(COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT)?;
        settings.SetPageWidth(page.width)?;
        settings.SetPageHeight(page.height)?;
        settings.SetMarginTop(top)?;
        settings.SetMarginRight(right)?;
        settings.SetMarginBottom(bottom)?;
        settings.SetMarginLeft(left)?;
        settings.SetShouldPrintBackgrounds(options.background)?;
        settings.SetShouldPrintHeaderAndFooter(false)?;
        Ok(settings)
    }
}

fn print_to_file(webview: &ICoreWebView2, options: &PrintOptions, path: &Path, pending: &Pending<()>) -> WinResult<()> {
    let settings = print_settings(webview, options)?;
    let settle = pending.clone();
    let handler = PrintToPdfCompletedHandler::create(Box::new(move |result, printed| {
        settle.settle(match result {
            Ok(()) if printed => Ok(()),
            Ok(()) => Err("printing to PDF failed".to_string()),
            Err(error) => Err(error_text(&error)),
        });
        Ok(())
    }));
    unsafe { webview.cast::<ICoreWebView2_7>()?.PrintToPdf(&hstring(&path.to_string_lossy()), &settings, &handler) }
}

fn navigate_with_headers(webview: &ICoreWebView2, url: &str, headers: &str) -> WinResult<()> {
    let webview = webview.cast::<ICoreWebView2_2>()?;
    unsafe {
        let environment = webview.Environment()?.cast::<ICoreWebView2Environment2>()?;
        let request = environment.CreateWebResourceRequest(&hstring(url), &hstring("GET"), None::<&IStream>, &hstring(headers))?;
        webview.NavigateWithWebResourceRequest(&request)
    }
}

impl super::App {
    pub fn mark_clicked(&mut self, id: WebViewId) {
        if let Access::Live(live) = self.access(id) {
            cdp::fire(&live.webview, "Runtime.evaluate", &json!({ "expression": "0", "userGesture": true }));
        }
    }

    pub fn decode_image(&self, bytes: &[u8], width: Option<u32>) -> Result<Rgba, String> {
        page_image::decode(bytes, width)
    }

    pub fn encode_image(&self, image: &Rgba, format: ImageFormat, quality: f64) -> Result<Vec<u8>, String> {
        page_image::encode(image, format, quality)
    }

    pub fn web_archive(&mut self, id: WebViewId, reply: Reply<Vec<u8>>) {
        match self.access(id) {
            Access::Live(live) => {
                let pending = Pending::new(reply, ARCHIVE_TIMEOUT);
                cdp::call(&live.webview, "Page.captureSnapshot", &json!({ "format": "mhtml" }), move |response| {
                    pending.settle(response.and_then(|json| archive_bytes(&json)));
                });
            }
            Access::Pending => self.queue(id, Box::new(move |app| app.web_archive(id, reply))),
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn print_to_pdf(&mut self, id: WebViewId, options: PrintOptions, path: &Path, reply: Reply<()>) {
        match self.access(id) {
            Access::Live(live) => {
                let pending = Pending::new(reply, PRINT_TIMEOUT);
                if let Err(error) = print_to_file(&live.webview, &options, path, &pending) {
                    pending.settle(Err(error_text(&error)));
                }
            }
            Access::Pending => {
                let path = path.to_path_buf();
                self.queue(id, Box::new(move |app| app.print_to_pdf(id, options, &path, reply)));
            }
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn show_inspector(&mut self, id: WebViewId, _console: bool) -> Result<(), String> {
        if !self.webviews.contains_key(&id) {
            return Err("unknown web view".to_string());
        }
        if crate::hidden::is_hidden() {
            return Err("the inspector needs a visible window".to_string());
        }
        match self.access(id) {
            Access::Live(live) => unsafe {
                live.webview
                    .Settings()
                    .and_then(|settings| settings.SetAreDevToolsEnabled(true))
                    .and_then(|()| live.webview.OpenDevToolsWindow())
                    .map_err(|error| error_text(&error))
            },
            Access::Pending => Err("the page has not started yet".to_string()),
            Access::Gone(error) => Err(error),
        }
    }

    pub fn load_with_headers(&mut self, id: WebViewId, url: &str, headers: &[(String, String)]) -> bool {
        let Some(block) = header_block(headers).filter(|_| has_scheme(url)) else {
            return false;
        };
        match self.access(id) {
            Access::Live(live) => {
                if let Some(entry) = self.webviews.get_mut(&id) {
                    entry.restoring.clear();
                }
                upgrades(|upgrades| upgrades.open_untouched(id));
                navigate_with_headers(&live.webview, url, &block).is_ok()
            }
            Access::Pending => {
                if let Some(entry) = self.webviews.get_mut(&id) {
                    entry.restoring.clear();
                    entry.address = None;
                }
                let (url, headers) = (url.to_string(), headers.to_vec());
                self.queue(
                    id,
                    Box::new(move |app| {
                        if !app.load_with_headers(id, &url, &headers) {
                            app.emit_load_failed(id, url, "the request could not be sent".to_string());
                        }
                    }),
                );
                true
            }
            Access::Gone(_) => false,
        }
    }

    pub fn answer_http_auth(&mut self, id: u64, answer: AuthAnswer) {
        page_auth::answer(id, answer);
    }

    pub fn page_usage(&self, id: WebViewId) -> Option<PageUsage> {
        page_process::usage(id)
    }

    pub fn add_user_script(&mut self, id: WebViewId, script: &UserScript) -> bool {
        match self.access(id) {
            Access::Live(_) => {
                scripting::add(id, script);
                true
            }
            Access::Pending => {
                let script = script.clone();
                self.queue(
                    id,
                    Box::new(move |app| {
                        app.add_user_script(id, &script);
                    }),
                );
                true
            }
            Access::Gone(_) => false,
        }
    }
}
