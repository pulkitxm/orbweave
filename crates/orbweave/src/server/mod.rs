pub mod http;
pub mod profiles;

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use orbweave_core::AgentAccess;
use orbweave_net::CancelFlag;
use orbweave_net::endpoint::EndpointInfo;
use orbweave_net::ipc::{IpcListener, IpcStream};
use orbweave_net::jsonrpc::Error as RpcError;
use orbweave_net::mcp::{
    CacheHint, CallContext, CallError, Caller as McpCaller, Content, MAX_LINE_BYTES, ResourceError, ResourceProvider, ResourceRead, Server,
    ServerInfo, ToolProvider, ToolResult, Transport, VendorHandler,
};
use orbweave_platform::{App, Proxy};
use orbweave_registry::Permission;
use serde_json::{Value, json};

use crate::browser::{self, Browser, windows};
use crate::catalogue::Catalogue;
use crate::command::{Agent, Caller, Responder, Surface};
use crate::commands::surfaces::skills;
use crate::dispatch::dispatch;
use crate::error::{CommandError, Failure, Outcome, outcome_to_value};

pub const HELLO: &str = "orbweave/hello";
pub const RUN: &str = "orbweave/run";
pub const OPEN: &str = "orbweave/open";
pub const PING: &str = "orbweave/ping";
pub const REMOTE: &str = "remote";
pub const MAX_CALL: Duration = Duration::from_secs(600);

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
            (Some(agent), REMOTE) => format!("{REMOTE}-{agent}"),
            (Some(agent), _) => agent.clone(),
            (None, "cli" | "http" | "remote") => self.client.clone(),
            (None, client) => format!("{client}#{}", self.connection),
        };
        Caller::Agent(Agent { id, client: self.client.clone(), connection: self.connection })
    }

    pub fn agent_id(&self) -> String {
        self.caller().agent_id().unwrap_or("user").to_owned()
    }

    pub fn adopt_client_name(&mut self, client_info: Option<&Value>) -> bool {
        if self.agent.is_some() || self.human || self.client != "mcp" {
            return false;
        }
        let Some(name) = client_info.and_then(|info| info.get("name")).and_then(Value::as_str) else {
            return false;
        };
        let slug = crate::browser::agents::slug(name);
        if slug.is_empty() {
            return false;
        }
        self.agent = Some(format!("{slug}#{}", self.connection));
        true
    }
}

pub fn http_principal(session: &Session) -> String {
    format!("{}|{}|{}|{}", session.client, session.agent.as_deref().unwrap_or_default(), session.profile, session.packs.join(","))
}

struct Answer(Sender<Outcome>);

impl Answer {
    fn send(self, outcome: Outcome) {
        let _ = self.0.send(outcome);
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        let _ = self.0.send(Err(Failure::Internal("the browser dropped the call".into())));
    }
}

pub struct Shared {
    pub proxy: Proxy,
    pub catalogue: Arc<Catalogue>,
    sessions: Mutex<HashMap<String, Session>>,
    extra_packs: Mutex<HashMap<String, Vec<String>>>,
    connections: AtomicU64,
    ceiling: AtomicU8,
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

    pub fn remember(&self, principal: &str, session: Session) {
        lock(&self.sessions).entry(principal.to_owned()).or_insert(session);
    }

    pub fn adopt_client_name(&self, principal: Option<&str>, client_info: Option<&Value>) {
        if let Some(principal) = principal
            && let Some(session) = lock(&self.sessions).get_mut(principal)
        {
            session.adopt_client_name(client_info);
        }
    }

    pub fn packs(&self, session: &Session) -> Vec<String> {
        let mut packs = session.packs.clone();
        if let Some(extra) = lock(&self.extra_packs).get(&session.agent_id()) {
            for pack in extra {
                if !packs.contains(pack) {
                    packs.push(pack.clone());
                }
            }
        }
        packs
    }

    pub fn enable_packs(&self, agent: &str, packs: &[String]) -> Vec<String> {
        let mut map = lock(&self.extra_packs);
        let entry = map.entry(agent.to_owned()).or_default();
        for pack in packs {
            if !entry.contains(pack) {
                entry.push(pack.clone());
            }
        }
        entry.clone()
    }

    pub fn tool_enabled(&self, session: &Session, name: &str) -> bool {
        let Some(spec) = self.catalogue.registry.by_tool_name(name) else {
            return false;
        };
        spec.surfaces.mcp
            && spec.permission != Permission::Admin
            && within_ceiling(spec.permission, self.ceiling())
            && profiles::enabled(&session.profile, &self.packs(session), name)
    }

    pub fn ceiling(&self) -> AgentAccess {
        match self.ceiling.load(Ordering::SeqCst) {
            0 => AgentAccess::Off,
            1 => AgentAccess::ReadOnly,
            _ => AgentAccess::Full,
        }
    }

    pub fn set_ceiling(&self, access: AgentAccess) -> bool {
        let value = match access {
            AgentAccess::Off => 0,
            AgentAccess::ReadOnly => 1,
            AgentAccess::Full => 2,
        };
        self.ceiling.swap(value, Ordering::SeqCst) != value
    }

    pub fn call(&self, caller: Caller, id: &str, args: Value, cancel: &CancelFlag) -> Outcome {
        let (sender, receiver) = channel();
        let stopped = sender.clone();
        let _stop = cancel.on_cancel(move || {
            let _ = stopped.send(Err(Failure::Internal("cancelled".into())));
        });
        let (id, answer) = (id.to_owned(), Answer(sender));
        self.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, app| {
                let responder = Responder::new(move |outcome| answer.send(outcome));
                dispatch(app, browser, caller, &id, args, responder);
            });
        }));
        let late = || Err(Failure::Command(CommandError::timeout("the call did not finish in time")));
        receiver.recv_timeout(MAX_CALL).unwrap_or_else(|_| late())
    }

    pub fn open(&self, urls: Vec<String>, new_window: bool) {
        self.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, app| {
                if new_window {
                    windows::open_window(browser, app, urls);
                } else {
                    browser.open_urls(app, urls, Surface::Handoff);
                }
            });
        }));
    }
}

struct Tools(Arc<Shared>);

impl ToolProvider for Tools {
    fn tools(&self, caller: &McpCaller) -> Vec<Value> {
        let session = self.0.session(caller.principal.as_deref());
        orbweave_registry::mcp::tools(&self.0.catalogue.registry)
            .into_iter()
            .filter(|tool| tool.get("name").and_then(Value::as_str).is_some_and(|name| self.0.tool_enabled(&session, name)))
            .collect()
    }

    fn call(&self, name: &str, arguments: Value, context: &CallContext) -> Result<ToolResult, CallError> {
        self.0.adopt_client_name(context.caller.principal.as_deref(), context.protocol.client_info.as_ref());
        let session = self.0.session(context.caller.principal.as_deref());
        let Some(spec) = self.0.catalogue.registry.by_tool_name(name) else {
            return Err(CallError::NotFound);
        };
        if !self.0.tool_enabled(&session, name) {
            return if spec.surfaces.mcp && spec.permission != Permission::Admin && within_ceiling(spec.permission, self.0.ceiling()) {
                Ok(ToolResult::error(profiles::unlisted(name)))
            } else {
                Err(CallError::NotFound)
            };
        }
        match self.0.call(session.caller(), spec.id, arguments, &context.cancel) {
            Ok(value) => Ok(tool_result(value, self.0.catalogue.texts.get(spec.id).copied())),
            Err(Failure::Command(error)) => Ok(ToolResult { content: vec![Content::Text(error.line())], structured: None, is_error: true }),
            Err(Failure::Usage(message)) => Ok(ToolResult::error(message)),
            Err(Failure::Internal(message)) if message == "cancelled" => Err(CallError::Cancelled),
            Err(Failure::Internal(message)) => Err(CallError::Rpc(RpcError::internal(message))),
        }
    }
}

pub fn tool_result(mut value: Value, render: Option<fn(&Value) -> String>) -> ToolResult {
    let text = render.map(|render| render(&value)).filter(|text| !text.is_empty());
    let image = value.as_object_mut().and_then(|map| map.remove("image"));
    let decoded = image.as_ref().and_then(|image| {
        let data = orbweave_sys::base64::decode(image.get("data")?.as_str()?).ok()?;
        Some((data, image.get("mimeType")?.as_str()?.to_owned()))
    });
    let mut result = match decoded {
        Some((data, mime)) => ToolResult::json(value).with_image(data, &mime),
        None => {
            if let (Some(image), Some(map)) = (image, value.as_object_mut()) {
                map.insert("image".into(), image);
            }
            ToolResult::json(value)
        }
    };
    if let Some(text) = text {
        result.content[0] = Content::Text(text);
    }
    result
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
                let session = self.0.session(context.caller.principal.as_deref());
                if !may_open(&session, context.caller.transport) {
                    return Err(CallError::Rpc(RpcError::method_not_found(method)));
                }
                let urls = params
                    .get("urls")
                    .and_then(Value::as_array)
                    .map(|urls| urls.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default();
                self.0.open(urls, params["newWindow"] == json!(true));
                Ok(json!({ "ok": true }))
            }
            PING => Ok(json!({ "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION") })),
            _ => Err(CallError::Rpc(RpcError::method_not_found(method))),
        }
    }
}

pub fn within_ceiling(permission: Permission, ceiling: AgentAccess) -> bool {
    match ceiling {
        AgentAccess::Off => false,
        AgentAccess::ReadOnly => permission == Permission::Read,
        AgentAccess::Full => true,
    }
}

pub fn may_open(session: &Session, transport: Transport) -> bool {
    transport == Transport::Stream && session.human && session.client == "handoff"
}

pub const SKILL_URI: &str = "orbweave://skill";
pub const REFERENCE_URI: &str = "orbweave://reference";
pub const CAPABILITIES_URI: &str = "orbweave://capabilities";
pub const TABS_URI: &str = "orbweave://tabs";

struct Resources(Arc<Shared>);

impl ResourceProvider for Resources {
    fn resources(&self, _caller: &McpCaller) -> Vec<Value> {
        vec![
            json!({ "uri": SKILL_URI, "name": "skill", "title": "orbweave skill", "description": "How to use orbweave well: fast paths, token rules and safety rules", "mimeType": "text/markdown" }),
            json!({ "uri": REFERENCE_URI, "name": "reference", "title": "Command reference", "description": "Every command with its parameters", "mimeType": "text/markdown" }),
            json!({ "uri": CAPABILITIES_URI, "name": "capabilities", "title": "Capabilities", "description": "Version, engine, packs and endpoints", "mimeType": "application/json" }),
            json!({ "uri": TABS_URI, "name": "tabs", "title": "Tabs", "description": "Your tabs with their URLs and titles", "mimeType": "application/json" }),
        ]
    }

    fn read(&self, uri: &str, context: &CallContext) -> Result<ResourceRead, ResourceError> {
        let registry = &self.0.catalogue.registry;
        match uri {
            SKILL_URI => Ok(ResourceRead::text(uri, "text/markdown", &skills::main_skill(registry), CacheHint::private(0))),
            REFERENCE_URI => {
                Ok(ResourceRead::text(uri, "text/markdown", &orbweave_registry::docs::reference(registry), CacheHint::private(0)))
            }
            CAPABILITIES_URI | TABS_URI => {
                let session = self.0.session(context.caller.principal.as_deref());
                let id = if uri == TABS_URI { "tabs.list" } else { "capabilities" };
                match self.0.call(session.caller(), id, json!({}), &context.cancel) {
                    Ok(value) => Ok(ResourceRead::text(uri, "application/json", &value.to_string(), CacheHint::private(0))),
                    Err(failure) => Err(ResourceError::Rpc(RpcError::internal(failure.line()))),
                }
            }
            _ => Err(ResourceError::NotFound),
        }
    }
}

pub struct Handle {
    pub shared: Arc<Shared>,
    pub mcp: Arc<Server>,
    pub http: Option<orbweave_net::http::Server>,
    pub remote: Option<orbweave_net::http::Server>,
}

impl Handle {
    pub fn http_url(&self) -> Option<String> {
        self.http.as_ref().map(orbweave_net::http::Server::url)
    }

    pub fn set_token(&self, token: &str) {
        if let Some(http) = &self.http {
            http.set_token(Some(token.to_owned()));
        }
    }

    pub fn set_ceiling(&self, access: AgentAccess) {
        if self.shared.set_ceiling(access) {
            self.mcp.notify_tools_changed();
        }
    }

    pub fn enable_packs(&self, agent: &str, packs: &[String]) -> Vec<String> {
        let enabled = self.shared.enable_packs(agent, packs);
        self.mcp.notify_tools_changed();
        enabled
    }
}

pub fn server_info() -> ServerInfo {
    ServerInfo::new("orbweave", env!("CARGO_PKG_VERSION")).with_title("orbweave").with_instructions(&skills::instructions())
}

pub fn start(browser: &mut Browser, app: &mut App) -> Option<Handle> {
    let listener = browser.boot.listener.take()?;
    let shared = Arc::new(Shared {
        proxy: app.proxy(),
        catalogue: Arc::clone(&browser.catalogue),
        sessions: Mutex::default(),
        extra_packs: Mutex::default(),
        connections: AtomicU64::new(0),
        ceiling: AtomicU8::new(2),
    });
    let mcp = Arc::new(
        Server::new(server_info(), Tools(Arc::clone(&shared)))
            .with_resources(Resources(Arc::clone(&shared)))
            .with_vendor(Vendor(Arc::clone(&shared))),
    );
    let ipc = listener.name();
    let accept_shared = Arc::clone(&shared);
    let accept_mcp = Arc::clone(&mcp);
    let spawned = std::thread::Builder::new().name("ipc-accept".into()).spawn(move || accept(&listener, &accept_shared, &accept_mcp));
    if let Err(error) = spawned {
        eprintln!("orbweave: cannot start the IPC server: {error}");
        return None;
    }
    let local = local_api(browser, &shared, &mcp);
    let (remote, scope) = match browser.options.listen.clone() {
        Some(addr) => http::start_remote(&shared, &mcp, &browser.boot.run_dir, &addr, &browser.options),
        None => (None, Permission::Read),
    };
    browser.surfaces.remote_scope = scope;
    let url = local.as_ref().map(orbweave_net::http::Server::url);
    if let Err(error) = browser.boot.run_dir.write_endpoint(&EndpointInfo::for_current_process(ipc, url)) {
        eprintln!("orbweave: cannot write endpoint.json: {error}");
    }
    Some(Handle { shared, mcp, http: local, remote })
}

fn local_api(browser: &Browser, shared: &Arc<Shared>, mcp: &Arc<Server>) -> Option<orbweave_net::http::Server> {
    if !browser.settings.agents.enabled {
        return None;
    }
    match browser.boot.run_dir.load_or_create_token() {
        Ok(token) => http::start_local(shared, mcp, browser.settings.agents.port, token),
        Err(error) => {
            eprintln!("orbweave: the HTTP API stays off because the token file cannot be written: {error}");
            None
        }
    }
}

pub fn restart_local(browser: &mut Browser) {
    let Some(mut handle) = browser.surfaces.server.take() else {
        return;
    };
    if let Some(mut http) = handle.http.take() {
        http.shutdown();
    }
    handle.http = local_api(browser, &handle.shared, &handle.mcp);
    let endpoint = EndpointInfo::for_current_process(browser.boot.run_dir.ipc_endpoint(), handle.http_url());
    if let Err(error) = browser.boot.run_dir.write_endpoint(&endpoint) {
        eprintln!("orbweave: cannot write endpoint.json: {error}");
    }
    browser.surfaces.server = Some(handle);
}

pub fn stop(browser: &mut Browser) {
    if let Some(mut handle) = browser.surfaces.server.take() {
        handle.mcp.close_subscriptions();
        if let Some(http) = handle.http.as_mut() {
            http.shutdown();
        }
        if let Some(remote) = handle.remote.as_mut() {
            remote.shutdown();
        }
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

fn read_first_line(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut first = Vec::new();
    reader.take(MAX_LINE_BYTES as u64 + 1).read_until(b'\n', &mut first)?;
    Ok(first)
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
    let first = read_first_line(&mut reader)?;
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
    if let Some(agent) = hang_up(&shared.sessions, &shared.extra_packs, &principal) {
        shared.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, app| crate::commands::page::tabs::agent_left(browser, app, &agent));
        }));
    }
    result
}

fn hang_up(sessions: &Mutex<HashMap<String, Session>>, packs: &Mutex<HashMap<String, Vec<String>>>, principal: &str) -> Option<String> {
    let session = lock(sessions).remove(principal)?;
    let agent = session.agent_id();
    if !agent.ends_with(&format!("#{}", session.connection)) {
        return None;
    }
    lock(packs).remove(&agent);
    Some(agent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hanging_up_forgets_what_only_that_connection_can_use() {
        let named = Session { client: "cli".into(), agent: Some("codex".into()), connection: 1, ..Session::default() };
        let unnamed = Session { client: "mcp".into(), connection: 2, ..Session::default() };
        let sessions = Mutex::new(HashMap::from([("c1".to_owned(), named), ("c2".to_owned(), unnamed)]));
        let packs = Mutex::new(HashMap::from(["codex", "mcp#2"].map(|agent| (agent.to_owned(), vec!["forms".to_owned()]))));
        assert_eq!(hang_up(&sessions, &packs, "c1"), None);
        assert_eq!(hang_up(&sessions, &packs, "c2").as_deref(), Some("mcp#2"));
        assert!(lock(&sessions).is_empty());
        assert_eq!(lock(&packs).keys().collect::<Vec<_>>(), ["codex"]);
    }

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
    fn a_first_line_without_an_end_is_cut_off() {
        let mut endless = BufReader::new(io::repeat(b'a').take(MAX_LINE_BYTES as u64 + 1024 * 1024));
        assert_eq!(read_first_line(&mut endless).unwrap().len(), MAX_LINE_BYTES + 1);
        let mut normal = BufReader::new(&b"one\ntwo\n"[..]);
        assert_eq!(read_first_line(&mut normal).unwrap(), b"one\n");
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
        let remote = Session { client: REMOTE.into(), agent: Some("codex".into()), ..Session::default() };
        assert_eq!(remote.caller().agent_id(), Some("remote-codex"));
    }

    #[test]
    fn tools_no_space_allows_are_hidden() {
        assert!(within_ceiling(Permission::Navigate, AgentAccess::Full));
        assert!(within_ceiling(Permission::Read, AgentAccess::ReadOnly));
        assert!(!within_ceiling(Permission::Interact, AgentAccess::ReadOnly));
        assert!(!within_ceiling(Permission::Read, AgentAccess::Off));
    }

    #[test]
    fn only_a_second_launch_on_the_socket_may_open_user_tabs() {
        let handoff = Session::from_hello(&json!({ "client": "handoff", "human": true }), 1);
        assert!(may_open(&handoff, Transport::Stream));
        assert!(!may_open(&handoff, Transport::Http));
        let agent = Session::from_hello(&json!({ "client": "handoff" }), 2);
        assert!(!may_open(&agent, Transport::Stream));
        let cli = Session::from_hello(&json!({ "client": "cli", "human": true }), 3);
        assert!(!may_open(&cli, Transport::Stream));
    }
}
