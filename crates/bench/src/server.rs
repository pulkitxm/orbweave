use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Beacon {
    pub t_ns: u64,
    pub wall_us: u64,
    pub body: Value,
}

impl Beacon {
    pub fn kind(&self) -> &str {
        self.body.get("kind").and_then(Value::as_str).unwrap_or("")
    }

    pub fn run(&self) -> Option<String> {
        query_param(self.body.get("query").and_then(Value::as_str).unwrap_or(""), "run")
    }

    pub fn index(&self) -> Option<usize> {
        query_param(self.body.get("query").and_then(Value::as_str)?, "i")?.parse().ok()
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.body.get(key).and_then(Value::as_f64)
    }

    pub fn page_paint_wall_ms(&self) -> Option<f64> {
        Some(self.number("origin")? + self.number("fcp")?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub t_ns: u64,
    pub query: String,
}

#[derive(Default)]
struct State {
    beacons: Vec<Beacon>,
    requests: Vec<PageRequest>,
    chains: HashMap<String, Vec<String>>,
    ignored: Vec<String>,
}

impl State {
    fn ignores(&self, run: Option<String>) -> bool {
        run.is_some_and(|run| self.ignored.contains(&run))
    }

    fn next(&self, beacon: &Beacon) -> Option<Value> {
        let chain = self.chains.get(&beacon.run()?)?;
        let index = beacon.index()?;
        let url = chain.get(index)?;
        let after_ms = if index == 0 { FIRST_STEP_MS } else { STEP_MS };
        Some(json!({ "next": url, "after_ms": after_ms }))
    }
}

pub const HOST: &str = "127.0.0.1";
pub const FIRST_STEP_MS: u64 = 2000;
pub const STEP_MS: u64 = 500;

type Shared = Arc<(Mutex<State>, Condvar)>;

pub struct Server {
    pub port: u16,
    state: Shared,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub content_length: usize,
}

pub fn parse_head(lines: &[String]) -> Option<Request> {
    let mut parts = lines.first()?.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let content_length = lines
        .iter()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0);
    Some(Request { method, path: path.to_owned(), query: query.to_owned(), content_length })
}

pub fn query_param(query: &str, name: &str) -> Option<String> {
    query
        .trim_start_matches('?')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, v)| v.to_owned())
}

pub fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let relative = Path::new(path.trim_start_matches('/'));
    if relative.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let file = if path.ends_with('/') || path.is_empty() { root.join(relative).join("index.html") } else { root.join(relative) };
    file.is_file().then_some(file)
}

pub fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle(mut stream: TcpStream, root: &Path, state: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    answer(&mut stream, root, state);
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = std::io::copy(&mut stream.take(1 << 20), &mut std::io::sink());
}

fn answer(stream: &mut TcpStream, root: &Path, state: &Shared) {
    let Ok(clone) = stream.try_clone() else { return };
    let mut reader = BufReader::new(clone);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = line.trim_end().to_owned();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let Some(request) = parse_head(&lines) else { return };
    if request.method == "POST" && request.path == "/beacon" {
        let mut body = vec![0u8; request.content_length.min(1 << 20)];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let t_ns = orbweave_sys::clock::monotonic_ns();
        let wall_us = orbweave_sys::clock::now_us();
        let mut next = None;
        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
            let beacon = Beacon { t_ns, wall_us, body: value };
            let (lock, ready) = &**state;
            if let Ok(mut state) = lock.lock() {
                next = (beacon.kind() == "load").then(|| state.next(&beacon)).flatten();
                if !state.ignores(beacon.run()) {
                    state.beacons.push(beacon);
                    ready.notify_all();
                }
            }
        }
        match next {
            Some(step) => respond(stream, "200 OK", "application/json", step.to_string().as_bytes()),
            None => respond(stream, "204 No Content", "text/plain", b""),
        }
        return;
    }
    if request.path.ends_with(".html")
        && let Ok(mut state) = state.0.lock()
        && !state.ignores(query_param(&request.query, "run"))
    {
        state.requests.push(PageRequest { t_ns: orbweave_sys::clock::monotonic_ns(), query: request.query.clone() });
    }
    match resolve(root, &request.path).and_then(|file| std::fs::read(&file).ok().map(|bytes| (file, bytes))) {
        Some((file, bytes)) => respond(stream, "200 OK", mime(&file), &bytes),
        None => respond(stream, "404 Not Found", "text/plain", b"not found"),
    }
}

impl Server {
    pub fn start(root: PathBuf) -> std::io::Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let state = Shared::default();
        let shared = state.clone();
        std::thread::Builder::new().name("corpus-server".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let (root, shared) = (root.clone(), shared.clone());
                let _ = std::thread::Builder::new().name("corpus-conn".into()).spawn(move || handle(stream, &root, &shared));
            }
        })?;
        Ok(Server { port, state })
    }

    pub fn url(&self, path: &str, run: &str, index: usize) -> String {
        self.url_at(HOST, path, run, index)
    }

    pub fn url_at(&self, host: &str, path: &str, run: &str, index: usize) -> String {
        format!("http://{host}:{}/{}?run={run}&i={index}", self.port, path.trim_start_matches('/'))
    }

    pub fn chain(&self, run: &str, urls: Vec<String>) {
        if let Ok(mut state) = self.state.0.lock() {
            state.chains.insert(run.to_owned(), urls);
        }
    }

    pub fn ignore(&self, run: &str) {
        if let Ok(mut state) = self.state.0.lock() {
            state.ignored.push(run.to_owned());
        }
    }

    pub fn take(&self, run: &str, kind: &str, timeout: Duration) -> Option<Beacon> {
        let deadline = Instant::now() + timeout;
        let (lock, ready) = &*self.state;
        let mut state = lock.lock().ok()?;
        loop {
            if let Some(at) = state.beacons.iter().position(|b| b.kind() == kind && b.run().as_deref() == Some(run)) {
                return Some(state.beacons.remove(at));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            state = ready.wait_timeout(state, left).ok()?.0;
        }
    }

    pub fn requested_at(&self, run: &str, index: usize) -> Option<u64> {
        let state = self.state.0.lock().ok()?;
        let wanted = |r: &&PageRequest| {
            query_param(&r.query, "run").as_deref() == Some(run) && query_param(&r.query, "i") == Some(index.to_string())
        };
        state.requests.iter().find(wanted).map(|r| r.t_ns)
    }

    pub fn requests(&self, run: &str) -> usize {
        self.state
            .0
            .lock()
            .map_or(0, |state| state.requests.iter().filter(|r| query_param(&r.query, "run").as_deref() == Some(run)).count())
    }

    pub fn wait_page(&self, run: &str, index: usize, kind: &str, timeout: Duration, alive: impl Fn() -> bool) -> Option<Beacon> {
        self.wait(run, kind, |b| b.index() == Some(index), 1, timeout, alive).into_iter().next()
    }

    pub fn wait_pages(&self, run: &str, kind: &str, count: usize, timeout: Duration, alive: impl Fn() -> bool) -> Vec<Beacon> {
        self.wait(run, kind, |_| true, count, timeout, alive)
    }

    fn wait(
        &self,
        run: &str,
        kind: &str,
        wanted: impl Fn(&Beacon) -> bool,
        count: usize,
        timeout: Duration,
        alive: impl Fn() -> bool,
    ) -> Vec<Beacon> {
        const CHECK: Duration = Duration::from_millis(500);
        let deadline = Instant::now() + timeout;
        let (lock, ready) = &*self.state;
        let Ok(mut state) = lock.lock() else { return Vec::new() };
        loop {
            let mut pages = BTreeMap::new();
            for beacon in state.beacons.iter().filter(|b| b.kind() == kind && b.run().as_deref() == Some(run) && wanted(b)) {
                pages.entry(beacon.index()).or_insert_with(|| beacon.clone());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if pages.len() >= count || left.is_zero() || !alive() {
                return pages.into_values().collect();
            }
            match ready.wait_timeout(state, left.min(CHECK)) {
                Ok((guard, _)) => state = guard,
                Err(_) => return Vec::new(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_heads_are_parsed() {
        let lines = vec!["POST /beacon?x=1 HTTP/1.1".to_string(), "Host: 127.0.0.1".into(), "content-length: 42".into()];
        assert_eq!(
            parse_head(&lines),
            Some(Request { method: "POST".into(), path: "/beacon".into(), query: "x=1".into(), content_length: 42 })
        );
        assert_eq!(parse_head(&[]), None);
    }

    #[test]
    fn query_parameters_are_found() {
        assert_eq!(query_param("?run=r7&i=3", "run").as_deref(), Some("r7"));
        assert_eq!(query_param("run=r7&i=3", "i").as_deref(), Some("3"));
        assert_eq!(query_param("", "run"), None);
    }

    #[test]
    fn paths_cannot_escape_the_corpus() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus");
        assert!(resolve(&root, "/blank-ntp.html").is_some());
        assert!(resolve(&root, "/assets/site.css").is_some());
        assert!(resolve(&root, "/../Cargo.toml").is_none());
        assert!(resolve(&root, "/missing.html").is_none());
        assert_eq!(mime(Path::new("a/b.css")), "text/css; charset=utf-8");
    }

    #[test]
    fn beacons_report_their_run_and_paint_time() {
        let beacon = Beacon {
            t_ns: 1,
            wall_us: 2,
            body: serde_json::json!({"kind": "paint", "how": "fcp", "query": "?run=r1&i=0", "origin": 1000.5, "fcp": 20.0}),
        };
        assert_eq!(beacon.kind(), "paint");
        assert_eq!(beacon.run().as_deref(), Some("r1"));
        assert_eq!(beacon.index(), Some(0));
        assert_eq!(beacon.page_paint_wall_ms(), Some(1020.5));
    }

    fn exchange(server: &Server, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        reply
    }

    fn post(server: &Server, body: &str) -> String {
        exchange(server, &format!("POST /beacon HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}", body.len()))
    }

    #[test]
    fn the_server_serves_pages_and_collects_beacons() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus");
        let server = Server::start(root).unwrap();
        let page = exchange(&server, "GET /blank-ntp.html?run=t1&i=0 HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(page.starts_with("HTTP/1.1 200 OK"));
        assert!(page.contains("beacon.js"));
        assert!(server.requested_at("t1", 0).is_some());
        assert_eq!(server.requested_at("t1", 1), None);
        assert_eq!((server.requests("t1"), server.requests("t2")), (1, 0));
        assert!(post(&server, r#"{"kind":"load","query":"?run=t1&i=0"}"#).starts_with("HTTP/1.1 204"));
        post(&server, r#"{"kind":"load","query":"?run=t1&i=0"}"#);
        let long = Duration::from_secs(5);
        assert_eq!(server.wait_pages("t1", "load", 1, long, || true).len(), 1);
        assert!(server.wait_page("t1", 0, "load", long, || true).is_some());
        assert_eq!(server.wait_pages("t1", "load", 2, Duration::from_millis(10), || true).len(), 1);
        assert!(server.wait_pages("t2", "load", 1, long, || false).is_empty());
    }

    #[test]
    fn taken_beacons_are_gone_and_ignored_runs_leave_nothing() {
        let server = Server::start(PathBuf::from("/nonexistent")).unwrap();
        server.ignore("quiet");
        post(&server, r#"{"kind":"typed","query":"?run=quiet&i=0"}"#);
        post(&server, r#"{"kind":"typed","query":"?run=p1&i=0"}"#);
        let short = Duration::from_millis(10);
        assert!(server.take("p1", "typed", short).is_some());
        assert!(server.take("p1", "typed", short).is_none());
        assert!(server.take("quiet", "typed", short).is_none());
    }

    #[test]
    fn a_chain_sends_each_loaded_page_to_the_next_one() {
        let server = Server::start(PathBuf::from("/nonexistent")).unwrap();
        server.chain("c1", vec!["/one".into(), "/two".into()]);
        assert!(post(&server, r#"{"kind":"load","query":"?run=c1&i=0"}"#).ends_with(r#"{"after_ms":2000,"next":"/one"}"#));
        assert!(post(&server, r#"{"kind":"load","query":"?run=c1&i=1"}"#).ends_with(r#"{"after_ms":500,"next":"/two"}"#));
        assert!(post(&server, r#"{"kind":"load","query":"?run=c1&i=2"}"#).starts_with("HTTP/1.1 204"));
        assert!(post(&server, r#"{"kind":"paint","query":"?run=c1&i=0"}"#).starts_with("HTTP/1.1 204"));
    }
}
