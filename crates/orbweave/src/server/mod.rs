pub mod profiles;

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use orbweave_net::CancelFlag;
use orbweave_net::endpoint::EndpointInfo;
use orbweave_net::ipc::{IpcListener, IpcStream};
use orbweave_net::jsonrpc::Error as RpcError;
use orbweave_net::mcp::{
    CallContext, CallError, Caller as McpCaller, Content, Server, ServerInfo, ToolProvider, ToolResult, VendorHandler,
};
use orbweave_platform::{App, Proxy};
use serde_json::{Value, json};

use crate::browser::{self, Browser};
use crate::catalogue::Catalogue;
use crate::command::{Agent, Caller, Responder, Surface};
use crate::dispatch::dispatch;
use crate::error::{CommandError, Failure, Outcome, outcome_to_value};

pub const HELLO: &str = "orbweave/hello";
pub const RUN: &str = "orbweave/run";
pub const OPEN: &str = "orbweave/open";
pub const PING: &str = "orbweave/ping";
pub const MAX_CALL: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub client: String,
    pub agent: Option<String>,
    pub human: bool,
    pub profile: String,
    pub packs: Vec<String>,
    pub connection: u64,
}

impl Session {
    pub fn from_hello(params: &Value, connection: u64) -> Session {
        let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
        Session {
            client: text("client").unwrap_or_else(|| "mcp".into()),
            agent: text("agent"),
            human: params.get("human").and_then(Value::as_bool).unwrap_or(false),
            profile: text("profile").unwrap_or_else(|| "core".into()),
            packs: params
                .get("packs")
                .and_then(Value::as_array)
                .map(|packs| packs.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default(),
            connection,
        }
    }

    pub fn caller(&self) -> Caller {
        if self.human {
            return Caller::Human(if self.client == "handoff" { Surface::Handoff } else { Surface::Terminal });
        }
        let id = match (&self.agent, self.client.as_str()) {
            (Some(agent), _) => agent.clone(),
            (None, "cli") => "cli".to_owned(),
            (None, client) => format!("{client}#{}", self.connection),
        };
        Caller::Agent(Agent { id, client: self.client.clone(), connection: self.connection })
    }
}

pub struct Shared {
    pub proxy: Proxy,
    pub catalogue: Arc<Catalogue>,
    sessions: Mutex<HashMap<String, Session>>,
    connections: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    pub fn session(&self, principal: Option<&str>) -> Session {
        principal.and_then(|p| lock(&self.sessions).get(p).cloned()).unwrap_or_else(|| Session {
            client: "mcp".into(),
            profile: "core".into(),
            ..Session::default()
        })
    }

    pub fn call(&self, caller: Caller, id: &str, args: Value, cancel: &CancelFlag) -> Outcome {
        let (sender, receiver) = channel();
        let id = id.to_owned();
        self.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, app| {
                let responder = Responder::new(move |outcome| {
                    let _ = sender.send(outcome);
                });
                dispatch(app, browser, caller, &id, args, responder);
            });
        }));
        let started = Instant::now();
        loop {
            match receiver.recv_timeout(POLL) {
                Ok(outcome) => return outcome,
                Err(RecvTimeoutError::Disconnected) => return Err(Failure::Internal("the browser dropped the call".into())),
                Err(RecvTimeoutError::Timeout) if cancel.is_cancelled() => return Err(Failure::Internal("cancelled".into())),
                Err(RecvTimeoutError::Timeout) if started.elapsed() > MAX_CALL => {
                    return Err(Failure::Command(CommandError::timeout("the call did not finish in time")));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub fn open(&self, urls: Vec<String>) {
        self.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, app| browser.open_urls(app, urls, Surface::Handoff));
        }));
    }
}

struct Tools(Arc<Shared>);

impl ToolProvider for Tools {
    fn tools(&self, caller: &McpCaller) -> Vec<Value> {
        let session = self.0.session(caller.principal.as_deref());
        orbweave_registry::mcp::tools(&self.0.catalogue.registry)
            .into_iter()
            .filter(|tool| {
                tool.get("name").and_then(Value::as_str).is_some_and(|name| profiles::enabled(&session.profile, &session.packs, name))
            })
            .collect()
    }

    fn call(&self, name: &str, arguments: Value, context: &CallContext) -> Result<ToolResult, CallError> {
        let session = self.0.session(context.caller.principal.as_deref());
        let Some(spec) = self.0.catalogue.registry.by_tool_name(name) else {
            return Err(CallError::NotFound);
        };
        if !profiles::enabled(&session.profile, &session.packs, name) {
            return Err(CallError::NotFound);
        }
        match self.0.call(session.caller(), spec.id, arguments, &context.cancel) {
            Ok(value) => Ok(tool_result(value)),
            Err(Failure::Command(error)) => Ok(ToolResult { content: vec![Content::Text(error.line())], structured: None, is_error: true }),
            Err(Failure::Usage(message)) => Ok(ToolResult::error(message)),
            Err(Failure::Internal(message)) if message == "cancelled" => Err(CallError::Cancelled),
            Err(Failure::Internal(message)) => Err(CallError::Rpc(RpcError::internal(message))),
        }
    }
}

pub fn tool_result(mut value: Value) -> ToolResult {
    let image = value.as_object_mut().and_then(|map| map.remove("image"));
    let decoded = image.as_ref().and_then(|image| {
        let data = orbweave_sys::base64::decode(image.get("data")?.as_str()?).ok()?;
        Some((data, image.get("mimeType")?.as_str()?.to_owned()))
    });
    match decoded {
        Some((data, mime)) => ToolResult::json(value).with_image(data, &mime),
        None => {
            if let (Some(image), Some(map)) = (image, value.as_object_mut()) {
                map.insert("image".into(), image);
            }
            ToolResult::json(value)
        }
    }
}

struct Vendor(Arc<Shared>);

impl VendorHandler for Vendor {
    fn prefix(&self) -> &str {
        "orbweave/"
    }

    fn handle(&self, method: &str, params: Value, context: &CallContext) -> Result<Value, CallError> {
        match method {
            RUN => {
                let session = self.0.session(context.caller.principal.as_deref());
                let Some(id) = params.get("id").and_then(Value::as_str) else {
                    return Err(CallError::Rpc(RpcError::invalid_params("orbweave/run needs an id")));
                };
                let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
                let outcome = self.0.call(session.caller(), id, args, &context.cancel);
                Ok(outcome_to_value(&outcome))
            }
            OPEN => {
                let urls = params
                    .get("urls")
                    .and_then(Value::as_array)
                    .map(|urls| urls.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default();
                self.0.open(urls);
                Ok(json!({ "ok": true }))
            }
            PING => Ok(json!({ "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION") })),
            _ => Err(CallError::Rpc(RpcError::method_not_found(method))),
        }
    }
}

pub struct Handle {
    pub shared: Arc<Shared>,
    pub mcp: Arc<Server>,
}

pub fn server_info() -> ServerInfo {
    ServerInfo::new("orbweave", env!("CARGO_PKG_VERSION")).with_title("orbweave").with_instructions(
        "Drive the user's orbweave browser in background tabs. Call session_info first, then tab_open, snapshot and act.",
    )
}

pub fn start(browser: &mut Browser, app: &mut App) -> Option<Handle> {
    let listener = browser.boot.listener.take()?;
    let shared = Arc::new(Shared {
        proxy: app.proxy(),
        catalogue: Arc::clone(&browser.catalogue),
        sessions: Mutex::default(),
        connections: AtomicU64::new(0),
    });
    let mcp = Arc::new(Server::new(server_info(), Tools(Arc::clone(&shared))).with_vendor(Vendor(Arc::clone(&shared))));
    let ipc = listener.name();
    let accept_shared = Arc::clone(&shared);
    let accept_mcp = Arc::clone(&mcp);
    let spawned = std::thread::Builder::new().name("ipc-accept".into()).spawn(move || accept(&listener, &accept_shared, &accept_mcp));
    if let Err(error) = spawned {
        eprintln!("orbweave: cannot start the IPC server: {error}");
        return None;
    }
    if let Err(error) = browser.boot.run_dir.load_or_create_token() {
        eprintln!("orbweave: cannot create the token file: {error}");
    }
    if let Err(error) = browser.boot.run_dir.write_endpoint(&EndpointInfo::for_current_process(ipc, None)) {
        eprintln!("orbweave: cannot write endpoint.json: {error}");
    }
    Some(Handle { shared, mcp })
}

pub fn stop(browser: &mut Browser) {
    if let Some(handle) = browser.surfaces.server.take() {
        handle.mcp.close_subscriptions();
    }
    let _ = browser.boot.run_dir.remove_endpoint();
}

fn accept(listener: &IpcListener, shared: &Arc<Shared>, mcp: &Arc<Server>) {
    loop {
        match listener.accept() {
            Ok(stream) => {
                let shared = Arc::clone(shared);
                let mcp = Arc::clone(mcp);
                let spawned = std::thread::Builder::new().name("ipc-connection".into()).spawn(move || {
                    if let Err(error) = serve(&shared, &mcp, stream)
                        && error.kind() != io::ErrorKind::BrokenPipe
                    {
                        eprintln!("orbweave: IPC connection ended: {error}");
                    }
                });
                if let Err(error) = spawned {
                    eprintln!("orbweave: cannot serve an IPC connection: {error}");
                }
            }
            Err(error) => {
                eprintln!("orbweave: IPC accept failed: {error}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

pub fn parse_hello(line: &[u8]) -> Option<Value> {
    let message: Value = serde_json::from_slice(line).ok()?;
    (message.get("method").and_then(Value::as_str) == Some(HELLO) && message.get("id").is_none())
        .then(|| message.get("params").cloned().unwrap_or_else(|| json!({})))
}

fn serve(shared: &Arc<Shared>, mcp: &Arc<Server>, stream: IpcStream) -> io::Result<()> {
    #[cfg(unix)]
    if !stream.peer_is_current_user()? {
        return Ok(());
    }
    let writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut first = Vec::new();
    reader.read_until(b'\n', &mut first)?;
    let connection = shared.connections.fetch_add(1, Ordering::SeqCst) + 1;
    let principal = format!("c{connection}");
    let hello = parse_hello(&first);
    let session = match &hello {
        Some(params) => Session::from_hello(params, connection),
        None => Session { client: "mcp".into(), profile: "core".into(), connection, ..Session::default() },
    };
    lock(&shared.sessions).insert(principal.clone(), session);
    let caller = McpCaller::stream(Some(&principal));
    let result = if hello.is_some() {
        mcp.serve_stream(reader, writer, caller)
    } else {
        mcp.serve_stream(Cursor::new(first).chain(reader), writer, caller)
    };
    lock(&shared.sessions).remove(&principal);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_lines_are_recognised_only_as_notifications() {
        let line = br#"{"jsonrpc":"2.0","method":"orbweave/hello","params":{"client":"cli","human":true}}"#;
        assert_eq!(parse_hello(line), Some(json!({ "client": "cli", "human": true })));
        let request = br#"{"jsonrpc":"2.0","id":1,"method":"orbweave/hello","params":{}}"#;
        assert_eq!(parse_hello(request), None);
        assert_eq!(parse_hello(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#), None);
        assert_eq!(parse_hello(b"not json"), None);
    }

    #[test]
    fn sessions_turn_into_callers() {
        let human = Session::from_hello(&json!({ "client": "cli", "human": true }), 1);
        assert_eq!(human.caller(), Caller::Human(Surface::Terminal));
        let named = Session::from_hello(&json!({ "client": "cli", "agent": "codex" }), 2);
        assert_eq!(named.caller().agent_id(), Some("codex"));
        let plain_cli = Session::from_hello(&json!({ "client": "cli" }), 5);
        assert_eq!(plain_cli.caller().agent_id(), Some("cli"));
        let anonymous = Session::from_hello(&json!({ "client": "mcp", "profile": "full", "packs": ["forms"] }), 3);
        assert_eq!(anonymous.caller().agent_id(), Some("mcp#3"));
        assert_eq!(anonymous.profile, "full");
        assert_eq!(anonymous.packs, vec!["forms".to_string()]);
        let handoff = Session::from_hello(&json!({ "client": "handoff", "human": true }), 4);
        assert_eq!(handoff.caller(), Caller::Human(Surface::Handoff));
    }
}
