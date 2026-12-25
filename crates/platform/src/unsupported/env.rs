use std::path::{Path, PathBuf};

use super::UNSUPPORTED;
use crate::slices::env::{CookieKey, NativeEmulation, Overlay, RecorderOptions, RecordingSummary, VideoFormat};
use crate::types::{Reply, Store, UserScript, WebViewId};

impl super::App {
    pub fn env_replace_scripts(&mut self, _webview: WebViewId, scripts: Vec<UserScript>) {
        drop(scripts);
    }

    pub fn env_prepare_rules(&mut self, lists: Vec<(String, String)>, reply: Reply<()>) {
        drop(lists);
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_apply_rules(&mut self, _webview: WebViewId, lists: Vec<(String, String)>, reply: Reply<()>) {
        drop(lists);
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_protect(&mut self, _webview: WebViewId) {}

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

    pub fn env_jpeg(&mut self, _webview: WebViewId, _max_width: u32, _quality: f64, reply: Reply<Vec<u8>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_video_format(&mut self, _wanted: VideoFormat, reply: Reply<VideoFormat>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_record_start(&mut self, options: RecorderOptions) -> Result<u32, String> {
        drop(options);
        Err(UNSUPPORTED.to_string())
    }

    pub fn env_record_frame(
        &mut self,
        _id: u32,
        _webview: WebViewId,
        overlay: Overlay,
        _pts_ms: u64,
        _skip_unchanged: bool,
        reply: Reply<bool>,
    ) {
        drop(overlay);
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_record_finish(&mut self, _id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
        drop(poster);
        reply(self, Err(UNSUPPORTED.to_string()));
    }
}
