use std::path::{Path, PathBuf};

use crate::slices::browse::Destination;
use crate::types::{Reply, WebViewId, WindowId};

impl super::App {
    pub fn watch_memory_pressure(&mut self) {}

    pub fn end_page_process(&mut self, _id: WebViewId) {}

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

    pub fn start_download_to(&mut self, _id: WebViewId, _url: &str, _decided: Option<Destination>) -> bool {
        false
    }

    pub fn choose_save_path(&mut self, _window: Option<WindowId>, _suggested: &Path, reply: Reply<Option<PathBuf>>) {
        reply(self, Err(super::UNSUPPORTED.to_string()));
    }

    pub fn choose_files(&mut self, _window: Option<WindowId>, _multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
        reply(Vec::new());
    }
}
