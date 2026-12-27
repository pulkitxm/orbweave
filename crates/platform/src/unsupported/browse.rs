use std::path::{Path, PathBuf};

use crate::pick::Pick;
use crate::slices::browse::Destination;
use crate::types::{Reply, WebViewId, WindowId};

impl super::App {
    pub fn watch_memory_pressure(&mut self) {}

    pub fn end_page_process(&mut self, _id: WebViewId, _hung: bool) {}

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

    pub fn pick(&mut self, _window: Option<WindowId>, _pick: Pick, reply: Reply<Vec<PathBuf>>) {
        reply(self, Err(super::UNSUPPORTED.to_string()));
    }
}
