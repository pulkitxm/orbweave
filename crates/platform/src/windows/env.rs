use std::path::{Path, PathBuf};

use super::UNSUPPORTED;
use crate::slices::env::{CookieKey, NativeEmulation};
use crate::types::{Reply, Store, WebViewId};

impl super::App {
    pub fn env_emulate(&mut self, _webview: WebViewId, emulation: &NativeEmulation) -> Vec<&'static str> {
        let mut unsupported = Vec::new();
        if emulation.dark.is_some() {
            unsupported.push("colorScheme");
        }
        if emulation.user_agent.is_some() {
            unsupported.push("userAgent");
        }
        if emulation.print.is_some() {
            unsupported.push("media");
        }
        if emulation.device_scale.is_some() {
            unsupported.push("dpr");
        }
        if emulation.javascript.is_some() {
            unsupported.push("javascript");
        }
        unsupported
    }

    pub fn env_set_download_directory(&mut self, _webview: WebViewId, dir: Option<PathBuf>) {
        drop(dir);
    }

    pub fn env_cancel_download(&mut self, _id: u32) -> bool {
        false
    }

    pub fn env_quarantine(&mut self, _path: &Path) -> bool {
        false
    }

    pub fn env_notify(&mut self, _title: &str, _body: &str) -> bool {
        false
    }

    pub fn env_pdf_text(&mut self, _path: &Path) -> Option<String> {
        None
    }

    pub fn env_delete_cookies(&mut self, _store: Store, keys: Vec<CookieKey>, reply: Reply<usize>) {
        drop(keys);
        reply(self, Err(UNSUPPORTED.to_string()));
    }
}
