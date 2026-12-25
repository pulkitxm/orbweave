#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use orbweave::catalogue::Catalogue;
use orbweave_net::client::{ClientRequest, ClientResponse, HttpClient};
use orbweave_net::endpoint::{EndpointInfo, RunDir};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

use crate::support::{BINARY, Run, TempDir, command, terminal};

pub const WAIT: Duration = Duration::from_secs(30);

static LAUNCHES: Mutex<()> = Mutex::new(());
static SPAWNS: Mutex<()> = Mutex::new(());

pub struct Instance {
    child: Option<Child>,
    data: TempDir,
    pub home: TempDir,
    _guard: MutexGuard<'static, ()>,
}

fn start(process: &mut Command) -> std::io::Result<Child> {
    let _one_at_a_time = SPAWNS.lock().unwrap_or_else(PoisonError::into_inner);
    process.spawn()
}

fn run(process: &mut Command) -> Run {
    let child = start(process.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()));
    match child.and_then(Child::wait_with_output) {
        Ok(output) => Run {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Err(error) => panic!("cannot run {BINARY}: {error}"),
    }
}

fn spawn(data: &Path, home: &Path, args: &[&str]) -> Child {
    command(data)
        .env("HOME", home)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap_or_else(|error| panic!("cannot start {BINARY}: {error}"))
}

fn clean_tty(text: &str) -> String {
    text.replace("^D", "").replace(['\r', '\u{8}'], "")
}

impl Instance {
    pub fn launch() -> Instance {
        Instance::launch_with(&[], None)
    }

    pub fn launch_with(args: &[&str], settings: Option<Value>) -> Instance {
        Instance::launch_seeded(args, settings, None)
    }

    pub fn launch_seeded(args: &[&str], settings: Option<Value>, state: Option<Value>) -> Instance {
        let guard = LAUNCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let data = TempDir::new("surfaces");
        let home = TempDir::new("surfaces-home");
        if let Some(settings) = settings {
            std::fs::write(data.path().join("settings.json"), settings.to_string()).expect("write settings.json");
        }
        if let Some(state) = state {
            std::fs::write(data.path().join("state.json"), state.to_string()).expect("write state.json");
        }
        let child = spawn(data.path(), home.path(), args);
        let mut instance = Instance { child: Some(child), data, home, _guard: guard };
        instance.wait_ready();
        instance
    }

    pub fn restart(&mut self) {
        self.stop();
        let started = Instant::now();
        while self.endpoint().is_some() {
            assert!(started.elapsed() < WAIT, "the old endpoint stayed live");
            std::thread::sleep(Duration::from_millis(100));
        }
        self.child = Some(spawn(self.data.path(), self.home.path(), &[]));
        self.wait_ready();
    }

    pub fn data_dir(&self) -> &Path {
        self.data.path()
    }

    pub fn run_dir(&self) -> RunDir {
        RunDir::new(self.data.path().join("run"))
    }

    pub fn endpoint(&self) -> Option<EndpointInfo> {
        self.run_dir().live_endpoint().ok().flatten()
    }

    fn wait_ready(&mut self) {
        let started = Instant::now();
        while self.endpoint().is_none() {
            if let Some(child) = self.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                panic!("the browser exited before it was ready: {status}");
            }
            assert!(started.elapsed() < Duration::from_secs(60), "the browser did not write endpoint.json");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn command(&self) -> Command {
        let mut process = command(self.data.path());
        process.env("HOME", self.home.path());
        process
    }

    pub fn cli(&self, args: &[&str]) -> Run {
        run(self.command().args(args).arg("--no-launch"))
    }

    pub fn agent(&self, agent: &str, args: &[&str]) -> Run {
        let mut full = vec!["--agent", agent];
        full.extend_from_slice(args);
        self.cli(&full)
    }

    pub fn agent_json(&self, agent: &str, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let result = self.agent(agent, &full);
        assert!(result.ok(), "{agent}: orbweave {} failed with {:?}: {}", args.join(" "), result.status, result.stderr);
        result.json()
    }

    pub fn human(&self, args: &[&str]) -> Run {
        let mut process = terminal(&[args, &["--no-launch"]].concat());
        process
            .env("ORBWEAVE_DATA_DIR", self.data.path())
            .env("ORBWEAVE_HIDDEN", "1")
            .env("ORBWEAVE_FILTER_DOWNLOADS", "off")
            .env("HOME", self.home.path());
        for key in
            ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CODEX_SANDBOX", "CODEX_THREAD_ID", "CURSOR_AGENT", "GEMINI_CLI", "ORBWEAVE_AGENT"]
        {
            process.env_remove(key);
        }
        let mut result = run(&mut process);
        result.stdout = clean_tty(&result.stdout);
        result
    }

    pub fn human_json(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let result = self.human(&full);
        assert!(result.ok(), "human: orbweave {} failed with {:?}: {} {}", args.join(" "), result.status, result.stdout, result.stderr);
        let line = result.stdout.lines().rev().find(|line| line.trim_start().starts_with('{')).unwrap_or_default().to_owned();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("not JSON ({error}): {:?}", result.stdout))
    }

    pub fn http(&self) -> SocketAddr {
        let url = self.endpoint().and_then(|endpoint| endpoint.http).expect("endpoint.json has an http URL");
        url.trim_start_matches("http://").parse().expect("http address")
    }

    pub fn token(&self) -> String {
        std::fs::read_to_string(self.run_dir().token_file()).expect("run/token").trim().to_owned()
    }

    pub fn mcp(&self, args: &[&str]) -> McpProcess {
        McpProcess::spawn(self.command().arg("mcp").args(args).arg("--no-launch"))
    }

    pub fn eventually<T>(&self, what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = probe() {
                return found;
            }
            assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct McpProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    pub seen: Vec<Value>,
}

impl McpProcess {
    fn spawn(command: &mut Command) -> McpProcess {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start orbweave mcp: {error}"));
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout");
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && sender.send(value).is_err()
                {
                    return;
                }
            }
        });
        McpProcess { child, stdin, lines, seen: Vec::new() }
    }

    pub fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{message}").expect("write");
        stdin.flush().expect("flush");
    }

    pub fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let started = Instant::now();
        loop {
            let left = WAIT.saturating_sub(started.elapsed());
            let message = self.lines.recv_timeout(left).unwrap_or_else(|_| panic!("no reply to {method}"));
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            self.seen.push(message);
        }
    }

    pub fn notify(&mut self, method: &str) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method }));
    }

    pub fn wait_notification(&mut self, method: &str) -> Value {
        if let Some(index) = self.seen.iter().position(|m| m["method"] == method) {
            return self.seen.remove(index);
        }
        let started = Instant::now();
        loop {
            let left = WAIT.saturating_sub(started.elapsed());
            let message = self.lines.recv_timeout(left).unwrap_or_else(|_| panic!("no {method} notification"));
            if message["method"] == method {
                return message;
            }
            self.seen.push(message);
        }
    }
}

impl Drop for McpProcess {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn names(tools: &Value) -> Vec<String> {
    tools.as_array().expect("tools").iter().filter_map(|tool| tool["name"].as_str()).map(str::to_owned).collect()
}

pub fn modern_meta(name: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": name, "version": "1" },
    })
}

pub fn send(addr: SocketAddr, request: &ClientRequest) -> ClientResponse {
    let mut client = HttpClient::connect_timeout(addr, Duration::from_secs(5)).expect("connect");
    client.set_read_timeout(Some(WAIT)).expect("timeout");
    let response = client.send(request).expect("response");
    client.close();
    response
}

pub fn conforms(id: &str, value: &Value) {
    let catalogue = Catalogue::load();
    let spec = catalogue.registry.get(id).unwrap_or_else(|| panic!("no command {id}"));
    if let Err(error) = orbweave_registry::validate(&spec.output, value.clone()) {
        panic!("{id} output does not match its schema: {}: {value}", error.segments().join("; "));
    }
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port()
}

pub struct Pages {
    server: Server,
}

fn html(title: &str, body: &str) -> Response {
    let page = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>");
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.into_bytes())
}

impl Pages {
    pub fn start() -> Pages {
        let router = Router::new()
            .get("/login", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html(
                    "Sign in",
                    "<h1>Sign in</h1><script>setTimeout(function () { location.href = '/dashboard'; }, 2500);</script>",
                ))
            })
            .get("/dashboard", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Dashboard", "<h1>Dashboard</h1>")))
            .get("/page/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or("page").to_owned();
                ex.respond(html(&name, &format!("<h1>{name}</h1>")))
            });
        let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("fixture server");
        Pages { server }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

pub fn temp_file(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).expect("write file");
    path
}
