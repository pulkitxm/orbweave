use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use orbweave_net::CancelFlag;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::guard::ANY_HOST;
use orbweave_net::http::{Exchange, Request, Response, Router, Server as HttpServer, ServerConfig, SseEvent};
use orbweave_net::jsonrpc::{self, Request as RpcRequest};
use orbweave_net::mcp::{Caller as McpCaller, Server, Transport};
use orbweave_net::ws::{Message, WsSender};
use orbweave_platform::App;
use orbweave_registry::Permission;
use serde_json::{Value, json};

use super::{Session, Shared, http_principal};
use crate::browser::events::{BrowserEvent, EventFilter};
use crate::browser::{self};
use crate::command::Caller;
use crate::commands::surfaces::stream::event_json;
use crate::commands::surfaces::{files, hidden_tabs};
use crate::error::{CommandError, ErrorCode, Failure};
use crate::role::LaunchOptions;

pub const AGENT_HEADER: &str = "x-orbweave-agent";
pub const PUBLIC_PATHS: &[&str] = &["/healthz", "/readyz"];
pub const REMOTE_TOKEN_FILE: &str = "remote-token";
const KEEPALIVE: Duration = Duration::from_secs(15);

pub fn status_for(failure: &Failure) -> u16 {
    match failure {
        Failure::Usage(_) => 400,
        Failure::Internal(_) => 500,
        Failure::Command(error) => match error.code {
            ErrorCode::NotFound => 404,
            ErrorCode::DeniedByPolicy | ErrorCode::KilledByUser | ErrorCode::ApprovalRequired => 403,
            ErrorCode::LeaseConflict | ErrorCode::PausedByUser => 409,
            ErrorCode::ResourceLimit => 503,
            ErrorCode::Timeout => 504,
            ErrorCode::UnsupportedOnPlatform => 501,
            _ => 422,
        },
    }
}

#[derive(Clone)]
struct Api {
    shared: Arc<Shared>,
    mcp: Arc<Server>,
    client: &'static str,
}

impl Api {
    fn session(&self, request: &Request) -> Session {
        let agent = request.header(AGENT_HEADER).map(str::trim).filter(|agent| !agent.is_empty()).map(crate::browser::agents::slug);
        let profile = request.query_param("profile").filter(|p| p == "full").unwrap_or_else(|| "core".into());
        let packs = request
            .query_param("packs")
            .map(|packs| packs.split(',').map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default();
        Session { client: self.client.into(), agent: agent.filter(|a| !a.is_empty()), human: false, profile, packs, connection: 0 }
    }

    fn principal(&self, session: &Session) -> String {
        http_principal(session)
    }

    fn health(&self, _request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        exchange.respond(Response::json(200, &json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") })))
    }

    fn ready(&self, _request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let (sender, receiver) = channel();
        self.shared.proxy.send(Box::new(move |_app: &mut App| {
            let _ = sender.send(());
        }));
        match receiver.recv_timeout(Duration::from_secs(5)) {
            Ok(()) => exchange.respond(Response::json(200, &json!({ "ready": true }))),
            Err(_) => exchange.respond(Response::json(503, &json!({ "ready": false }))),
        }
    }

    fn list(&self, _request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let commands: Vec<Value> = self
            .shared
            .catalogue
            .registry
            .commands()
            .filter(|spec| spec.surfaces.http && spec.permission != Permission::Admin)
            .map(|spec| {
                json!({
                    "id": spec.id,
                    "tool": spec.tool_name(),
                    "title": spec.title,
                    "summary": spec.summary,
                    "permission": spec.permission.as_str(),
                    "inputSchema": spec.input_schema(),
                    "outputSchema": spec.output_schema(),
                })
            })
            .collect();
        exchange.respond(Response::json(200, &json!({ "commands": commands })))
    }

    fn run(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let name = request.param("name").unwrap_or_default().to_owned();
        let registry = &self.shared.catalogue.registry;
        let Some(spec) = registry.get(&name).or_else(|| registry.by_tool_name(&name)).filter(|spec| spec.surfaces.http) else {
            return exchange.respond(Response::json(404, &json!({ "usage": format!("unknown command {name}") })));
        };
        let args = if request.body.iter().all(u8::is_ascii_whitespace) {
            json!({})
        } else {
            match serde_json::from_slice::<Value>(&request.body) {
                Ok(args) => args,
                Err(error) => return exchange.respond(Response::json(400, &json!({ "usage": format!("the body is not JSON: {error}") }))),
            }
        };
        let session = self.session(&request);
        if wants_stream(&request) {
            return self.run_streaming(session.caller(), spec.id, args, exchange);
        }
        let cancel = CancelFlag::new();
        let watch = exchange.watch_disconnect(&cancel).ok();
        let outcome = self.shared.call(session.caller(), spec.id, args, &cancel);
        drop(watch);
        match outcome {
            Ok(value) => exchange.respond(Response::json(200, &value)),
            Err(failure) => exchange.respond(Response::json(status_for(&failure), &failure.to_value())),
        }
    }

    fn run_streaming(&self, caller: Caller, id: &'static str, args: Value, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let cancel = CancelFlag::new();
        let watch = exchange.watch_disconnect(&cancel).ok();
        let mut stream = exchange.sse(&[])?;
        stream.event("progress", &json!({ "command": id, "status": "running" }).to_string())?;
        let (sender, receiver) = channel();
        let shared = Arc::clone(&self.shared);
        let running = cancel.clone();
        let spawned = std::thread::Builder::new().name("http-call".into()).spawn(move || {
            let _ = sender.send(shared.call(caller, id, args, &running));
        });
        if let Err(error) = spawned {
            let failure = Failure::Internal(format!("cannot run the command: {error}"));
            stream.event("error", &failure.to_value().to_string())?;
            return stream.finish().map(drop);
        }
        loop {
            match receiver.recv_timeout(KEEPALIVE) {
                Ok(outcome) => {
                    drop(watch);
                    match outcome {
                        Ok(value) => stream.event("result", &value.to_string())?,
                        Err(failure) => stream.event("error", &failure.to_value().to_string())?,
                    }
                    return stream.finish().map(drop);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if stream.keepalive().is_err() {
                        cancel.cancel();
                        return Ok(());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    fn file(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let id = request.param("id").unwrap_or_default().to_owned();
        let (sender, receiver) = channel();
        self.shared.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, _app| {
                let _ = sender.send(browser.surfaces.files.path(&id).map(std::path::Path::to_path_buf));
            });
        }));
        let missing = || {
            Response::json(404, &json!({ "error": { "code": "not_found", "message": "no such file", "hint": "use the id from a result" } }))
        };
        let Ok(Some(path)) = receiver.recv_timeout(Duration::from_secs(10)) else {
            return exchange.respond(missing());
        };
        match std::fs::read(&path) {
            Ok(bytes) => exchange.respond(Response::new(200).header("Content-Type", files::content_type(&path)).body(bytes)),
            Err(_) => exchange.respond(missing()),
        }
    }

    fn events(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let cursor = request
            .header("last-event-id")
            .map(str::to_owned)
            .or_else(|| request.query_param("since"))
            .or_else(|| request.query_param("cursor"));
        let types = list_param(&request, "types");
        let tabs = list_param(&request, "tabs");
        let agent = self.session(&request).caller().agent_id().unwrap_or_default().to_owned();
        let (sender, receiver) = channel::<Option<(Vec<BrowserEvent>, std::sync::mpsc::Receiver<BrowserEvent>, EventFilter)>>();
        self.shared.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, _app| {
                if browser.agents.is_stopped(&agent) || !browser.settings.agents.enabled {
                    let _ = sender.send(None);
                    return;
                }
                let filter = EventFilter { types, tabs, include_hidden: false, hidden_tabs: hidden_tabs(browser) };
                let backlog = if cursor.is_some() { browser.events.since(cursor.as_deref()) } else { Vec::new() };
                let _ = sender.send(Some((backlog, browser.events.subscribe(), filter)));
            });
        }));
        let (backlog, live, filter) = match receiver.recv_timeout(Duration::from_secs(10)) {
            Ok(Some(stream)) => stream,
            Ok(None) => {
                let error = CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop and tell the user");
                return exchange.respond(Response::json(403, &Failure::Command(error).to_value()));
            }
            Err(_) => return exchange.respond(Response::json(503, &json!({ "usage": "the browser did not answer" }))),
        };
        let shutdown = exchange.shutdown_signal();
        let mut stream = exchange.sse(&[])?;
        let send = |stream: &mut orbweave_net::http::SseStream<std::net::TcpStream>, event: &BrowserEvent| -> io::Result<()> {
            if !filter.matches(event) {
                return Ok(());
            }
            stream.send(&SseEvent {
                event: Some(event.kind.clone()),
                data: event_json(event).to_string(),
                id: Some(event.cursor.clone()),
                retry: None,
            })
        };
        for event in &backlog {
            send(&mut stream, event)?;
        }
        loop {
            if shutdown.is_set() {
                return Ok(());
            }
            match live.recv_timeout(KEEPALIVE) {
                Ok(event) => {
                    send(&mut stream, &event)?;
                    if event.kind == "kill_switch" {
                        return Ok(());
                    }
                }
                Err(RecvTimeoutError::Timeout) => stream.keepalive()?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    fn ws(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let caller = self.session(&request).caller();
        let mut socket = match orbweave_net::ws::accept(&request, exchange, None) {
            Ok(socket) => socket,
            Err(_) => return Ok(()),
        };
        let sender = socket.sender();
        let closed = CancelFlag::new();
        let running = Arc::new(AtomicUsize::new(0));
        loop {
            match socket.recv() {
                Ok(Message::Text(text)) => {
                    let request = match parse_ws(&text) {
                        Ok(Some(request)) => request,
                        Ok(None) => continue,
                        Err(answer) => {
                            let _ = sender.send_text(&answer.to_string());
                            continue;
                        }
                    };
                    let id = request.id.to_value();
                    let Some(turn) = Turn::take(&running) else {
                        let _ = sender.send_text(&ws_error(id, -32603, "too many requests in flight", None).to_string());
                        continue;
                    };
                    let api = self.clone();
                    let (caller, replies, closed) = (caller.clone(), sender.clone(), closed.clone());
                    let spawned = std::thread::Builder::new().name("ws-request".into()).spawn(move || {
                        let _turn = turn;
                        api.ws_request(&caller, request, &replies, &closed);
                    });
                    if spawned.is_err() {
                        let _ = sender.send_text(&ws_error(id, -32603, "could not start the request", None).to_string());
                    }
                }
                Ok(Message::Binary(_)) => {
                    let _ = sender.send_text(&ws_error(Value::Null, -32700, "send JSON-RPC as text frames", None).to_string());
                }
                Ok(Message::Pong(_)) => {}
                Ok(Message::Close(_)) | Err(_) => {
                    closed.cancel();
                    return Ok(());
                }
            }
        }
    }

    fn ws_request(&self, caller: &Caller, request: RpcRequest, sender: &WsSender, closed: &CancelFlag) {
        let reply = |value: Value| {
            let _ = sender.send_text(&value.to_string());
        };
        let id = request.id.to_value();
        let params = if request.params.is_null() { json!({}) } else { request.params };
        match request.method.as_str() {
            WS_INVOKE => {
                let registry = &self.shared.catalogue.registry;
                let name = params.get("command").and_then(Value::as_str).unwrap_or_default();
                let Some(spec) = registry.get(name).or_else(|| registry.by_tool_name(name)).filter(|spec| spec.surfaces.http) else {
                    return reply(ws_error(id, -32601, &format!("unknown command {name}"), None));
                };
                let args = params.get("params").cloned().unwrap_or_else(|| json!({}));
                match self.shared.call(caller.clone(), spec.id, args, closed) {
                    Ok(value) => reply(json!({ "jsonrpc": "2.0", "id": id, "result": value })),
                    Err(Failure::Usage(message)) => reply(ws_error(id, -32602, &message, None)),
                    Err(failure) => reply(ws_error(id, -32000, &failure.line(), Some(failure.to_value()))),
                }
            }
            WS_SUBSCRIBE => {
                let types = strings_of(&params, "types");
                let tabs = strings_of(&params, "tabs");
                match self.subscribe(caller, types, tabs) {
                    Some((live, filter, cursor)) => {
                        reply(json!({ "jsonrpc": "2.0", "id": id, "result": { "subscribed": true, "cursor": cursor } }));
                        forward_events(&live, &filter, sender, closed);
                    }
                    None => {
                        let error =
                            CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop and tell the user");
                        let failure = Failure::Command(error);
                        reply(ws_error(id, -32000, &failure.line(), Some(failure.to_value())));
                    }
                }
            }
            other => reply(ws_error(id, -32601, &format!("unknown method {other}"), None)),
        }
    }

    fn subscribe(&self, caller: &Caller, types: Vec<String>, tabs: Vec<String>) -> Option<(Receiver<BrowserEvent>, EventFilter, String)> {
        let agent = caller.agent_id().unwrap_or_default().to_owned();
        let (sender, receiver) = channel();
        self.shared.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, _app| {
                if browser.agents.is_stopped(&agent) || !browser.settings.agents.enabled {
                    let _ = sender.send(None);
                    return;
                }
                let filter = EventFilter { types, tabs, include_hidden: false, hidden_tabs: hidden_tabs(browser) };
                let _ = sender.send(Some((browser.events.subscribe(), filter, browser.events.cursor())));
            });
        }));
        receiver.recv_timeout(Duration::from_secs(10)).ok().flatten()
    }

    fn mcp(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let session = self.session(&request);
        let principal = self.principal(&session);
        self.shared.remember(&principal, session);
        let caller = McpCaller { transport: Transport::Http, peer: Some(exchange.peer().to_string()), principal: Some(principal) };
        self.mcp.handle_http(request, exchange, Some(caller))
    }
}

pub fn wants_stream(request: &Request) -> bool {
    request.header("accept").is_some_and(|accept| accept.split(',').any(|kind| kind.trim().starts_with("text/event-stream")))
}

pub const WS_INVOKE: &str = "orbweave/invoke";
pub const WS_SUBSCRIBE: &str = "events/subscribe";
pub const WS_EVENT: &str = "orbweave/event";

fn ws_error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data.and_then(|data| data.get("error").cloned()) {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

const MAX_WS_IN_FLIGHT: usize = 256;

struct Turn(Arc<AtomicUsize>);

impl Turn {
    fn take(running: &Arc<AtomicUsize>) -> Option<Turn> {
        let turn = Turn(Arc::clone(running));
        (running.fetch_add(1, Ordering::SeqCst) < MAX_WS_IN_FLIGHT).then_some(turn)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn parse_ws(text: &str) -> Result<Option<RpcRequest>, Value> {
    match jsonrpc::parse(text.as_bytes()) {
        Ok(jsonrpc::Message::Request(request)) => Ok(Some(request)),
        Ok(_) => Ok(None),
        Err(failure) => {
            let id = failure.id.map_or(Value::Null, |id| id.to_value());
            Err(ws_error(id, failure.error.code, &failure.error.message, None))
        }
    }
}

fn strings_of(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

pub fn ws_event(event: &BrowserEvent) -> Value {
    let mut params = serde_json::Map::new();
    params.insert("type".into(), Value::String(event.kind.clone()));
    params.insert("cursor".into(), Value::String(event.cursor.clone()));
    if let Value::Object(data) = crate::commands::surfaces::compact(event.data.clone()) {
        for (key, value) in data {
            params.entry(key).or_insert(value);
        }
    }
    json!({ "jsonrpc": "2.0", "method": WS_EVENT, "params": params })
}

fn forward_events(live: &Receiver<BrowserEvent>, filter: &EventFilter, sender: &WsSender, closed: &CancelFlag) {
    while !closed.is_cancelled() {
        match live.recv_timeout(Duration::from_millis(500)) {
            Ok(event) => {
                if filter.matches(&event) && sender.send_text(&ws_event(&event).to_string()).is_err() {
                    return;
                }
                if event.kind == "kill_switch" {
                    let _ = sender.close(1008, "the user stopped agents");
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn list_param(request: &Request, name: &str) -> Vec<String> {
    request
        .query_param(name)
        .map(|list| list.split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

fn router(api: Api) -> Router {
    let routes = [api.clone(), api.clone(), api.clone(), api.clone(), api.clone(), api.clone(), api.clone(), api.clone()];
    let [health, ready, list, run, events, mcp, ws, file] = routes;
    Router::new()
        .get("/healthz", move |request: Request, exchange: &mut Exchange<'_>| health.health(request, exchange))
        .get("/readyz", move |request: Request, exchange: &mut Exchange<'_>| ready.ready(request, exchange))
        .get("/api/v1/commands", move |request: Request, exchange: &mut Exchange<'_>| list.list(request, exchange))
        .post("/api/v1/commands/{name}", move |request: Request, exchange: &mut Exchange<'_>| run.run(request, exchange))
        .get("/api/v1/events", move |request: Request, exchange: &mut Exchange<'_>| events.events(request, exchange))
        .post("/mcp", move |request: Request, exchange: &mut Exchange<'_>| mcp.mcp(request, exchange))
        .get("/ws", move |request: Request, exchange: &mut Exchange<'_>| ws.ws(request, exchange))
        .get("/api/v1/files/{id}", move |request: Request, exchange: &mut Exchange<'_>| file.file(request, exchange))
}

fn config(token: String, any_host: bool) -> ServerConfig {
    ServerConfig {
        bearer_token: Some(token.into()),
        public_paths: PUBLIC_PATHS.iter().map(|path| (*path).to_owned()).collect(),
        jsonrpc_paths: vec!["/mcp".into()],
        extra_allowed_hosts: if any_host { vec![ANY_HOST.into()] } else { Vec::new() },
        ..ServerConfig::default()
    }
}

pub fn start_local(shared: &Arc<Shared>, mcp: &Arc<Server>, port: u16, token: String) -> Option<HttpServer> {
    let api = Api { shared: Arc::clone(shared), mcp: Arc::clone(mcp), client: "http" };
    match HttpServer::bind(("127.0.0.1", port), config(token, false), router(api)) {
        Ok(server) => Some(server),
        Err(error) => {
            eprintln!("orbweave: cannot start the HTTP API on port {port}: {error}");
            None
        }
    }
}

pub fn remote_token(run_dir: &RunDir, auth: Option<&str>) -> Result<String, String> {
    match auth {
        Some(spec) if spec.starts_with("token-env:") => {
            let name = &spec["token-env:".len()..];
            std::env::var(name)
                .ok()
                .filter(|token| !token.trim().is_empty())
                .map(|token| token.trim().to_owned())
                .ok_or_else(|| format!("{name} is not set"))
        }
        Some(spec) if spec.starts_with("token-file:") => {
            let path = &spec["token-file:".len()..];
            let token = std::fs::read_to_string(path).map_err(|error| format!("cannot read {path}: {error}"))?;
            Some(token.trim().to_owned()).filter(|token| !token.is_empty()).ok_or_else(|| format!("{path} is empty"))
        }
        _ => run_dir.load_or_create_secret(REMOTE_TOKEN_FILE).map_err(|error| error.to_string()),
    }
}

pub fn scope_of(text: Option<&str>) -> Permission {
    match text {
        Some("interact") => Permission::Interact,
        Some("full") => Permission::Sensitive,
        _ => Permission::Read,
    }
}

pub fn start_remote(
    shared: &Arc<Shared>,
    mcp: &Arc<Server>,
    run_dir: &RunDir,
    addr: &str,
    options: &LaunchOptions,
) -> (Option<HttpServer>, Permission) {
    let scope = scope_of(options.listen_scope.as_deref());
    let token = match remote_token(run_dir, options.listen_auth.as_deref()) {
        Ok(token) => token,
        Err(error) => {
            eprintln!("orbweave: the remote listener needs a token: {error}");
            return (None, scope);
        }
    };
    let api = Api { shared: Arc::clone(shared), mcp: Arc::clone(mcp), client: "remote" };
    match HttpServer::bind(addr, config(token, true), router(api)) {
        Ok(server) => {
            eprintln!("orbweave: remote listener on {} ({} scope)", server.local_addr(), scope.as_str());
            (Some(server), scope)
        }
        Err(error) => {
            eprintln!("orbweave: cannot listen on {addr}: {error}");
            (None, scope)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_map_to_http_statuses() {
        assert_eq!(status_for(&Failure::Usage("x".into())), 400);
        assert_eq!(status_for(&Failure::Command(CommandError::not_found("x"))), 404);
        assert_eq!(status_for(&Failure::Command(CommandError::denied("x"))), 403);
        assert_eq!(status_for(&Failure::Command(CommandError::new(ErrorCode::LeaseConflict, "x"))), 409);
        assert_eq!(status_for(&Failure::Command(CommandError::timeout("x"))), 504);
        assert_eq!(status_for(&Failure::Command(CommandError::new(ErrorCode::NavigationFailed, "x"))), 422);
    }

    #[test]
    fn websocket_events_flatten_their_data() {
        let event = BrowserEvent {
            cursor: "c4".into(),
            kind: "download_done".into(),
            at_ms: 0,
            data: json!({ "tab": "t7", "id": "d3", "error": null }),
            hidden: false,
        };
        assert_eq!(
            ws_event(&event),
            json!({ "jsonrpc": "2.0", "method": "orbweave/event", "params": { "type": "download_done", "cursor": "c4", "tab": "t7", "id": "d3" } })
        );
        let failure = Failure::Command(CommandError::denied("no"));
        let error = ws_error(json!(2), -32000, &failure.line(), Some(failure.to_value()));
        assert_eq!(error["error"]["data"]["code"], "denied_by_policy");
    }

    #[test]
    fn remote_scopes_default_to_read() {
        assert_eq!(scope_of(None), Permission::Read);
        assert_eq!(scope_of(Some("interact")), Permission::Interact);
        assert_eq!(scope_of(Some("full")), Permission::Sensitive);
    }

    #[test]
    fn remote_tokens_come_from_the_environment_a_file_or_the_run_dir() {
        let dir = std::env::temp_dir().join(format!("ow-remote-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let run_dir = RunDir::new(&dir);
        let generated = remote_token(&run_dir, None).unwrap();
        assert!(generated.len() >= 32);
        assert_eq!(remote_token(&run_dir, None).unwrap(), generated);
        let file = dir.join("given");
        std::fs::write(&file, "  secret-value\n").unwrap();
        assert_eq!(remote_token(&run_dir, Some(&format!("token-file:{}", file.display()))).unwrap(), "secret-value");
        assert!(remote_token(&run_dir, Some("token-env:ORBWEAVE_TEST_NO_SUCH_VAR")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_and_shared_remote_tokens_are_not_used() {
        let dir = std::env::temp_dir().join(format!("ow-remote-weak-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let run_dir = RunDir::new(&dir);
        let file = dir.join("empty");
        std::fs::write(&file, " \n").unwrap();
        assert!(remote_token(&run_dir, Some(&format!("token-file:{}", file.display()))).is_err());
        std::fs::write(dir.join(REMOTE_TOKEN_FILE), "short").unwrap();
        assert!(remote_token(&run_dir, None).unwrap().len() >= 32);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = || std::fs::metadata(dir.join(REMOTE_TOKEN_FILE)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(), 0o600);
            let private = remote_token(&run_dir, None).unwrap();
            std::fs::set_permissions(dir.join(REMOTE_TOKEN_FILE), std::fs::Permissions::from_mode(0o644)).unwrap();
            assert_ne!(remote_token(&run_dir, None).unwrap(), private);
            assert_eq!(mode(), 0o600);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn websocket_messages_follow_json_rpc() {
        let request = parse_ws(r#"{"jsonrpc":"2.0","id":1,"method":"m"}"#).unwrap().unwrap();
        assert_eq!(request.method, "m");
        assert_eq!(parse_ws(r#"{"jsonrpc":"2.0","method":"m"}"#), Ok(None));
        let code = |text: &str| parse_ws(text).unwrap_err()["error"]["code"].clone();
        assert_eq!(code("{"), -32700);
        assert_eq!(code("[]"), -32600);
        assert_eq!(code(r#"{"jsonrpc":"2.0","id":null,"method":"m"}"#), -32600);
        assert_eq!(code(r#"{"jsonrpc":"2.0","id":{},"method":"m"}"#), -32600);
        assert_eq!(code(r#"{"id":1,"method":"m"}"#), -32600);
    }

    #[test]
    fn requests_in_flight_are_counted() {
        let running = Arc::new(AtomicUsize::new(0));
        let turns: Vec<Turn> = (0..MAX_WS_IN_FLIGHT).map(|_| Turn::take(&running).unwrap()).collect();
        assert!(Turn::take(&running).is_none());
        drop(turns);
        assert!(Turn::take(&running).is_some());
        assert_eq!(running.load(Ordering::SeqCst), 0);
    }
}
