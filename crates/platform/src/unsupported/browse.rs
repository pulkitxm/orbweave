use std::path::{Path, PathBuf};

use crate::types::{Reply, WebViewId, WindowId};

impl super::App {
    pub fn open_path(&mut self, _path: &Path) -> bool {
        false
    }

    pub fn hard_reload(&mut self, _id: WebViewId) {}

    pub fn print(&mut self, _id: WebViewId, _window: Option<WindowId>, reply: Reply<()>) {
        reply(self, Err(super::UNSUPPORTED.to_string()));
    }

    pub fn start_download(&mut self, _id: WebViewId, _url: &str) -> bool {
        false
    }

    pub fn choose_files(&mut self, _window: Option<WindowId>, _multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
        reply(Vec::new());
    }
}
