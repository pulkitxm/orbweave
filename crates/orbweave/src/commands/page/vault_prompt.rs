use orbweave_platform::{App, UserScript, WebViewId};
use serde_json::Value;

use crate::browser::Browser;

pub fn scripts(_browser: &Browser, _tab: &str) -> Vec<UserScript> {
    Vec::new()
}

pub fn on_record(_browser: &mut Browser, _app: &mut App, _tab: &str, _webview: WebViewId, _record: &Value) {}
