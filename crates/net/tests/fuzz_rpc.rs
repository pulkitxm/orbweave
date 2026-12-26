mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::thread;
#[cfg(unix)]
use std::time::Duration;

use common::mutate::{Rng, mutate, rounds};
use common::{modern, server};
use orbweave_net::endpoint::{EndpointInfo, RunDir};
use orbweave_net::ipc::{IpcListener, IpcStream};
use orbweave_net::jsonrpc::{self, Message};
use orbweave_net::mcp::Caller;
use serde_json::{Value, json};

const PIECES: &[&[u8]] = &[
    b"null",
    b"\"id\":null,",
    b"\"id\":1.5,",
    b"\"id\":18446744073709551615,",
    b"\"jsonrpc\":\"1.0\",",
    b"\"result\":{},",
    b"\"error\":{},",
    b"\"params\":7,",
    b"[",
    b"]",
    b"{",
    b"}",
    b",",
    b"\"",
    b"\\u0000",
    b"\\ud800",
    b"\xff",
    b"1e999",
    b"[[[[[[[[[[[[[[[[",
];

fn ids() -> Vec<Value> {
    vec![json!(0), json!(-1), json!(i64::MAX), json!(i64::MIN), json!(""), json!("a"), json!("\u{0}\n\u{1f980}")]
}

fn message(rng: &mut Rng) -> Value {
    let id = rng.pick(&ids()).clone();
    let params = rng.pick(&[json!({}), json!([]), json!([1, null]), json!({ "a": { "b": [1.5, "x"] } })]).clone();
    match rng.below(6) {
        0 => json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }),
        1 => json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params }),
        2 => json!({ "jsonrpc": "2.0", "method": "notifications/x", "params": params }),
        3 => json!({ "jsonrpc": "2.0", "id": id, "result": params }),
        4 => json!({ "jsonrpc": "2.0", "error": { "code": -32700, "message": "m" } }),
        _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "m", "data": params } }),
    }
}

#[test]
fn messages_round_trip_and_mutants_are_classified() {
    let mut rng = Rng::new(7);
    for round in 0..rounds(40_000) {
        let value = message(&mut rng);
        let parsed = jsonrpc::parse(value.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.to_value(), value, "round {round}");
        let raw = mutate(&mut rng, value.to_string().as_bytes(), PIECES);
        match jsonrpc::parse(&raw) {
            Ok(message) => {
                let again = jsonrpc::parse(message.to_value().to_string().as_bytes()).unwrap();
                assert_eq!(again, message, "round {round}");
                assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap()["jsonrpc"], "2.0");
            }
            Err(failure) => {
                let is_json = serde_json::from_slice::<Value>(&raw).is_ok();
                let code = if is_json { jsonrpc::INVALID_REQUEST } else { jsonrpc::PARSE_ERROR };
                assert_eq!(failure.error.code, code, "round {round}: {}", raw.escape_ascii());
                assert_eq!(failure.to_value()["jsonrpc"], "2.0");
            }
        }
    }
}

#[test]
fn batches_and_odd_ids_are_refused_without_an_id() {
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let mut refused = vec![json!([]), json!([request]), json!([request, request]), json!([[]]), json!([1, 2])];
    refused.extend([json!(1.5), json!(u64::MAX), json!(true), json!([1]), json!({ "a": 1 }), Value::Null].map(|id| {
        let mut odd = request.clone();
        odd["id"] = id;
        odd
    }));
    for value in refused {
        let failure = jsonrpc::parse(value.to_string().as_bytes()).unwrap_err();
        assert_eq!((failure.error.code, failure.id), (jsonrpc::INVALID_REQUEST, None), "{value}");
    }
    let deep = "[".repeat(1_000_000);
    assert_eq!(jsonrpc::parse(deep.as_bytes()).unwrap_err().error.code, jsonrpc::PARSE_ERROR);
}

#[test]
fn an_error_without_an_id_is_not_answered() {
    let (server, _) = server(false);
    let (mut output, writer) = std::io::pipe().unwrap();
    let input = &b"{\"jsonrpc\":\"2.0\",\"error\":{\"code\":-32700,\"message\":\"m\"}}\n"[..];
    server.serve_stream(input, writer, Caller::stream(None)).unwrap();
    let mut answer = String::new();
    output.read_to_string(&mut answer).unwrap();
    assert_eq!(answer, "");
}

fn session_line(rng: &mut Rng, id: usize) -> Value {
    let id = if rng.one_in(2) { json!(id) } else { json!(format!("r{id}")) };
    let method = *rng.pick(&[
        "initialize",
        "ping",
        "server/discover",
        "tools/list",
        "tools/call",
        "resources/list",
        "resources/read",
        "resources/templates/list",
        "prompts/get",
        "orbweave/hello",
        "orbweave/nothing",
        "nothing",
        "",
    ]);
    let params = match rng.below(9) {
        0 => Value::Null,
        1 => json!([]),
        2 => json!({ "name": "echo", "arguments": { "x": 1 } }),
        3 => json!({ "name": "echo", "arguments": 5 }),
        4 => json!({ "name": 7 }),
        5 => json!({ "uri": "orbweave://tabs" }),
        6 => json!({ "protocolVersion": rng.pick(&[json!("2025-11-25"), json!("1999-01-01"), json!(3), Value::Null]) }),
        7 => json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": 5, "progressToken": [] } }),
        _ => json!({ "name": "fail", "_meta": { "progressToken": "t" } }),
    };
    let params = if params.is_object() && rng.one_in(3) { modern(params) } else { params };
    match rng.below(10) {
        0 => json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }),
        1 => json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": params }),
        2 => json!({ "jsonrpc": "2.0", "id": id, "result": params }),
        _ if params.is_null() => json!({ "jsonrpc": "2.0", "id": id, "method": method }),
        _ => json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
    }
}

fn key(id: &Value) -> String {
    id.to_string()
}

#[test]
fn hostile_sessions_over_ipc_get_one_answer_per_request() {
    let mut rng = Rng::new(8);
    let dir = std::env::temp_dir().join(format!("ow-fuzz-ipc-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&dir).unwrap();
    let name = orbweave_net::ipc::endpoint_name(&dir);
    let listener = IpcListener::bind(&name).unwrap();
    let (server, _) = server(true);
    for round in 0..rounds(25) {
        let mut wire = Vec::new();
        let mut wanted: HashMap<String, usize> = HashMap::new();
        let mut cancelled = Vec::new();
        for id in 0..120 {
            let value = session_line(&mut rng, id);
            let line = value.to_string().into_bytes();
            let line = if rng.one_in(4) { mutate(&mut rng, &line, PIECES) } else { line };
            for piece in line.split(|&b| b == b'\n') {
                match jsonrpc::parse(piece) {
                    Ok(Message::Request(request)) => *wanted.entry(key(&request.id.to_value())).or_default() += 1,
                    Ok(Message::Notification(note)) if note.method == "notifications/cancelled" => {
                        cancelled.push(key(&note.params["requestId"]));
                    }
                    Err(failure) if !piece.iter().all(u8::is_ascii_whitespace) => {
                        let id = failure.id.map_or("none".into(), |id| key(&id.to_value()));
                        *wanted.entry(id).or_default() += 1;
                    }
                    _ => {}
                }
            }
            wire.extend_from_slice(&line);
            wire.push(b'\n');
        }
        let client = IpcStream::connect(&name).unwrap();
        let stream = listener.accept().unwrap();
        let session = Arc::clone(&server);
        let serving = thread::spawn(move || session.serve_stream(stream.try_clone().unwrap(), stream, Caller::stream(None)));
        let mut writer = client.try_clone().unwrap();
        let mut seeds = Rng::new(rng.next());
        let writing = thread::spawn(move || {
            let mut rest = wire.as_slice();
            while !rest.is_empty() {
                let (piece, left) = rest.split_at((1 + seeds.below(4000)).min(rest.len()));
                writer.write_all(piece).unwrap();
                rest = left;
            }
            writer.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"last\",\"method\":\"orbweave/hello\"}\n").unwrap();
        });
        wanted.insert("\"last\"".into(), 1);
        let mut got: HashMap<String, usize> = HashMap::new();
        let mut lines = BufReader::new(client.try_clone().unwrap()).lines();
        #[cfg(unix)]
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        while wanted.iter().any(|(id, count)| got.get(id) != Some(count) && !cancelled.contains(id)) {
            let line = lines.next().unwrap().unwrap_or_else(|_| panic!("round {round}: wanted {wanted:?}, got {got:?}"));
            let reply: Value = serde_json::from_str(&line).unwrap();
            if reply.get("method").is_none() {
                *got.entry(reply.get("id").map_or("none".into(), key)).or_default() += 1;
            }
        }
        writing.join().unwrap();
        drop((client, lines));
        serving.join().unwrap().ok();
        for (id, count) in &got {
            assert!(wanted.get(id).is_some_and(|most| count <= most), "round {round}: {count} answers for {id}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_line_over_the_limit_is_refused_and_the_session_goes_on() {
    let (server, _) = server(false);
    let (output, writer) = std::io::pipe().unwrap();
    let (rest, hold) = std::io::pipe().unwrap();
    let reading = thread::spawn(move || {
        let lines = BufReader::new(output).lines().take(2).map(|line| line.unwrap()).collect::<Vec<String>>();
        drop(hold);
        lines
    });
    let flood = std::io::repeat(b'a').take(orbweave_net::mcp::MAX_LINE_BYTES as u64 + 5);
    let input = flood.chain(&b"\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"orbweave/hello\"}\n"[..]).chain(rest);
    server.serve_stream(input, writer, Caller::stream(None)).unwrap();
    let lines = reading.join().unwrap();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("line limit"));
    assert!(lines[1].contains("\"id\":1"));
}

#[test]
fn mutated_endpoint_files_never_yield_a_bad_token_or_a_crash() {
    let mut rng = Rng::new(9);
    let dir = std::env::temp_dir().join(format!("ow-fuzz-run-{}", orbweave_sys::random_u64()));
    let run = RunDir::new(&dir);
    let token = run.load_or_create_token().unwrap();
    let info = EndpointInfo::for_current_process("/tmp/orbweave.sock".into(), Some("http://127.0.0.1:1".into()));
    run.write_endpoint(&info).unwrap();
    let endpoint = std::fs::read(run.endpoint_file()).unwrap();
    for round in 0..rounds(4000) {
        std::fs::write(run.token_file(), mutate(&mut rng, token.as_bytes(), PIECES)).unwrap();
        if let Some(read) = run.read_token().unwrap() {
            assert!(read.len() >= 32, "round {round}");
            assert!(read.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "round {round}: {read:?}");
        }
        std::fs::write(run.endpoint_file(), mutate(&mut rng, &endpoint, PIECES)).unwrap();
        assert!(run.live_endpoint().unwrap().is_none(), "round {round}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
