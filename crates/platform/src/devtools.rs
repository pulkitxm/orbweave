use serde_json::{Value, json};

use crate::script::eval_body;
use crate::vkeys::KeyPress;

pub const AGENT_BINDING: &str = "__orbweaveAgentPost";
pub const SPARE_ESCAPE: &str = "spare escape";

pub fn evaluate_params(js: &str, context: Option<i64>) -> Value {
    let expression = format!("(async () => {{\n{}\n}})()", eval_body(js));
    let mut params = json!({
        "expression": expression,
        "awaitPromise": true,
        "returnByValue": true,
    });
    if let Some(context) = context {
        params["contextId"] = json!(context);
    }
    params
}

fn exception_text(details: &Value) -> String {
    let exception = &details["exception"];
    if let Some(description) = exception["description"].as_str() {
        return description.lines().next().unwrap_or_default().to_string();
    }
    if let Some(value) = exception.get("value").filter(|value| !value.is_null()) {
        return match value.as_str() {
            Some(text) => text.to_string(),
            None => value.to_string(),
        };
    }
    details["text"].as_str().unwrap_or("script error").to_string()
}

pub fn evaluate_result(response: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(response).map_err(|error| format!("bad devtools response: {error}"))?;
    if let Some(details) = value.get("exceptionDetails") {
        return Err(exception_text(details));
    }
    let result = &value["result"];
    match result.get("value") {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Ok(other.to_string()),
        None => Ok("null".to_string()),
    }
}

pub fn error_message(response: &str) -> String {
    serde_json::from_str::<Value>(response)
        .ok()
        .and_then(|value| value["message"].as_str().map(str::to_string))
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| if response.is_empty() { "devtools call failed".to_string() } else { response.to_string() })
}

pub fn main_frame_id(response: &str) -> Option<String> {
    let value: Value = serde_json::from_str(response).ok()?;
    value["frameTree"]["frame"]["id"].as_str().map(str::to_string)
}

pub fn isolated_world_params(frame: &str, world: &str) -> Value {
    json!({ "frameId": frame, "worldName": world, "grantUniversalAccess": false })
}

pub fn execution_context_id(response: &str) -> Option<i64> {
    let value: Value = serde_json::from_str(response).ok()?;
    value["executionContextId"].as_i64()
}

pub fn new_document_script(source: &str, world: Option<&str>) -> Value {
    match world {
        Some(world) => json!({ "source": source, "worldName": world }),
        None => json!({ "source": source }),
    }
}

pub fn binding_params(world: &str) -> Value {
    json!({ "name": AGENT_BINDING, "executionContextName": world })
}

pub fn binding_payload(event: &str) -> Option<String> {
    let value: Value = serde_json::from_str(event).ok()?;
    if value["name"].as_str() != Some(AGENT_BINDING) {
        return None;
    }
    value["payload"].as_str().map(str::to_string)
}

pub fn spare_escape_script() -> String {
    include_str!("spare_escape.js")
        .replace("BINDING", &json!(AGENT_BINDING).to_string())
        .replace("MESSAGE", &json!(SPARE_ESCAPE).to_string())
}

pub fn frame_guard(source: &str, all_frames: bool) -> String {
    if all_frames { source.to_string() } else { format!("if (globalThis.top === globalThis) {{\n{source}\n}}") }
}

pub fn agent_shim() -> String {
    format!(
        r#"(() => {{
const binding = {binding};
const post = (text) => {{ const send = globalThis[binding]; if (typeof send === "function") send(text); }};
const valid = (value, depth) => {{
  if (depth > 64) return false;
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (Array.isArray(value)) return value.every((item) => valid(item, depth + 1));
  if (typeof value !== "object") return false;
  const proto = Object.getPrototypeOf(value);
  if (proto !== Object.prototype && proto !== null) return false;
  return Object.values(value).every((item) => valid(item, depth + 1));
}};
const encode = (value) => {{
  if (typeof value === "string") return value;
  try {{ return valid(value, 0) ? JSON.stringify(value) : "null"; }} catch (error) {{ return "null"; }}
}};
const agent = Object.freeze({{ postMessage(value) {{ post(encode(value)); return Promise.resolve(null); }} }});
Object.defineProperty(globalThis, "webkit", {{ value: Object.freeze({{ messageHandlers: Object.freeze({{ agent }}) }}), configurable: false, enumerable: false, writable: false }});
}})();"#,
        binding = serde_json::to_string(AGENT_BINDING).unwrap_or_default()
    )
}

pub fn mouse_params(kind: &str, x: f64, y: f64, button: &str, buttons: u8, clicks: u8) -> Value {
    json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks })
}

pub fn wheel_params(x: f64, y: f64, dx: f64, dy: f64) -> Value {
    json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy, "button": "none" })
}

pub fn mouse_button(button: u8) -> (&'static str, u8) {
    match button {
        0 => ("left", 1),
        2 => ("right", 2),
        _ => ("middle", 4),
    }
}

pub fn key_params(kind: &str, press: &KeyPress, modifiers: u8) -> Value {
    let mut params = json!({
        "type": kind,
        "key": press.key,
        "code": press.code,
        "windowsVirtualKeyCode": press.virtual_key,
        "nativeVirtualKeyCode": press.virtual_key,
        "modifiers": modifiers,
    });
    if kind == "keyDown"
        && let Some(text) = &press.text
    {
        params["text"] = json!(text);
        params["unmodifiedText"] = json!(text);
    }
    params
}

pub fn insert_text_params(text: &str) -> Value {
    json!({ "text": text })
}

pub fn screenshot_params(x: f64, y: f64, width: f64, height: f64) -> Value {
    json!({ "format": "png", "clip": { "x": x, "y": y, "width": width, "height": height, "scale": 1 }, "fromSurface": true })
}

pub fn screenshot_data(response: &str) -> Option<String> {
    let value: Value = serde_json::from_str(response).ok()?;
    value["data"].as_str().map(str::to_string)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileChooserRequest {
    pub backend_node: i64,
    pub multiple: bool,
}

pub fn file_chooser_request(event: &str) -> Option<FileChooserRequest> {
    let value: Value = serde_json::from_str(event).ok()?;
    Some(FileChooserRequest { backend_node: value["backendNodeId"].as_i64()?, multiple: value["mode"].as_str() == Some("selectMultiple") })
}

pub fn file_input_params(backend_node: i64, paths: &[String]) -> Value {
    json!({ "files": paths, "backendNodeId": backend_node })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub page_x: f64,
    pub page_y: f64,
    pub client_width: f64,
}

pub fn viewport(response: &str) -> Option<Viewport> {
    let value: Value = serde_json::from_str(response).ok()?;
    let css = &value["cssVisualViewport"];
    Some(Viewport { page_x: css["pageX"].as_f64()?, page_y: css["pageY"].as_f64()?, client_width: css["clientWidth"].as_f64()? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vkeys::char_press;

    #[test]
    fn evaluate_params_wrap_the_body_and_target_a_context() {
        let params = evaluate_params("return 1;", Some(7));
        assert_eq!(params["contextId"], 7);
        assert_eq!(params["awaitPromise"], true);
        let expression = params["expression"].as_str().unwrap_or_default();
        assert!(expression.starts_with("(async () => {"));
        assert!(expression.contains("return 1;"));
        assert!(evaluate_params("return 1;", None).get("contextId").is_none());
        assert!(params.get("userGesture").is_none(), "a script orbweave runs never counts as a click");
    }

    #[test]
    fn evaluate_results_return_strings_or_errors() {
        assert_eq!(evaluate_result(r#"{"result":{"type":"string","value":"42"}}"#), Ok("42".to_string()));
        assert_eq!(evaluate_result(r#"{"result":{"type":"undefined"}}"#), Ok("null".to_string()));
        let thrown =
            r#"{"result":{"type":"object"},"exceptionDetails":{"text":"Uncaught","exception":{"description":"Error: boom\n    at x"}}}"#;
        assert_eq!(evaluate_result(thrown), Err("Error: boom".to_string()));
        let value = r#"{"result":{},"exceptionDetails":{"text":"Uncaught","exception":{"type":"object","value":{"code":"x"}}}}"#;
        assert_eq!(evaluate_result(value), Err("{\"code\":\"x\"}".to_string()));
        assert!(evaluate_result("nope").is_err());
    }

    #[test]
    fn devtools_errors_use_the_message() {
        assert_eq!(error_message(r#"{"code":-32000,"message":"No frame"}"#), "No frame");
        assert_eq!(error_message(""), "devtools call failed");
        assert_eq!(error_message("raw"), "raw");
    }

    #[test]
    fn frames_contexts_and_bindings_are_read() {
        assert_eq!(main_frame_id(r#"{"frameTree":{"frame":{"id":"F1","url":"x"}}}"#).as_deref(), Some("F1"));
        assert_eq!(execution_context_id(r#"{"executionContextId":12}"#), Some(12));
        let event = format!(r#"{{"name":"{AGENT_BINDING}","payload":"{{\"a\":1}}","executionContextId":3}}"#);
        assert_eq!(binding_payload(&event).as_deref(), Some("{\"a\":1}"));
        assert_eq!(binding_payload(r#"{"name":"other","payload":"x"}"#), None);
    }

    #[test]
    fn an_escape_the_page_left_over_is_reported_through_the_binding() {
        let script = spare_escape_script();
        assert!(script.contains(r#"globalThis["__orbweaveAgentPost"]("spare escape")"#), "{script}");
        assert!(serde_json::from_str::<Value>(SPARE_ESCAPE).is_err(), "no record of a page reads as the key");
    }

    #[test]
    fn frame_guard_limits_scripts_to_the_top_frame() {
        assert_eq!(frame_guard("a();", true), "a();");
        assert!(frame_guard("a();", false).starts_with("if (globalThis.top === globalThis)"));
    }

    #[test]
    fn agent_shim_defines_the_message_handler() {
        let shim = agent_shim();
        assert!(shim.contains(&format!("const binding = \"{AGENT_BINDING}\";")));
        assert!(shim.contains("messageHandlers"));
    }

    #[test]
    fn key_params_carry_text_only_on_key_down() {
        let press = char_press('x').unwrap_or_else(|| panic!("x"));
        let down = key_params("keyDown", &press, 0);
        assert_eq!(down["text"], "x");
        assert_eq!(down["windowsVirtualKeyCode"], 0x58);
        assert!(key_params("keyUp", &press, 0).get("text").is_none());
    }

    #[test]
    fn mouse_buttons_and_viewports() {
        assert_eq!(mouse_button(0), ("left", 1));
        assert_eq!(mouse_button(2), ("right", 2));
        assert_eq!(mouse_button(1), ("middle", 4));
        let metrics = r#"{"cssVisualViewport":{"pageX":10,"pageY":20.5,"clientWidth":800,"clientHeight":600}}"#;
        assert_eq!(viewport(metrics), Some(Viewport { page_x: 10.0, page_y: 20.5, client_width: 800.0 }));
        assert_eq!(screenshot_data(r#"{"data":"iVBO"}"#).as_deref(), Some("iVBO"));
    }

    #[test]
    fn file_chooser_events_name_the_input_and_mode() {
        let single = r#"{"frameId":"F","mode":"selectSingle","backendNodeId":17}"#;
        assert_eq!(file_chooser_request(single), Some(FileChooserRequest { backend_node: 17, multiple: false }));
        let multiple = r#"{"frameId":"F","mode":"selectMultiple","backendNodeId":4}"#;
        assert_eq!(file_chooser_request(multiple), Some(FileChooserRequest { backend_node: 4, multiple: true }));
        assert_eq!(file_chooser_request(r#"{"mode":"selectSingle"}"#), None);
        let params = file_input_params(17, &["C:\\a.txt".to_string()]);
        assert_eq!(params["backendNodeId"], 17);
        assert_eq!(params["files"][0], "C:\\a.txt");
    }
}
