use std::path::Path;

use crate::slices::page::{AuthAnswer, ImageFormat, PageUsage, PrintOptions, Rgba};
use crate::types::{Reply, UserScript, WebViewId};

const UNSUPPORTED: &str = "unsupported_on_platform";

impl super::App {
    pub fn decode_image(&self, _bytes: &[u8], _width: Option<u32>) -> Result<Rgba, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn encode_image(&self, _image: &Rgba, _format: ImageFormat, _quality: f64) -> Result<Vec<u8>, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn web_archive(&mut self, _id: WebViewId, reply: Reply<Vec<u8>>) {
        reply(self, Err(UNSUPPORTED.into()));
    }

    pub fn print_to_pdf(&mut self, _id: WebViewId, _options: PrintOptions, _path: &Path, reply: Reply<()>) {
        reply(self, Err(UNSUPPORTED.into()));
    }

    pub fn show_inspector(&mut self, _id: WebViewId, _console: bool) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn load_with_headers(&mut self, _id: WebViewId, _url: &str, _headers: &[(String, String)]) -> bool {
        false
    }

    pub fn answer_http_auth(&mut self, _id: u64, _answer: AuthAnswer) {}

    pub fn page_usage(&self, _id: WebViewId) -> Option<PageUsage> {
        None
    }

    pub fn add_user_script(&mut self, _id: WebViewId, _script: &UserScript) -> bool {
        false
    }
}
