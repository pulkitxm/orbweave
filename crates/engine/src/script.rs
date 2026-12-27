use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::request::Request;

pub const AGENT_JS: &str = include_str!("../assets/agent.js");
pub const PAGE_SHIM_JS: &str = include_str!("../assets/page_shim.js");

const START: &str = include_str!("../assets/agent_start.js");
const NOT_READY: &str = r#"{"ok":false,"error":{"code":"not_ready","message":"the page has not started yet"}}"#;
const NOT_LOADED: &str = r#"{"ok":false,"error":{"code":"not_loaded","message":"the agent runtime is not in this page yet"}}"#;

pub fn js_literal<T: Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into()).replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

fn installer(source: &str, channel: &str) -> String {
    let config = json!({ "channel": channel });
    let mut script = String::with_capacity(source.len() + channel.len() + 32);
    script.push_str(source.trim_end());
    script.push('(');
    script.push_str(&js_literal(&config));
    script.push_str(");\n");
    script
}

pub fn start_script() -> String {
    START.to_owned()
}

pub fn load_script(channel: &str) -> String {
    format!("if (typeof __orbweave === \"undefined\" && typeof __orbweaveStart !== \"undefined\") {{\n{}}}\n", installer(AGENT_JS, channel))
}

pub fn page_shim_script(channel: &str) -> String {
    installer(PAGE_SHIM_JS, channel)
}

pub fn call_body(request: &Request) -> String {
    match request {
        Request::Eval(eval) => {
            let mut args = Map::new();
            if !eval.args.is_null() {
                args.insert("args".into(), eval.args.clone());
            }
            wrap(&format!("{{\"op\":\"eval\",\"args\":{}}}", js_literal(&args)), Some(eval.body.as_str()))
        }
        other => wrap(&js_literal(other), None),
    }
}

pub fn op_body(op: &str, args: &Value) -> String {
    let args = if args.is_object() { args.clone() } else { Value::Object(Map::new()) };
    wrap(&js_literal(&json!({ "op": op, "args": args })), None)
}

pub fn enter_script(call: u64) -> String {
    format!("(globalThis.__orbweaveCalls ??= new Set()).add({call});\n")
}

pub fn lost_script(calls: &[u64]) -> String {
    format!("return {}.filter((call) => !globalThis.__orbweaveCalls?.has(call));", js_literal(calls))
}

pub fn resume_script(mark: (u64, u64)) -> String {
    format!(
        "if (typeof __orbweave !== \"undefined\" && typeof __orbweave.resume === \"function\") __orbweave.resume({}, {});\n",
        mark.0, mark.1
    )
}

fn wrap(payload: &str, compiled: Option<&str>) -> String {
    let mut body = String::new();
    body.push_str("if (typeof __orbweave === \"undefined\") return typeof __orbweaveStart === \"undefined\" ? ");
    body.push_str(&js_literal(NOT_READY));
    body.push_str(" : ");
    body.push_str(&js_literal(NOT_LOADED));
    body.push_str(";\n");
    if let Some(source) = compiled {
        body.push_str("const __orbweaveCompiled = async function (args, resolve) {\n");
        body.push_str(source);
        body.push_str("\n};\n");
    }
    body.push_str("try {\n  return JSON.stringify({ ok: true, value: await __orbweave.run(");
    body.push_str(payload);
    if compiled.is_some() {
        body.push_str(", __orbweaveCompiled");
    }
    body.push_str("), mark: __orbweave.mark() });\n} catch (error) {\n");
    body.push_str("  const code = error && typeof error.code === \"string\" ? error.code : \"internal\";\n");
    body.push_str("  const message = error && error.message !== undefined ? String(error.message) : String(error);\n");
    body.push_str("  return JSON.stringify({ ok: false, error: { code, message }, mark: __orbweave.mark() });\n}\n");
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{EvalArgs, FillArgs, SnapshotArgs, Target};

    #[test]
    fn assets_are_wrapped_installers() {
        assert!(AGENT_JS.starts_with("(function (config) {"));
        assert!(AGENT_JS.trim_end().ends_with("})"));
        assert!(PAGE_SHIM_JS.starts_with("(function (config) {"));
        assert!(PAGE_SHIM_JS.trim_end().ends_with("})"));
        assert!(AGENT_JS.contains("__orbweave"));
    }

    #[test]
    fn installers_pass_the_channel_as_config() {
        let agent = load_script("ow-1234");
        assert!(
            agent.starts_with(
                "if (typeof __orbweave === \"undefined\" && typeof __orbweaveStart !== \"undefined\") {\n(function (config) {"
            )
        );
        assert!(agent.ends_with("})({\"channel\":\"ow-1234\"});\n}\n"), "{}", &agent[agent.len() - 60..]);
        let shim = page_shim_script("a\"b\u{2028}");
        assert!(shim.ends_with("})({\"channel\":\"a\\\"b\\u2028\"});\n"));
    }

    #[test]
    fn call_body_embeds_the_request_and_wraps_errors() {
        let request = Request::Snapshot(SnapshotArgs { interactive: Some(true), ..SnapshotArgs::default() });
        let body = call_body(&request);
        assert!(body.contains(r#"await __orbweave.run({"op":"snapshot","args":{"interactive":true}})"#), "{body}");
        assert!(body.contains("ok: false, error: { code, message }"));
        assert!(body.contains("mark: __orbweave.mark()"));
        assert!(body.starts_with("if (typeof __orbweave === \"undefined\""));
        assert!(body.contains("not_ready") && body.contains("not_loaded"));
        assert!(!body.contains("__orbweaveCompiled"));
    }

    #[test]
    fn call_body_escapes_untrusted_strings() {
        let request =
            Request::Fill(FillArgs { target: Target::selector("#q"), value: "\"); alert(1); (\"\u{2029}".into(), ..FillArgs::default() });
        let body = call_body(&request);
        assert!(body.contains(r#""value":"\"); alert(1); (\"\u2029""#), "{body}");
    }

    #[test]
    fn op_bodies_carry_raw_arguments() {
        let body = op_body("describe", &json!({ "target": "label:Email" }));
        assert!(body.contains(r#"await __orbweave.run({"args":{"target":"label:Email"},"op":"describe"})"#), "{body}");
        let empty = op_body("page_info", &Value::Null);
        assert!(empty.contains(r#"__orbweave.run({"args":{},"op":"page_info"})"#), "{empty}");
    }

    #[test]
    fn eval_inlines_the_function_body_and_passes_args() {
        let request = Request::Eval(EvalArgs { body: "return args.n * 2;".into(), args: json!({ "n": 21 }) });
        let body = call_body(&request);
        assert!(body.contains("const __orbweaveCompiled = async function (args, resolve) {\nreturn args.n * 2;\n};"), "{body}");
        assert!(body.contains(r#"__orbweave.run({"op":"eval","args":{"args":{"n":21}}}, __orbweaveCompiled)"#), "{body}");
        assert!(!body.contains("return args.n * 2;\"}"), "the body is not sent twice");
        let bare = call_body(&Request::Eval(EvalArgs { body: "return 1;".into(), args: Value::Null }));
        assert!(bare.contains(r#"__orbweave.run({"op":"eval","args":{}}, __orbweaveCompiled)"#), "{bare}");
    }
}
