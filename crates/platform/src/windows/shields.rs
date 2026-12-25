use super::UNSUPPORTED;
use crate::types::{Reply, UserScript, WebViewId};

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
}
