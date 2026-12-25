use serde_json::json;
use webview2_com::ExecuteScriptCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use super::cdp;
use super::dispatch::Pending;
use super::strings::hstring;
use crate::devtools::{evaluate_params, evaluate_result, execution_context_id, isolated_world_params, main_frame_id};
use crate::types::World;

fn run(webview: &ICoreWebView2, js: &str, context: Option<i64>, pending: Pending<String>) {
    cdp::call(webview, "Runtime.evaluate", &evaluate_params(js, context), move |response| {
        pending.settle(response.and_then(|json| evaluate_result(&json)));
    });
}

pub(crate) fn evaluate(webview: &ICoreWebView2, world: World, world_name: &str, js: &str, pending: Pending<String>) {
    if world == World::Page {
        run(webview, js, None, pending);
        return;
    }
    let target = webview.clone();
    let world_name = world_name.to_string();
    let js = js.to_string();
    cdp::call(webview, "Page.getFrameTree", &json!({}), move |response| {
        let frame = match response.map(|json| main_frame_id(&json)) {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                pending.settle(Err("page has no main frame".to_string()));
                return;
            }
            Err(error) => {
                pending.settle(Err(error));
                return;
            }
        };
        let evaluator = target.clone();
        cdp::call(&target, "Page.createIsolatedWorld", &isolated_world_params(&frame, &world_name), move |response| {
            match response.map(|json| execution_context_id(&json)) {
                Ok(Some(context)) => run(&evaluator, &js, Some(context), pending),
                Ok(None) => pending.settle(Err("agent world is unavailable".to_string())),
                Err(error) => pending.settle(Err(error)),
            }
        });
    });
}

pub(crate) fn execute(webview: &ICoreWebView2, script: &str) {
    let handler = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe { webview.ExecuteScript(&hstring(script), &handler) };
}
