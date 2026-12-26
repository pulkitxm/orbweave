mod common;

use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use common::{modern, server, wait_for};
use orbweave_net::mcp::{Caller, Server};
use serde_json::{Value, json};

struct Session {
    input: Option<PipeWriter>,
    lines: Receiver<Value>,
    serving: Option<JoinHandle<std::io::Result<()>>>,
}

impl Session {
    fn open(server: &Arc<Server>) -> Session {
        let (server_in, input) = std::io::pipe().unwrap();
        let (output, server_out) = std::io::pipe().unwrap();
        let s = Arc::clone(server);
        let serving = thread::spawn(move || s.serve_stream(server_in, server_out, Caller::stream(Some("cli"))));
        let (tx, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { return };
                let value: Value = serde_json::from_str(&line).expect("server wrote invalid JSON");
                if tx.send(value).is_err() {
                    return;
                }
            }
        });
        Session { input: Some(input), lines, serving: Some(serving) }
    }

    fn send_raw(&mut self, raw: &str) {
        let input = self.input.as_mut().unwrap();
        input.write_all(raw.as_bytes()).unwrap();
        input.write_all(b"\n").unwrap();
        input.flush().unwrap();
    }

    fn send(&mut self, value: Value) {
        self.send_raw(&value.to_string());
    }

    fn request(&mut self, id: i64, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn recv(&self) -> Value {
        self.lines.recv_timeout(Duration::from_secs(30)).expect("no message from server")
    }

    fn call(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.request(id, method, params);
        let reply = self.recv();
        assert_eq!(reply["id"], json!(id), "unexpected message {reply}");
        reply
    }

    fn assert_silent(&self, wait: Duration) {
        match self.lines.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            other => panic!("expected silence, got {other:?}"),
        }
    }

    fn close(&mut self) {
        self.input.take();
        if let Some(serving) = self.serving.take() {
            serving.join().unwrap().unwrap();
        }
    }
}

fn initialize(session: &mut Session, version: &str) -> Value {
    let reply = session.call(
        0,
        "initialize",
        json!({ "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "legacy", "version": "1" } }),
    );
    session.notify("notifications/initialized", json!({}));
    reply
}

#[test]
fn legacy_initialize_handshake_and_tools() {
    let (server, observed) = server(false);
    let mut s = Session::open(&server);
    let init = initialize(&mut s, "2025-06-18");
    let result = &init["result"];
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert_eq!(result["capabilities"]["tools"]["listChanged"], true);
    assert_eq!(result["capabilities"]["resources"]["subscribe"], false);
    assert!(result["capabilities"].get("prompts").is_none());
    assert_eq!(result["serverInfo"]["name"], "orbweave");
    assert_eq!(result["instructions"], "Use tab handles.");
    assert!(result.get("resultType").is_none());

    assert_eq!(s.call(1, "ping", json!({}))["result"], json!({}));

    let list = s.call(2, "tools/list", json!({}));
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["echo", "fail", "progress", "screenshot", "slow", "名前"]);
    assert!(list["result"].get("ttlMs").is_none());
    assert!(list["result"].get("resultType").is_none());

    let echo = s.call(3, "tools/call", json!({ "name": "echo", "arguments": { "x": 1 } }));
    assert_eq!(echo["result"]["structuredContent"], json!({ "x": 1 }));
    assert_eq!(echo["result"]["content"][0], json!({ "type": "text", "text": "{\"x\":1}" }));
    assert_eq!(echo["result"]["isError"], false);
    assert_eq!(observed.last_principal.lock().unwrap().as_deref(), Some("cli"));

    let fail = s.call(4, "tools/call", json!({ "name": "fail" }));
    assert_eq!(fail["result"]["isError"], true);
    assert_eq!(fail["result"]["content"][0]["text"], "/quality must be <= 100");

    let unknown = s.call(5, "tools/call", json!({ "name": "nope" }));
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(unknown["error"]["message"], "Unknown tool: nope");

    let bad_args = s.call(6, "tools/call", json!({ "name": "echo", "arguments": [1] }));
    assert_eq!(bad_args["error"]["code"], -32602);

    assert_eq!(s.call(7, "logging/setLevel", json!({ "level": "info" }))["error"]["code"], -32601);
    assert_eq!(s.call(8, "subscriptions/listen", json!({}))["error"]["code"], -32601);

    server.notify_tools_changed();
    assert_eq!(s.recv(), json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
    server.notify_resources_changed();
    assert_eq!(s.recv()["method"], "notifications/resources/list_changed");
    s.close();
}

#[test]
fn legacy_negotiation_and_structured_content_by_version() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    assert_eq!(initialize(&mut s, "2099-01-01")["result"]["protocolVersion"], "2025-11-25");
    s.close();

    let mut old = Session::open(&server);
    assert_eq!(initialize(&mut old, "2025-03-26")["result"]["protocolVersion"], "2025-03-26");
    let echo = old.call(1, "tools/call", json!({ "name": "echo", "arguments": { "a": true } }));
    assert!(echo["result"].get("structuredContent").is_none());
    assert_eq!(echo["result"]["content"][0]["text"], "{\"a\":true}");
    old.close();
}

#[test]
fn requests_without_era_are_rejected() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    let reply = s.call(1, "tools/list", json!({}));
    assert_eq!(reply["error"]["code"], -32602);
    assert_eq!(s.call(2, "ping", json!({}))["result"], json!({}));
    s.close();
}

#[test]
fn modern_discover_and_cacheable_results() {
    let (server, _) = server(true);
    let mut s = Session::open(&server);
    let discover = s.call(1, "server/discover", modern(json!({})));
    let r = &discover["result"];
    assert_eq!(r["resultType"], "complete");
    assert_eq!(r["supportedVersions"], json!(["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26"]));
    assert_eq!(r["ttlMs"], 3_600_000);
    assert_eq!(r["cacheScope"], "public");
    assert_eq!(r["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "orbweave");
    assert_eq!(r["capabilities"]["tools"]["listChanged"], true);
    assert_eq!(r["capabilities"]["resources"]["subscribe"], true);
    assert_eq!(r["capabilities"]["prompts"]["listChanged"], true);
    assert_eq!(r["instructions"], "Use tab handles.");

    let tools = s.call(2, "tools/list", modern(json!({})));
    assert_eq!(tools["result"]["ttlMs"], 300_000);
    assert_eq!(tools["result"]["cacheScope"], "private");
    assert_eq!(tools["result"]["resultType"], "complete");

    let shot = s.call(3, "tools/call", modern(json!({ "name": "screenshot" })));
    let content = &shot["result"]["content"];
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");
    assert_eq!(orbweave_sys::base64::decode(content[1]["data"].as_str().unwrap()).unwrap(), common::PNG);
    assert_eq!(shot["result"]["structuredContent"], json!({ "width": 1, "height": 1 }));
    assert_eq!(shot["result"]["resultType"], "complete");

    assert_eq!(s.call(4, "ping", modern(json!({})))["error"]["code"], -32601);
    s.close();
}

#[test]
fn modern_meta_validation_errors() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    let missing_caps = s.call(1, "tools/list", json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }));
    assert_eq!(missing_caps["error"]["code"], -32602);
    let unknown = s.call(
        2,
        "tools/list",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2030-01-01", "io.modelcontextprotocol/clientCapabilities": {} } }),
    );
    assert_eq!(unknown["error"]["code"], -32022);
    assert_eq!(unknown["error"]["data"]["requested"], "2030-01-01");
    assert_eq!(unknown["error"]["data"]["supported"][0], "2026-07-28");
    s.close();
}

#[test]
fn resources_and_prompts_in_both_eras() {
    let (server, _) = server(true);
    let mut s = Session::open(&server);
    let list = s.call(1, "resources/list", modern(json!({})));
    assert_eq!(list["result"]["resources"][0]["uri"], "orbweave://tabs");
    assert_eq!(list["result"]["cacheScope"], "private");
    assert_eq!(s.call(2, "resources/templates/list", modern(json!({})))["result"]["resourceTemplates"][0]["name"], "tab text");
    let read = s.call(3, "resources/read", modern(json!({ "uri": "orbweave://tabs" })));
    assert_eq!(read["result"]["contents"][0]["text"], "[]");
    assert_eq!(read["result"]["ttlMs"], 0);
    let missing = s.call(4, "resources/read", modern(json!({ "uri": "orbweave://nope" })));
    assert_eq!(missing["error"]["code"], -32602);
    assert_eq!(missing["error"]["data"]["uri"], "orbweave://nope");
    let prompt = s.call(5, "prompts/get", modern(json!({ "name": "browse_task", "arguments": { "goal": "book" } })));
    assert_eq!(prompt["result"]["messages"][0]["content"]["text"], "Goal: book");
    assert_eq!(s.call(6, "prompts/get", modern(json!({ "name": "x" })))["error"]["code"], -32602);
    initialize(&mut s, "2025-11-25");
    let legacy_missing = s.call(7, "resources/read", json!({ "uri": "orbweave://nope" }));
    assert_eq!(legacy_missing["error"]["code"], -32002);
    assert_eq!(s.call(8, "prompts/list", json!({}))["result"]["prompts"][0]["name"], "browse_task");
    s.close();
}

#[test]
fn listen_subscription_acknowledges_and_tags_notifications() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    s.request(
        10,
        "subscriptions/listen",
        modern(json!({ "notifications": {
            "toolsListChanged": true,
            "promptsListChanged": true,
            "resourceSubscriptions": ["orbweave://tabs"]
        } })),
    );
    let ack = s.recv();
    assert_eq!(ack["method"], "notifications/subscriptions/acknowledged");
    assert_eq!(ack["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], 10);
    assert_eq!(ack["params"]["notifications"], json!({ "toolsListChanged": true, "resourceSubscriptions": ["orbweave://tabs"] }));

    server.notify_tools_changed();
    let changed = s.recv();
    assert_eq!(changed["method"], "notifications/tools/list_changed");
    assert_eq!(changed["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], 10);

    server.notify_resource_updated("orbweave://other");
    server.notify_prompts_changed();
    server.notify_resource_updated("orbweave://tabs");
    let updated = s.recv();
    assert_eq!(updated["method"], "notifications/resources/updated");
    assert_eq!(updated["params"]["uri"], "orbweave://tabs");

    assert_eq!(s.call(11, "tools/list", modern(json!({})))["result"]["resultType"], "complete");

    server.close_subscriptions();
    let closed = s.recv();
    assert_eq!(closed["id"], 10);
    assert_eq!(closed["result"]["resultType"], "complete");
    assert_eq!(closed["result"]["_meta"]["io.modelcontextprotocol/subscriptionId"], 10);
    s.close();
}

#[test]
fn listen_is_cancelled_by_notification() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    s.request(1, "subscriptions/listen", modern(json!({ "notifications": { "toolsListChanged": true } })));
    assert_eq!(s.recv()["method"], "notifications/subscriptions/acknowledged");
    s.notify("notifications/cancelled", json!({ "requestId": 1 }));
    common::wait_until(|| server.subscriber_count() == 0);
    server.notify_tools_changed();
    s.assert_silent(Duration::from_millis(200));
    s.close();
}

#[test]
fn cancelled_calls_get_no_response() {
    let (server, observed) = server(false);
    let mut s = Session::open(&server);
    s.request(1, "tools/call", modern(json!({ "name": "slow" })));
    wait_for(&observed.slow_started);
    s.notify("notifications/cancelled", json!({ "requestId": 1, "reason": "user" }));
    wait_for(&observed.cancelled);
    assert_eq!(s.call(2, "tools/list", modern(json!({})))["id"], 2);
    s.assert_silent(Duration::from_millis(200));
    s.close();
}

#[test]
fn end_of_input_cancels_in_flight_work() {
    let (server, observed) = server(false);
    let mut s = Session::open(&server);
    s.request(1, "tools/call", modern(json!({ "name": "slow" })));
    wait_for(&observed.slow_started);
    s.close();
    assert!(observed.cancelled.load(Ordering::SeqCst));
}

#[test]
fn progress_notifications_precede_the_result() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    let mut params = modern(json!({ "name": "progress" }));
    params["_meta"]["progressToken"] = json!("p-1");
    s.request(1, "tools/call", params);
    for i in 1..=3 {
        let note = s.recv();
        assert_eq!(note["method"], "notifications/progress");
        assert_eq!(note["params"]["progressToken"], "p-1");
        assert_eq!(note["params"]["progress"], f64::from(i));
        assert_eq!(note["params"]["total"], 3.0);
    }
    let done = s.recv();
    assert_eq!(done["id"], 1);
    assert_eq!(done["result"]["structuredContent"], json!({ "done": true }));
    s.close();
}

#[test]
fn parallel_calls_complete_independently() {
    let (server, observed) = server(false);
    let mut s = Session::open(&server);
    s.request(1, "tools/call", modern(json!({ "name": "slow" })));
    wait_for(&observed.slow_started);
    s.request(2, "tools/call", modern(json!({ "name": "echo", "arguments": { "n": 2 } })));
    assert_eq!(s.recv()["id"], 2);
    s.request(1, "tools/call", modern(json!({ "name": "echo" })));
    assert_eq!(s.recv()["error"]["code"], -32600);
    s.notify("notifications/cancelled", json!({ "requestId": 1 }));
    wait_for(&observed.cancelled);
    s.close();
}

#[test]
fn a_panicking_tool_answers_with_an_internal_error_and_frees_its_id() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    for _ in 0..2 {
        let failed = s.call(1, "tools/call", modern(json!({ "name": "explode" })));
        assert_eq!(failed["error"]["code"], -32603);
    }
    assert_eq!(s.call(2, "tools/call", modern(json!({ "name": "echo" })))["result"]["isError"], false);
    s.close();
}

#[test]
fn malformed_lines_get_json_rpc_errors() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    s.send_raw("this is not json");
    let parse = s.recv();
    assert_eq!(parse["error"]["code"], -32700);
    assert!(parse.get("id").is_none());
    s.send_raw("");
    s.send_raw("   ");
    s.send_raw(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#);
    assert_eq!(s.recv()["error"]["code"], -32600);
    s.send_raw(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#);
    assert_eq!(s.recv()["error"]["code"], -32600);
    s.send_raw(r#"{"jsonrpc":"2.0","id":5,"result":{}}"#);
    s.send_raw(r#"{"jsonrpc":"2.0","method":"notifications/unknown"}"#);
    s.send_raw(r#"{"jsonrpc":"2.0","id":3,"method":"ping","params":"x"}"#);
    let bad_params = s.recv();
    assert_eq!(bad_params["error"]["code"], -32600);
    assert_eq!(bad_params["id"], 3);
    let mut seed = 0x0bad_5eed_u64;
    for _ in 0..200 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let noise: String = (0..(seed % 40)).map(|i| (b'!' + ((seed >> (i % 60)) as u8 % 90)) as char).collect();
        s.send_raw(&noise);
    }
    s.request(99, "ping", json!({}));
    let answer = std::iter::repeat_with(|| s.recv()).find(|reply| reply["id"] == json!(99)).expect("an answer");
    assert_eq!(answer["result"], json!({}));
    s.close();
}

#[test]
fn vendor_methods_share_the_connection() {
    let (server, _) = server(false);
    let mut s = Session::open(&server);
    let hello = s.call(1, "orbweave/hello", json!({ "client": "cli" }));
    assert_eq!(hello["result"]["ipc_protocol"], 1);
    assert_eq!(hello["result"]["client"], "cli");
    assert_eq!(s.call(2, "orbweave/missing", json!({}))["error"]["code"], -32601);
    s.close();
}
