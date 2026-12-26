mod support;
mod surfaces;

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use orbweave::catalogue::Catalogue;
use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::client::ClientRequest;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use orbweave_net::ws::{Message, WebSocket};
use orbweave_registry::{CommandSpec, Field, Permission, Shape};
use serde_json::{Map, Value, json};
use surfaces::{Instance, McpProcess, send};

const BODY_SECRET: &str = "balance-4711";
const CLOSED_SECRET: &str = "vault-9182";

const PAGE: &str = "<!doctype html><title>mine</title><h1>Mine</h1><p id=secret>balance-4711</p><button id=go>Go</button>\
<form><input name=note value=''><input type=password name=pin value='balance-4711'></form><script>localStorage.setItem('token', 'balance-4711');\
for (const kind of ['click', 'input', 'keydown', 'mousemove', 'wheel', 'submit', 'paste'])\
addEventListener(kind, function () { document.title = 'touched by ' + kind; }, true);</script>";
const CLOSED: &str = "<!doctype html><title>vault-9182</title><p>vault-9182</p>";

struct Site(Server);

impl Site {
    fn start() -> Site {
        let page = |body: &'static str| {
            move |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(body.as_bytes().to_vec()))
            }
        };
        let router = Router::new().get("/mine", page(PAGE)).get("/vault-9182", page(CLOSED)).get("/other", page("<title>other</title>"));
        Site(Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site"))
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.0.local_addr())
    }
}

#[derive(Debug)]
struct Answer {
    ok: bool,
    text: String,
}

impl Answer {
    fn is(&self, code: &str) -> bool {
        !self.ok && self.text.contains(code)
    }
}

trait Transport {
    fn name(&self) -> &'static str;
    fn offers(&self, spec: &CommandSpec) -> bool;
    fn call(&mut self, spec: &CommandSpec, args: &Value) -> Answer;
}

struct Socket(Connection);

impl Socket {
    fn open(browser: &Instance, hello: Value) -> Socket {
        Socket(Connection::open(&browser.endpoint().expect("endpoint"), &hello).expect("socket"))
    }

    fn agent(browser: &Instance, agent: &str) -> Socket {
        Socket::open(browser, json!({ "client": "cli", "agent": agent, "human": false }))
    }

    fn person(browser: &Instance) -> Socket {
        Socket::open(browser, json!({ "client": "cli", "human": true }))
    }

    fn run(&mut self, id: &str, args: Value) -> Value {
        self.0.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id}: {error}"))
    }
}

impl Transport for Socket {
    fn name(&self) -> &'static str {
        "socket"
    }

    fn offers(&self, spec: &CommandSpec) -> bool {
        spec.surfaces.cli || spec.surfaces.mcp || spec.surfaces.http
    }

    fn call(&mut self, spec: &CommandSpec, args: &Value) -> Answer {
        let answer = self.run(spec.id, args.clone());
        Answer { ok: answer.get("ok").is_some(), text: answer.to_string() }
    }
}

struct Mcp(McpProcess, u64);

impl Mcp {
    fn start(browser: &Instance, agent: &str) -> Mcp {
        let mut process = browser.mcp_as(agent);
        let hello = json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "policy", "version": "1" } });
        process.request(1, "initialize", hello);
        process.notify("notifications/initialized");
        Mcp(process, 1)
    }
}

impl Transport for Mcp {
    fn name(&self) -> &'static str {
        "mcp"
    }

    fn offers(&self, spec: &CommandSpec) -> bool {
        spec.surfaces.mcp && spec.permission != Permission::Admin
    }

    fn call(&mut self, spec: &CommandSpec, args: &Value) -> Answer {
        self.1 += 1;
        let answer = self.0.request(self.1, "tools/call", json!({ "name": spec.tool_name(), "arguments": args }));
        Answer { ok: answer["result"]["isError"] == false, text: answer.to_string() }
    }
}

struct Http {
    addr: std::net::SocketAddr,
    token: String,
    agent: String,
}

impl Transport for Http {
    fn name(&self) -> &'static str {
        "http"
    }

    fn offers(&self, spec: &CommandSpec) -> bool {
        spec.surfaces.http
    }

    fn call(&mut self, spec: &CommandSpec, args: &Value) -> Answer {
        let request = ClientRequest::post(&format!("/api/v1/commands/{}", spec.id)).bearer(&self.token);
        let answer = send(self.addr, &request.header("X-Orbweave-Agent", &self.agent).json(args));
        Answer { ok: answer.status == 200, text: answer.text().to_string() }
    }
}

struct Ws(WebSocket, u64);

impl Ws {
    fn open(browser: &Instance, agent: &str) -> Ws {
        let auth = format!("Bearer {}", browser.token());
        let headers = [("Authorization", auth.as_str()), ("X-Orbweave-Agent", agent)];
        let socket = orbweave_net::client::connect_websocket(browser.http(), "/ws", &headers).expect("websocket");
        socket.set_read_timeout(Some(Duration::from_secs(30))).expect("timeout");
        Ws(socket, 0)
    }
}

impl Transport for Ws {
    fn name(&self) -> &'static str {
        "websocket"
    }

    fn offers(&self, spec: &CommandSpec) -> bool {
        spec.surfaces.http
    }

    fn call(&mut self, spec: &CommandSpec, args: &Value) -> Answer {
        self.1 += 1;
        let request =
            json!({ "jsonrpc": "2.0", "id": self.1, "method": "orbweave/invoke", "params": { "command": spec.id, "params": args } });
        self.0.send_text(&request.to_string()).expect("send");
        loop {
            if let Message::Text(text) = self.0.recv().unwrap_or_else(|error| panic!("{}: {error}", spec.id)) {
                let answer: Value = serde_json::from_str(&text).expect("json");
                if answer["id"] == self.1 {
                    return Answer { ok: answer.get("result").is_some(), text };
                }
            }
        }
    }
}

fn transports(browser: &Instance, agent: &str) -> Vec<Box<dyn Transport + Send>> {
    vec![
        Box::new(Socket::agent(browser, agent)),
        Box::new(Mcp::start(browser, agent)),
        Box::new(Http { addr: browser.http(), token: browser.token(), agent: agent.to_owned() }),
        Box::new(Ws::open(browser, agent)),
    ]
}

fn value_for(field: &Field, url: &str) -> Value {
    let waits = field.name.to_lowercase().contains("timeout");
    match &field.shape {
        Shape::Any => json!("x"),
        Shape::Bool => json!(false),
        Shape::Int { min, .. } => json!(min.unwrap_or(1).max(i64::from(waits))),
        Shape::Num { min, .. } => json!(min.unwrap_or(1.0)),
        Shape::Str { format: Some("uri"), .. } => json!(url),
        Shape::Str { .. } if names_a_site(field.name) => json!(url),
        Shape::Str { format: Some("path"), .. } => json!(std::env::temp_dir().join("orbweave-policy-missing").display().to_string()),
        Shape::Str { min_len, .. } => json!("x".repeat(min_len.unwrap_or(1).max(1))),
        Shape::Enum(values) => json!(values[0]),
        Shape::Array { items, min_items, .. } => {
            let item = Field { shape: (**items).clone(), ..field.clone() };
            Value::Array(vec![value_for(&item, url); min_items.unwrap_or(1).max(1)])
        }
        Shape::Object(fields) => required(fields, url),
        Shape::Map(_) => json!({}),
    }
}

fn required(fields: &[Field], url: &str) -> Value {
    let wanted = fields.iter().filter(|field| field.required || field.name.to_lowercase().contains("timeout"));
    Value::Object(wanted.map(|field| (field.name.to_owned(), value_for(field, url))).collect::<Map<_, _>>())
}

fn names_a_site(name: &str) -> bool {
    ["url", "urls", "origin", "origins", "site"].contains(&name)
}

fn holding(field: &Field, id: &str) -> Option<Value> {
    if names_a_site(field.name) {
        return None;
    }
    match &field.shape {
        Shape::Str { format: None, .. } => Some(json!(id)),
        Shape::Array { items, min_items, .. } if matches!(**items, Shape::Str { .. }) => {
            Some(Value::Array(vec![json!(id); min_items.unwrap_or(1).max(1)]))
        }
        _ => None,
    }
}

fn calls_with(spec: &CommandSpec, id: &str, url: &str) -> Vec<(&'static str, Value)> {
    let mut calls = Vec::new();
    let fields: Vec<&Field> = match spec.param("tab") {
        Some(_) => spec.params.iter().filter(|field| names_a_tab(field.name) || field.name == "space").collect(),
        None => spec.params.iter().collect(),
    };
    for field in fields {
        if let Some(value) = holding(field, id) {
            let mut args = required(&spec.params, url);
            args[field.name] = value;
            calls.push((field.name, args));
        }
    }
    calls
}

fn names_a_tab(name: &str) -> bool {
    name == "tab" || name == "tabs"
}

struct Setup {
    browser: Instance,
    _site: Site,
    mine: String,
    closed: String,
    bank: String,
    url: String,
}

impl Setup {
    fn start(settings: Option<Value>) -> Setup {
        let site = Site::start();
        let mut state = orbweave_core::State::default();
        let bank = state.add_space("Bank", "b");
        state.space_mut(&bank).expect("bank").policy.agent_access = Some(orbweave_core::AgentAccess::Off);
        let browser = Instance::launch_seeded(&[], settings, Some(serde_json::to_value(&state).expect("state")));
        let mut person = Socket::person(&browser);
        let mut open = |path: &str, space: &str| {
            let opened = person.run("tab.open", json!({ "url": site.url(path), "space": space }));
            opened["ok"]["tab"].as_str().unwrap_or_else(|| panic!("{opened}")).to_owned()
        };
        let closed = open("/vault-9182", "Bank");
        let home = state.spaces[0].name.clone();
        let mine = open("/mine", &home);
        let url = site.url("/other");
        let setup = Setup { browser, _site: site, mine, closed, bank, url };
        setup.browser.eventually("the person's pages", || {
            let tabs = setup.persons_tabs(&mut Socket::person(&setup.browser));
            (tabs.len() == 2 && tabs[&setup.mine]["title"] == "mine" && tabs[&setup.closed]["title"] == CLOSED_SECRET).then_some(())
        });
        setup
    }

    fn persons_tabs(&self, person: &mut Socket) -> BTreeMap<String, Value> {
        let listed = person.run("tabs.list", json!({ "scope": "all" }));
        let tabs = listed["ok"]["tabs"].as_array().cloned().unwrap_or_default();
        tabs.into_iter()
            .filter_map(|mut tab| {
                let id = tab["tab"].as_str()?.to_owned();
                tab.as_object_mut()?.remove("sleeping");
                (id == self.mine || id == self.closed).then_some((id, tab))
            })
            .collect()
    }

    fn unchanged(&self, before: &BTreeMap<String, Value>, person: &Mutex<Socket>, call: impl Fn() -> String) {
        let now = self.persons_tabs(&mut person.lock().unwrap_or_else(PoisonError::into_inner));
        for (tab, was) in before {
            assert_eq!(now.get(tab).map(Value::to_string), Some(was.to_string()), "{} changed a person's tab", call());
        }
    }

    fn sweep(&self, agent: &str, probe: impl Fn(&mut dyn Transport, &CommandSpec) -> Vec<String> + Sync) {
        let catalogue = Catalogue::load();
        let found: Vec<String> = std::thread::scope(|scope| {
            let running: Vec<_> = transports(&self.browser, agent)
                .into_iter()
                .map(|mut transport| {
                    let (catalogue, probe) = (&catalogue, &probe);
                    scope.spawn(move || {
                        catalogue.registry.commands().flat_map(|spec| probe(transport.as_mut(), spec)).collect::<Vec<String>>()
                    })
                })
                .collect();
            running.into_iter().flat_map(|thread| thread.join().expect("transport")).collect()
        });
        assert!(found.is_empty(), "{} of the answers break the policy:\n{}", found.len(), found.join("\n"));
    }
}

fn report(transport: &dyn Transport, spec: &CommandSpec, args: &Value, why: &str, answer: &Answer) -> String {
    let text: String = answer.text.chars().take(260).collect();
    format!("{} {} ({}) {args}: {why}: {text}", transport.name(), spec.id, spec.permission.as_str())
}

fn always_refused(spec: &CommandSpec, answer: &Answer) -> bool {
    match spec.permission {
        Permission::Admin => answer.is("denied_by_policy") || answer.is("unknown") || answer.is("disabled"),
        _ => spec.id.starts_with("settings.") && answer.is("denied_by_policy"),
    }
}

#[test]
fn a_stopped_agent_gets_nothing_through_any_transport() {
    let setup = Setup::start(None);
    setup.browser.agent_json("alpha", &["tabs", "list"]);
    setup.browser.human_json(&["agents", "stop", "alpha"]);
    setup.sweep("alpha", |transport, spec| {
        let args = required(&spec.params, &setup.url);
        let answer = transport.call(spec, &args);
        let refused = answer.is("killed_by_user") || always_refused(spec, &answer) || (!transport.offers(spec) && !answer.ok);
        if refused { Vec::new() } else { vec![report(transport, spec, &args, "expected killed_by_user", &answer)] }
    });
}

#[test]
fn a_paused_agent_only_reads_through_any_transport() {
    let setup = Setup::start(None);
    setup.browser.agent_json("alpha", &["tab", "open", &setup.url]);
    setup.browser.human_json(&["agents", "pause", "alpha"]);
    setup.sweep("alpha", |transport, spec| {
        let args = required(&spec.params, &setup.url);
        let answer = transport.call(spec, &args);
        if spec.permission == Permission::Read {
            let refused = answer.is("paused_by_user") && spec.id != "wait.resume";
            return if refused { vec![report(transport, spec, &args, "expected a read", &answer)] } else { Vec::new() };
        }
        let refused = answer.is("paused_by_user") || always_refused(spec, &answer) || (!transport.offers(spec) && !answer.ok);
        if refused { Vec::new() } else { vec![report(transport, spec, &args, "expected paused_by_user", &answer)] }
    });
}

#[test]
fn a_closed_space_stays_closed_through_any_transport() {
    let setup = Setup::start(Some(json!({ "agents": { "confirm_sensitive": false } })));
    let person = Mutex::new(Socket::person(&setup.browser));
    let before = setup.persons_tabs(&mut person.lock().unwrap_or_else(PoisonError::into_inner));
    setup.browser.agent_json("alpha", &["tab", "open", &setup.url]);
    setup.sweep("alpha", |transport, spec| {
        let mut found = Vec::new();
        for id in [&setup.closed, &setup.bank] {
            for (name, args) in calls_with(spec, id, &setup.url) {
                let answer = transport.call(spec, &args);
                let named = names_a_tab(name) && id == &setup.closed || name == "space" && id == &setup.bank;
                if answer.text.contains(CLOSED_SECRET) {
                    found.push(report(transport, spec, &args, "shows a closed Space", &answer));
                } else if named && answer.ok && spec.permission != Permission::Read {
                    found.push(report(transport, spec, &args, "acts in a closed Space", &answer));
                }
                setup.unchanged(&before, &person, || report(transport, spec, &args, "ran just before", &answer));
            }
        }
        found
    });
    setup.unchanged(&before, &person, || "a call".to_owned());
}

#[test]
fn a_persons_tab_is_only_copied_through_any_transport() {
    let setup = Setup::start(None);
    let person = Mutex::new(Socket::person(&setup.browser));
    let before = setup.persons_tabs(&mut person.lock().unwrap_or_else(PoisonError::into_inner));
    setup.browser.agent_json("alpha", &["tab", "open", &setup.url]);
    setup.sweep("alpha", |transport, spec| {
        let mut found = Vec::new();
        for (name, args) in calls_with(spec, &setup.mine, &setup.url) {
            let answer = transport.call(spec, &args);
            let copies = spec.id == "tab.clone";
            if answer.text.contains(BODY_SECRET) {
                found.push(report(transport, spec, &args, "shows a person's page", &answer));
            } else if names_a_tab(name) && answer.ok && spec.permission != Permission::Read && !copies {
                found.push(report(transport, spec, &args, "acts in a person's tab", &answer));
            }
            setup.unchanged(&before, &person, || report(transport, spec, &args, "ran just before", &answer));
        }
        found
    });
    setup.unchanged(&before, &person, || "a call".to_owned());
}
