use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Write};
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use orbweave_net::ipc::IpcStream;
use serde_json::{Value, json};

use super::{Connection, ensure_running};
use crate::role::McpOptions;

pub const REPLAY_ID: &str = "orbweave-bridge-initialize";
pub const RECONNECT_ATTEMPTS: u32 = 3;
const RECONNECT_PAUSE: Duration = Duration::from_millis(500);
const RESTARTED: &str = "the browser restarted; retry the call";
const INPUT_ENDED: &str = "the input ended before the call finished, so it was cancelled";

pub fn hello(options: &McpOptions) -> Value {
    json!({ "client": "mcp", "agent": options.client.agent, "profile": options.profile, "packs": options.packs })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Request { id: String, method: String },
    Notification { method: String },
    Response { id: String },
    Other,
}

pub fn classify(line: &str) -> Line {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Line::Other;
    };
    let method = message.get("method").and_then(Value::as_str).map(str::to_owned);
    let id = message.get("id").filter(|id| !id.is_null()).map(Value::to_string);
    match (id, method) {
        (Some(id), Some(method)) => Line::Request { id, method },
        (None, Some(method)) => Line::Notification { method },
        (Some(id), None) => Line::Response { id },
        (None, None) => Line::Other,
    }
}

pub fn lost_error(id: &str, reason: &str) -> String {
    let id: Value = serde_json::from_str(id).unwrap_or(Value::Null);
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": reason } }).to_string()
}

pub fn replayed_initialize(line: &str) -> Option<String> {
    let mut message: Value = serde_json::from_str(line).ok()?;
    message["id"] = Value::String(REPLAY_ID.into());
    Some(message.to_string())
}

#[derive(Default)]
struct State {
    writer: Option<IpcStream>,
    reader: Option<BufReader<IpcStream>>,
    inflight: BTreeSet<String>,
    initialize: Option<String>,
    initialized: Option<String>,
    input_done: bool,
}

struct Bridge {
    options: McpOptions,
    state: Mutex<State>,
    changed: Condvar,
    stdout: Mutex<io::Stdout>,
}

fn write_line(writer: &mut IpcStream, line: &str) -> io::Result<()> {
    writer.write_all(line.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

impl Bridge {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn print(&self, line: &str) -> bool {
        let mut stdout = self.stdout.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        stdout.write_all(line.as_bytes()).and_then(|()| stdout.write_all(b"\n")).and_then(|()| stdout.flush()).is_ok()
    }

    fn fail(&self, kind: &Line) {
        if let Line::Request { id, .. } = kind
            && self.state().inflight.remove(id)
        {
            self.print(&lost_error(id, RESTARTED));
        }
    }

    fn forward(&self, line: &str) {
        let kind = classify(line);
        let writer = {
            let mut state = self.state();
            match &kind {
                Line::Request { id, method } => {
                    if method == "initialize" {
                        state.initialize = Some(line.to_owned());
                    }
                    state.inflight.insert(id.clone());
                }
                Line::Notification { method } if method == "notifications/initialized" => state.initialized = Some(line.to_owned()),
                _ => {}
            }
            state.writer.as_ref().and_then(|writer| writer.try_clone().ok())
        };
        let writer = match writer {
            Some(writer) => Some(writer),
            None => self.connect(RECONNECT_ATTEMPTS),
        };
        let Some(mut writer) = writer else {
            return self.fail(&kind);
        };
        if write_line(&mut writer, line).is_err() {
            self.fail(&kind);
        }
    }

    fn connect(&self, attempts: u32) -> Option<IpcStream> {
        for attempt in 0..attempts {
            if attempt > 0 {
                std::thread::sleep(RECONNECT_PAUSE);
            }
            let Ok(endpoint) = ensure_running(self.options.client.no_launch) else {
                continue;
            };
            let Ok(connection) = Connection::open(&endpoint, &hello(&self.options)) else {
                continue;
            };
            let (mut writer, reader) = connection.into_stream();
            let mut state = self.state();
            let replay: Vec<String> =
                [state.initialize.as_deref().and_then(replayed_initialize), state.initialized.clone()].into_iter().flatten().collect();
            if replay.iter().any(|line| write_line(&mut writer, line).is_err()) {
                continue;
            }
            let copy = writer.try_clone().ok();
            state.writer = Some(writer);
            state.reader = Some(reader);
            self.changed.notify_all();
            return copy;
        }
        None
    }

    fn disconnected(&self) {
        let mut state = self.state();
        state.writer = None;
        let reason = if state.input_done { INPUT_ENDED } else { RESTARTED };
        let lost: Vec<String> = std::mem::take(&mut state.inflight).into_iter().collect();
        drop(state);
        for id in lost {
            self.print(&lost_error(&id, reason));
        }
    }

    fn next_reader(&self) -> Option<BufReader<IpcStream>> {
        let mut state = self.state();
        loop {
            if let Some(reader) = state.reader.take() {
                return Some(reader);
            }
            if state.input_done {
                return None;
            }
            state = self.changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

pub fn run(options: McpOptions) -> ExitCode {
    if let Err(error) = ensure_running(options.client.no_launch) {
        eprintln!("{}", error.message());
        return ExitCode::from(error.exit_code());
    }
    let bridge = Arc::new(Bridge { options, state: Mutex::default(), changed: Condvar::new(), stdout: Mutex::new(io::stdout()) });
    if bridge.connect(1).is_none() {
        eprintln!("orbweave: cannot reach the browser");
        return ExitCode::from(1);
    }
    let input = Arc::clone(&bridge);
    let upstream = std::thread::Builder::new().name("mcp-stdin".into()).spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if !line.trim().is_empty() {
                input.forward(&line);
            }
        }
        let mut state = input.state();
        state.input_done = true;
        if let Some(writer) = state.writer.as_ref() {
            finish_writing(writer);
        }
        input.changed.notify_all();
    });
    if let Err(error) = upstream {
        eprintln!("orbweave: cannot start the stdio bridge: {error}");
        return ExitCode::from(1);
    }
    let replay_id = Value::String(REPLAY_ID.into()).to_string();
    while let Some(mut reader) = bridge.next_reader() {
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = line.trim_end_matches(['\r', '\n']);
                    if let Line::Response { id } = classify(line) {
                        if id == replay_id {
                            continue;
                        }
                        bridge.state().inflight.remove(&id);
                    }
                    if !bridge.print(line) {
                        return ExitCode::SUCCESS;
                    }
                }
            }
        }
        bridge.disconnected();
    }
    ExitCode::SUCCESS
}

#[cfg(unix)]
fn finish_writing(stream: &IpcStream) {
    let _ = stream.shutdown_write();
}

#[cfg(not(unix))]
fn finish_writing(stream: &IpcStream) {
    let _ = stream;
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_classified_by_id_and_method() {
        assert_eq!(
            classify(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call"}"#),
            Line::Request { id: "3".into(), method: "tools/call".into() }
        );
        assert_eq!(
            classify(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Line::Notification { method: "notifications/initialized".into() }
        );
        assert_eq!(classify(r#"{"jsonrpc":"2.0","id":"a","result":{}}"#), Line::Response { id: "\"a\"".into() });
        assert_eq!(classify("not json"), Line::Other);
    }

    #[test]
    fn lost_calls_get_an_error_with_their_own_id() {
        let error: Value = serde_json::from_str(&lost_error("\"x1\"", RESTARTED)).unwrap();
        assert_eq!(error["id"], "x1");
        assert_eq!(error["error"]["code"], -32000);
        let numeric: Value = serde_json::from_str(&lost_error("7", INPUT_ENDED)).unwrap();
        assert_eq!(numeric["id"], 7);
    }

    #[test]
    fn the_initialize_request_is_replayed_under_a_private_id() {
        let replay =
            replayed_initialize(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#).unwrap();
        let message: Value = serde_json::from_str(&replay).unwrap();
        assert_eq!(message["id"], REPLAY_ID);
        assert_eq!(message["params"]["protocolVersion"], "2025-11-25");
    }
}
