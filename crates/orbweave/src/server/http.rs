use std::io;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use orbweave_net::CancelFlag;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::guard::ANY_HOST;
use orbweave_net::http::{Exchange, Request, Response, Router, Server as HttpServer, ServerConfig, SseEvent};
use orbweave_net::mcp::{Caller as McpCaller, Server, Transport};
use orbweave_platform::App;
use orbweave_registry::Permission;
use serde_json::{Value, json};

use super::{Session, Shared, http_principal};
use crate::browser::{self, events::BrowserEvent};
use crate::commands::surfaces::stream::event_json;
use crate::error::{ErrorCode, Failure};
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
        let cancel = CancelFlag::new();
        let watch = exchange.watch_disconnect(&cancel).ok();
        let outcome = self.shared.call(session.caller(), spec.id, args, &cancel);
        drop(watch);
        match outcome {
            Ok(value) => exchange.respond(Response::json(200, &value)),
            Err(failure) => exchange.respond(Response::json(status_for(&failure), &failure.to_value())),
        }
    }

    fn events(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let cursor = request.header("last-event-id").map(str::to_owned).or_else(|| request.query_param("cursor"));
        let types: Vec<String> = request
            .query_param("types")
            .map(|t| t.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default();
        let tabs: Vec<String> = request
            .query_param("tabs")
            .map(|t| t.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default();
        let filter = crate::browser::events::EventFilter { types, tabs };
        let (sender, receiver) = channel::<(Vec<BrowserEvent>, std::sync::mpsc::Receiver<BrowserEvent>)>();
        self.shared.proxy.send(Box::new(move |app: &mut App| {
            browser::with(app, move |browser, _app| {
                let backlog = if cursor.is_some() { browser.events.since(cursor.as_deref()) } else { Vec::new() };
                let _ = sender.send((backlog, browser.events.subscribe()));
            });
        }));
        let Ok((backlog, live)) = receiver.recv_timeout(Duration::from_secs(10)) else {
            return exchange.respond(Response::json(503, &json!({ "usage": "the browser did not answer" })));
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
                Ok(event) => send(&mut stream, &event)?,
                Err(RecvTimeoutError::Timeout) => stream.keepalive()?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    fn mcp(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let session = self.session(&request);
        let principal = self.principal(&session);
        self.shared.remember(&principal, session);
        let caller = McpCaller { transport: Transport::Http, peer: Some(exchange.peer().to_string()), principal: Some(principal) };
        self.mcp.handle_http(request, exchange, Some(caller))
    }
}

fn router(api: Api) -> Router {
    let routes = [api.clone(), api.clone(), api.clone(), api.clone(), api.clone(), api.clone()];
    let [health, ready, list, run, events, mcp] = routes;
    Router::new()
        .get("/healthz", move |request: Request, exchange: &mut Exchange<'_>| health.health(request, exchange))
        .get("/readyz", move |request: Request, exchange: &mut Exchange<'_>| ready.ready(request, exchange))
        .get("/api/v1/commands", move |request: Request, exchange: &mut Exchange<'_>| list.list(request, exchange))
        .post("/api/v1/commands/{name}", move |request: Request, exchange: &mut Exchange<'_>| run.run(request, exchange))
        .get("/api/v1/events", move |request: Request, exchange: &mut Exchange<'_>| events.events(request, exchange))
        .post("/mcp", move |request: Request, exchange: &mut Exchange<'_>| mcp.mcp(request, exchange))
}

fn config(token: Option<String>, any_host: bool) -> ServerConfig {
    ServerConfig {
        bearer_token: token,
        public_paths: PUBLIC_PATHS.iter().map(|path| (*path).to_owned()).collect(),
        jsonrpc_paths: vec!["/mcp".into()],
        extra_allowed_hosts: if any_host { vec![ANY_HOST.into()] } else { Vec::new() },
        ..ServerConfig::default()
    }
}

pub fn start_local(shared: &Arc<Shared>, mcp: &Arc<Server>, port: u16, token: Option<String>) -> Option<HttpServer> {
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
            std::fs::read_to_string(path).map(|token| token.trim().to_owned()).map_err(|error| format!("cannot read {path}: {error}"))
        }
        _ => {
            let path = run_dir.path().join(REMOTE_TOKEN_FILE);
            if let Ok(token) = std::fs::read_to_string(&path)
                && !token.trim().is_empty()
            {
                return Ok(token.trim().to_owned());
            }
            let token = orbweave_sys::random_token();
            orbweave_sys::paths::write_atomic(&path, token.as_bytes()).map_err(|error| error.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
            Ok(token)
        }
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
    match HttpServer::bind(addr, config(Some(token), true), router(api)) {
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
    use crate::error::CommandError;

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
}
