mod common;

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use common::{modern, server, wait_for};
use orbweave_net::client::{ClientRequest, ClientResponse, HttpClient, fetch};
use orbweave_net::http::{Router, Server as HttpServer, ServerConfig};
use orbweave_net::mcp::{Server, encode_header_value};
use serde_json::{Value, json};

const TOKEN: &str = "mcp-token";

fn start(with_prompts: bool) -> (HttpServer, Arc<Server>, Arc<common::Observed>) {
    let (mcp, observed) = server(with_prompts);
    let router = Router::new().any("/mcp", mcp.http_handler());
    let config = ServerConfig { bearer_token: Some(TOKEN.into()), ..ServerConfig::default() };
    let http = HttpServer::bind("127.0.0.1:0", config, router).unwrap();
    (http, mcp, observed)
}

fn rpc(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn modern_request(body: &Value) -> ClientRequest {
    let method = body["method"].as_str().unwrap_or("");
    let mut request = ClientRequest::post("/mcp")
        .bearer(TOKEN)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", method)
        .json(body);
    if let Some(name) = body["params"].get("name").or_else(|| body["params"].get("uri")).and_then(Value::as_str) {
        request = request.header("Mcp-Name", &encode_header_value(name));
    }
    request
}

fn post(addr: SocketAddr, request: &ClientRequest) -> (ClientResponse, Value) {
    let response = fetch(addr, request).unwrap();
    let body = if response.body.is_empty() { Value::Null } else { response.json().unwrap() };
    (response, body)
}

#[test]
fn get_and_delete_are_not_allowed() {
    let (http, _, _) = start(false);
    for method in ["GET", "DELETE"] {
        let response = fetch(http.local_addr(), &ClientRequest::new(method, "/mcp").bearer(TOKEN)).unwrap();
        assert_eq!(response.status, 405);
        assert_eq!(response.header("allow"), Some("POST"));
    }
}

#[test]
fn auth_and_origin_are_enforced_on_the_endpoint() {
    let (http, _, _) = start(false);
    let addr = http.local_addr();
    let body = rpc(1, "server/discover", modern(json!({})));
    let unauth = fetch(addr, &ClientRequest::post("/mcp").json(&body)).unwrap();
    assert_eq!(unauth.status, 401);
    let (forbidden, error) = post(addr, &modern_request(&body).header("Origin", "https://evil.example"));
    assert_eq!(forbidden.status, 403);
    assert_eq!(error["jsonrpc"], "2.0");
    assert!(error.get("id").is_none());
}

#[test]
fn notifications_are_accepted_with_202() {
    let (http, _, _) = start(false);
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let response = fetch(http.local_addr(), &ClientRequest::post("/mcp").bearer(TOKEN).json(&note)).unwrap();
    assert_eq!(response.status, 202);
    assert!(response.body.is_empty());
}

#[test]
fn legacy_http_flow_without_sessions() {
    let (http, _, _) = start(false);
    let addr = http.local_addr();
    let init = rpc(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "x" } }));
    let (response, body) = post(addr, &ClientRequest::post("/mcp").bearer(TOKEN).json(&init));
    assert_eq!(response.status, 200);
    assert!(response.header("mcp-session-id").is_none());
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(body["result"]["capabilities"]["tools"]["listChanged"], false);

    let list = ClientRequest::post("/mcp")
        .bearer(TOKEN)
        .header("MCP-Protocol-Version", "2025-06-18")
        .header("Mcp-Session-Id", "ignored")
        .json(&rpc(2, "tools/list", json!({})));
    let (_, body) = post(addr, &list);
    let names: Vec<&str> = body["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"http_only"));
    assert!(body["result"].get("resultType").is_none());

    let call = ClientRequest::post("/mcp").bearer(TOKEN).json(&rpc(3, "tools/call", json!({ "name": "echo", "arguments": { "v": 1 } })));
    let (_, body) = post(addr, &call);
    assert!(body["result"].get("structuredContent").is_none());
    assert_eq!(body["result"]["content"][0]["text"], "{\"v\":1}");

    let (missing, body) = post(addr, &ClientRequest::post("/mcp").bearer(TOKEN).json(&rpc(4, "nope/nope", json!({}))));
    assert_eq!(missing.status, 200);
    assert_eq!(body["error"]["code"], -32601);

    let (ping, body) = post(addr, &ClientRequest::post("/mcp").bearer(TOKEN).json(&rpc(5, "ping", json!({}))));
    assert_eq!(ping.status, 200);
    assert_eq!(body["result"], json!({}));
}

#[test]
fn modern_http_requests_with_required_headers() {
    let (http, _, _) = start(true);
    let addr = http.local_addr();
    let (response, body) = post(addr, &modern_request(&rpc(1, "server/discover", modern(json!({})))));
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(body["result"]["resultType"], "complete");
    assert_eq!(body["result"]["cacheScope"], "public");

    let (_, body) = post(addr, &modern_request(&rpc(2, "tools/call", modern(json!({ "name": "echo", "arguments": { "k": "v" } })))));
    assert_eq!(body["result"]["structuredContent"], json!({ "k": "v" }));
    assert_eq!(body["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["version"], "0.1.0");

    let (_, body) = post(addr, &modern_request(&rpc(3, "tools/call", modern(json!({ "name": "名前", "arguments": {} })))));
    assert_eq!(body["result"]["isError"], false);

    let (_, body) = post(addr, &modern_request(&rpc(4, "resources/read", modern(json!({ "uri": "orbweave://tabs" })))));
    assert_eq!(body["result"]["contents"][0]["uri"], "orbweave://tabs");

    let (response, body) = post(addr, &modern_request(&rpc(5, "tools/call", modern(json!({ "name": "fail" })))));
    assert_eq!(response.status, 200);
    assert_eq!(body["result"]["isError"], true);
}

#[test]
fn modern_header_mismatches_are_rejected() {
    let (http, _, _) = start(false);
    let addr = http.local_addr();
    let body = rpc(1, "tools/call", modern(json!({ "name": "echo" })));
    let base = || ClientRequest::post("/mcp").bearer(TOKEN).header("Accept", "application/json, text/event-stream").json(&body);
    let cases = [
        base().header("Mcp-Method", "tools/call").header("Mcp-Name", "echo"),
        base().header("MCP-Protocol-Version", "2026-07-28").header("Mcp-Name", "echo"),
        base().header("MCP-Protocol-Version", "2026-07-28").header("Mcp-Method", "tools/list").header("Mcp-Name", "echo"),
        base().header("MCP-Protocol-Version", "2026-07-28").header("Mcp-Method", "tools/call"),
        base().header("MCP-Protocol-Version", "2026-07-28").header("Mcp-Method", "tools/call").header("Mcp-Name", "other"),
        base().header("MCP-Protocol-Version", "2025-11-25").header("Mcp-Method", "tools/call").header("Mcp-Name", "echo"),
    ];
    for request in cases {
        let (response, error) = post(addr, &request);
        assert_eq!(response.status, 400);
        assert_eq!(error["error"]["code"], -32020);
        assert_eq!(error["id"], 1);
    }
}

#[test]
fn modern_http_error_statuses() {
    let (http, _, _) = start(false);
    let addr = http.local_addr();
    let (missing, body) = post(addr, &modern_request(&rpc(1, "does/not/exist", modern(json!({})))));
    assert_eq!(missing.status, 404);
    assert_eq!(body["error"]["code"], -32601);

    let unsupported =
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2031-01-01", "io.modelcontextprotocol/clientCapabilities": {} } });
    let (response, body) = post(addr, &modern_request(&rpc(2, "tools/list", unsupported)));
    assert_eq!(response.status, 400);
    assert_eq!(body["error"]["code"], -32022);

    let header_only = ClientRequest::post("/mcp")
        .bearer(TOKEN)
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&rpc(3, "tools/list", json!({})));
    let (response, body) = post(addr, &header_only);
    assert_eq!(response.status, 400);
    assert_eq!(body["error"]["code"], -32602);

    let (response, body) = post(addr, &modern_request(&rpc(4, "tools/call", modern(json!({ "name": "missing" })))));
    assert_eq!(response.status, 400);
    assert_eq!(body["error"]["code"], -32602);

    let batch = ClientRequest::post("/mcp").bearer(TOKEN).json(&json!([rpc(5, "tools/list", modern(json!({})))]));
    let (response, body) = post(addr, &batch);
    assert_eq!(response.status, 400);
    assert_eq!(body["error"]["code"], -32600);

    let (response, body) = post(addr, &ClientRequest::post("/mcp").bearer(TOKEN).header("Content-Type", "application/json").body("{oops"));
    assert_eq!(response.status, 400);
    assert_eq!(body["error"]["code"], -32700);

    let wrong_type = ClientRequest::post("/mcp").bearer(TOKEN).header("Content-Type", "text/plain").body("{}");
    assert_eq!(fetch(addr, &wrong_type).unwrap().status, 415);

    let response_msg = ClientRequest::post("/mcp").bearer(TOKEN).json(&json!({ "jsonrpc": "2.0", "id": 9, "result": {} }));
    assert_eq!(fetch(addr, &response_msg).unwrap().status, 400);
}

#[test]
fn tool_progress_streams_over_sse() {
    let (http, _, _) = start(false);
    let mut params = modern(json!({ "name": "progress" }));
    params["_meta"]["progressToken"] = json!(7);
    let request = modern_request(&rpc(1, "tools/call", params));
    let response = HttpClient::connect(http.local_addr()).unwrap().stream(&request).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    assert_eq!(response.header("x-accel-buffering"), Some("no"));
    let messages: Vec<Value> = response.events().map(|e| serde_json::from_str(&e.unwrap().data).unwrap()).collect();
    assert_eq!(messages.len(), 4);
    for (i, note) in messages[..3].iter().enumerate() {
        assert_eq!(note["method"], "notifications/progress");
        assert_eq!(note["params"]["progressToken"], 7);
        assert_eq!(note["params"]["progress"], (i + 1) as f64);
    }
    assert_eq!(messages[3]["id"], 1);
    assert_eq!(messages[3]["result"]["structuredContent"], json!({ "done": true }));
}

#[test]
fn progress_token_without_sse_accept_gets_plain_json() {
    let (http, _, _) = start(false);
    let mut params = modern(json!({ "name": "progress" }));
    params["_meta"]["progressToken"] = json!("t");
    let body = rpc(1, "tools/call", params);
    let request = ClientRequest::post("/mcp")
        .bearer(TOKEN)
        .header("Accept", "application/json")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "progress")
        .json(&body);
    let (response, body) = post(http.local_addr(), &request);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(body["result"]["structuredContent"], json!({ "done": true }));
}

#[test]
fn listen_stream_acknowledges_forwards_and_closes_gracefully() {
    let (http, mcp, _) = start(false);
    let request = modern_request(&rpc(42, "subscriptions/listen", modern(json!({ "notifications": { "toolsListChanged": true } }))));
    let response = HttpClient::connect(http.local_addr()).unwrap().stream(&request).unwrap();
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    let mut events = response.events();
    let ack: Value = serde_json::from_str(&events.next().unwrap().unwrap().data).unwrap();
    assert_eq!(ack["method"], "notifications/subscriptions/acknowledged");
    assert_eq!(ack["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], 42);
    mcp.notify_tools_changed();
    let changed: Value = serde_json::from_str(&events.next().unwrap().unwrap().data).unwrap();
    assert_eq!(changed["method"], "notifications/tools/list_changed");
    assert_eq!(changed["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], 42);
    mcp.close_subscriptions();
    let closed: Value = serde_json::from_str(&events.next().unwrap().unwrap().data).unwrap();
    assert_eq!(closed["id"], 42);
    assert_eq!(closed["result"]["resultType"], "complete");
    assert!(events.next().is_none());
}

#[test]
fn closing_the_connection_cancels_a_json_call() {
    let (http, _, observed) = start(false);
    let addr = http.local_addr();
    let body = rpc(1, "tools/call", modern(json!({ "name": "slow" })));
    let request = modern_request(&body);
    let mut stream = TcpStream::connect(addr).unwrap();
    let bytes = serde_json::to_vec(&body).unwrap();
    let mut head = format!("POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n", bytes.len());
    for (k, v) in &request.headers {
        if !k.eq_ignore_ascii_case("content-type") {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    head.push_str("Content-Type: application/json\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(&bytes).unwrap();
    wait_for(&observed.slow_started);
    drop(stream);
    wait_for(&observed.cancelled);
}

#[test]
fn closing_an_sse_stream_cancels_the_call() {
    let (http, _, observed) = start(false);
    let mut params = modern(json!({ "name": "slow" }));
    params["_meta"]["progressToken"] = json!("x");
    let request = modern_request(&rpc(1, "tools/call", params));
    let response = HttpClient::connect(http.local_addr()).unwrap().stream(&request);
    wait_for(&observed.slow_started);
    drop(response);
    thread::sleep(Duration::from_millis(50));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !observed.cancelled.load(Ordering::SeqCst) {
        assert!(std::time::Instant::now() < deadline, "sse disconnect did not cancel");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_call_that_gives_up_ends_its_sse_stream() {
    let (http, _, _) = start(false);
    let mut params = modern(json!({ "name": "give_up" }));
    params["_meta"]["progressToken"] = json!("g");
    let request = modern_request(&rpc(1, "tools/call", params));
    let client = HttpClient::connect(http.local_addr()).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let started = std::time::Instant::now();
    let response = client.stream(&request).unwrap();
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    let body = response.read_all().expect("the stream should end instead of hanging");
    assert!(body.is_empty(), "a cancelled call must not answer: {:?}", String::from_utf8_lossy(&body));
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn a_panicking_tool_answers_with_an_internal_error() {
    let (http, _, _) = start(false);
    let (response, body) = post(http.local_addr(), &modern_request(&rpc(3, "tools/call", modern(json!({ "name": "explode" })))));
    assert_eq!(response.status, 500);
    assert_eq!(body["id"], 3);
    assert_eq!(body["error"]["code"], -32603);
}

#[test]
fn vendor_methods_work_over_http() {
    let (http, _, _) = start(false);
    let (_, body) =
        post(http.local_addr(), &ClientRequest::post("/mcp").bearer(TOKEN).json(&rpc(1, "orbweave/hello", json!({ "client": "x" }))));
    assert_eq!(body["result"]["client"], "x");
}

#[test]
fn repeated_modern_headers_are_a_mismatch() {
    let (http, _, _) = start(false);
    let addr = http.local_addr();
    let body = rpc(1, "tools/call", modern(json!({ "name": "echo", "arguments": {} })));
    assert_eq!(post(addr, &modern_request(&body)).0.status, 200);
    for (name, value) in [("MCP-Protocol-Version", "2025-11-25"), ("Mcp-Method", "tools/list"), ("Mcp-Name", "slow")] {
        let (response, error) = post(addr, &modern_request(&body).header(name, value));
        assert_eq!((response.status, &error["error"]["code"]), (400, &json!(-32020)), "{name}");
        assert_eq!(error["id"], 1);
    }
}
