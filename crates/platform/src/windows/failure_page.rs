use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use super::cdp;
use crate::devtools::{evaluate_params, evaluate_result};
use crate::failure::{ENGINE_PAGE_NAME, asked_to_try_again, engine_page_html, engine_page_name, replace_engine_page};
use crate::types::WebViewId;

fn ask(webview: &ICoreWebView2, script: &str, done: impl FnOnce(Result<String, String>) + 'static) {
    cdp::call(webview, "Runtime.evaluate", &evaluate_params(script, None), move |response| {
        done(response.and_then(|response| evaluate_result(&response)));
    });
}

impl super::App {
    pub(crate) fn show_failure(&mut self, id: WebViewId, url: String, status: i32, error: String) {
        let Some(live) = self.webviews.get(&id).filter(|entry| !entry.chrome).and_then(|entry| entry.live.clone()) else {
            return;
        };
        let webview = live.webview.clone();
        ask(&live.webview, ENGINE_PAGE_NAME, move |answer| {
            let Some(name) = engine_page_name(answer) else {
                return;
            };
            let script = replace_engine_page(&engine_page_html(&url, status, &error, &name));
            let page = webview.clone();
            ask(&webview, &script, move |answer| {
                if asked_to_try_again(&answer) {
                    let _ = unsafe { page.Reload() };
                }
            });
        });
    }
}
