use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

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

    pub fn page_paint_wall_ms(&self) -> Option<f64> {
        let origin = self.body.get("origin").and_then(Value::as_f64)?;
        let fcp = self.body.get("fcp").and_then(Value::as_f64)?;
        Some(origin + fcp)
    }

    pub fn how(&self) -> &str {
        self.body.get("how").and_then(Value::as_str).unwrap_or("")
    }
}

type Shared = Arc<(Mutex<Vec<Beacon>>, Condvar)>;

pub struct Server {
    pub port: u16,
    beacons: Shared,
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

fn handle(mut stream: TcpStream, root: &Path, beacons: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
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
        let t_ns = orbweave_sys::time::monotonic_ns();
        let wall_us = orbweave_sys::time::now_us();
        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
            let (lock, ready) = &**beacons;
            if let Ok(mut list) = lock.lock() {
                list.push(Beacon { t_ns, wall_us, body: value });
                ready.notify_all();
            }
        }
        respond(&mut stream, "204 No Content", "text/plain", b"");
        return;
    }
    match resolve(root, &request.path).and_then(|file| std::fs::read(&file).ok().map(|bytes| (file, bytes))) {
        Some((file, bytes)) => respond(&mut stream, "200 OK", mime(&file), &bytes),
        None => respond(&mut stream, "404 Not Found", "text/plain", b"not found"),
    }
}

impl Server {
    pub fn start(root: PathBuf) -> std::io::Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let beacons: Shared = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let shared = beacons.clone();
        std::thread::Builder::new().name("corpus-server".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let (root, shared) = (root.clone(), shared.clone());
                let _ = std::thread::Builder::new().name("corpus-conn".into()).spawn(move || handle(stream, &root, &shared));
            }
        })?;
        Ok(Server { port, beacons })
    }

    pub fn url(&self, path: &str, run: &str, index: usize) -> String {
        format!("http://127.0.0.1:{}/{}?run={run}&i={index}", self.port, path.trim_start_matches('/'))
    }

    pub fn beacons(&self, run: &str) -> Vec<Beacon> {
        let (lock, _) = &*self.beacons;
        lock.lock().map(|list| list.iter().filter(|b| b.run().as_deref() == Some(run)).cloned().collect()).unwrap_or_default()
    }

    pub fn wait(&self, run: &str, kind: &str, count: usize, timeout: Duration) -> Vec<Beacon> {
        let deadline = Instant::now() + timeout;
        let (lock, ready) = &*self.beacons;
        let Ok(mut list) = lock.lock() else { return Vec::new() };
        loop {
            let matching: Vec<Beacon> = list.iter().filter(|b| b.kind() == kind && b.run().as_deref() == Some(run)).cloned().collect();
            let now = Instant::now();
            if matching.len() >= count || now >= deadline {
                return matching;
            }
            match ready.wait_timeout(list, deadline - now) {
                Ok((guard, _)) => list = guard,
                Err(_) => return matching,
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
        assert_eq!(beacon.page_paint_wall_ms(), Some(1020.5));
        assert_eq!(beacon.how(), "fcp");
    }

    #[test]
    fn the_server_serves_pages_and_collects_beacons() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus");
        let server = Server::start(root).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        stream.write_all(b"GET /blank-ntp.html HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).unwrap();
        assert!(page.starts_with("HTTP/1.1 200 OK"));
        assert!(page.contains("beacon.js"));
        let body = r#"{"kind":"load","query":"?run=t1&i=0"}"#;
        let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        write!(stream, "POST /beacon HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 204"));
        assert_eq!(server.wait("t1", "load", 1, Duration::from_secs(5)).len(), 1);
        assert!(server.wait("t2", "load", 1, Duration::from_millis(10)).is_empty());
    }
}
