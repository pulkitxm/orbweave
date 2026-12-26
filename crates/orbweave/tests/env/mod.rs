#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

use crate::support::{READY_WAIT, Run, TempDir, command};

static LAUNCHES: Mutex<()> = Mutex::new(());

pub struct Fixture {
    server: Server,
    pub status_hits: Arc<AtomicU32>,
    pub blocked_hits: Arc<AtomicU32>,
    pub locked_hits: Arc<AtomicU32>,
    media: Arc<Mutex<(&'static str, Vec<u8>)>>,
}

fn html(title: &str, body: &str) -> Response {
    let page = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>");
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.into_bytes())
}

fn json_response(value: Value) -> Response {
    Response::new(200).header("Content-Type", "application/json").body(value.to_string().into_bytes())
}

const APP: &str = r#"<h1>Env fixture</h1>
<p id="probe">waiting</p>
<p id="flags">no flags</p>
<p id="out"></p>
<button id="load" onclick="loadFlags()">Load flags</button>
<a id="report" href="/download/report.csv">Report</a>
<a id="tool" href="/download/tool.zip">Tool</a>
<form id="signup" onsubmit="event.preventDefault(); document.getElementById('out').textContent = 'signed up ' + document.getElementById('email').value + ' ' + document.getElementById('plan').value + ' ' + document.getElementById('terms').checked;">
  <label for="email">Email</label><input id="email" name="email" type="email">
  <label for="password">Password</label><input id="password" name="password" type="password">
  <label for="plan">Plan</label><select id="plan" name="plan"><option value="free">Free</option><option value="pro">Pro</option></select>
  <label><input id="terms" type="checkbox"> Accept terms</label>
  <button type="submit">Sign up</button>
</form>
<script>
function loadFlags() {
  fetch("/api/flags").then((r) => r.json()).then((j) => { document.getElementById("flags").textContent = "beta " + j.beta; }, (e) => { document.getElementById("flags").textContent = "flags failed"; });
}
function probe() {
  const motion = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  document.getElementById("probe").textContent = [navigator.language, Intl.DateTimeFormat().resolvedOptions().timeZone, motion ? "reduce" : "motion", dark ? "dark" : "light", navigator.onLine ? "online" : "offline"].join(" | ");
}
setInterval(probe, 200);
probe();
localStorage.setItem("seed", "1");
fetch("/api/items/1").then((r) => r.json());
fetch("/api/items/2").then((r) => r.json());
const xhr = new XMLHttpRequest();
xhr.open("GET", "/api/users/42?expand=teams");
xhr.send();
</script>"#;

const IDB: &str = r#"<h1>IndexedDB</h1><script>
const open = indexedDB.open("app", 1);
open.onupgradeneeded = () => { open.result.createObjectStore("items", { keyPath: "id" }); };
open.onsuccess = () => {
  const tx = open.result.transaction("items", "readwrite");
  const store = tx.objectStore("items");
  for (const id of [1, 2, 3]) store.put({ id, name: "row " + id });
  tx.oncomplete = () => { document.title = "idb ready"; };
};
</script>"#;

const BLOCKED: &str = r#"<h1>Blocked</h1><script>
setTimeout(() => { const s = document.createElement("script"); s.src = "/blocked.js"; document.body.appendChild(s); }, 1500);
</script>"#;

const PLAYER: &str = r#"<h1>Player</h1><p id="out">loading</p><script>
async function measure() {
  const blob = await (await fetch("/media")).blob();
  const source = URL.createObjectURL(blob);
  const still = blob.type.startsWith("image/");
  const media = document.createElement(still ? "img" : "video");
  media.muted = true;
  media.preload = "auto";
  const shown = new Promise((resolve, reject) => {
    media.addEventListener(still ? "load" : "loadeddata", resolve);
    media.addEventListener("error", () => reject(new Error(media.error ? media.error.message : "not an image")));
  });
  media.src = source;
  document.body.appendChild(media);
  await shown;
  const width = media.videoWidth || media.naturalWidth, height = media.videoHeight || media.naturalHeight;
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d");
  context.drawImage(media, 0, 0);
  const corner = Array.from(context.getImageData(2, 2, 1, 1).data);
  return { width, height, durationMs: still ? 0 : Math.round(media.duration * 1000), corner };
}
measure().then((result) => JSON.stringify(result), (error) => "decode failed: " + error.message).then((text) => { document.getElementById("out").textContent = "played " + text; });
</script>"#;

impl Fixture {
    pub fn start() -> Fixture {
        let status_hits = Arc::new(AtomicU32::new(0));
        let blocked_hits = Arc::new(AtomicU32::new(0));
        let locked_hits = Arc::new(AtomicU32::new(0));
        let status = status_hits.clone();
        let blocked = blocked_hits.clone();
        let locked = locked_hits.clone();
        let media = Arc::new(Mutex::new(("", Vec::new())));
        let served = media.clone();
        let router = Router::new()
            .get("/player", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Player", PLAYER)))
            .get("/media", move |_req: Request, ex: &mut Exchange<'_>| {
                let (mime, bytes) = served.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                ex.respond(Response::new(200).header("Content-Type", mime).body(bytes))
            })
            .get("/locked", move |_req: Request, ex: &mut Exchange<'_>| {
                locked.fetch_add(1, Ordering::SeqCst);
                ex.respond(html("Locked", "<h1>Locked</h1><script>fetch('/api/items/9');</script>"))
            })
            .get("/", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Env home", "<h1>Env home</h1>")))
            .get("/app", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Env app", APP)))
            .get("/idb", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("idb loading", IDB)))
            .get("/blocked", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Blocked", BLOCKED)))
            .get("/blocked.js", move |_req: Request, ex: &mut Exchange<'_>| {
                blocked.fetch_add(1, Ordering::SeqCst);
                ex.respond(Response::new(200).header("Content-Type", "text/javascript").body(b"document.title = 'loaded';".to_vec()))
            })
            .get("/status", move |_req: Request, ex: &mut Exchange<'_>| {
                let hit = status.fetch_add(1, Ordering::SeqCst);
                let text = if hit == 0 { "Building" } else { "Deployed" };
                ex.respond(html("Status", &format!("<div id=\"status\">{text}</div>")))
            })
            .get("/cookie", |_req: Request, ex: &mut Exchange<'_>| {
                let page = "<!doctype html><html><head><title>Cookies</title></head><body><h1>Cookies</h1></body></html>";
                ex.respond(
                    Response::new(200)
                        .header("Content-Type", "text/html")
                        .header("Set-Cookie", "sid=abc123; Path=/; HttpOnly")
                        .body(page.as_bytes().to_vec()),
                )
            })
            .get("/api/items/{id}", |req: Request, ex: &mut Exchange<'_>| {
                let id: u64 = req.param("id").and_then(|id| id.parse().ok()).unwrap_or(0);
                ex.respond(json_response(json!({ "id": id, "name": format!("Item {id}"), "tags": ["a", "b"] })))
            })
            .get("/api/users/{id}", |req: Request, ex: &mut Exchange<'_>| {
                let id = req.param("id").unwrap_or("0").to_owned();
                ex.respond(json_response(json!({ "user": { "id": id, "teams": [] } })))
            })
            .get("/api/flags", |_req: Request, ex: &mut Exchange<'_>| ex.respond(json_response(json!({ "beta": false }))))
            .get("/download/report.csv", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(
                    Response::new(200)
                        .header("Content-Type", "text/csv")
                        .header("Content-Disposition", "attachment; filename=\"report.csv\"")
                        .body(b"name,amount\nalpha,1\nbeta,2\n".to_vec()),
                )
            })
            .get("/download/tool.zip", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(
                    Response::new(200)
                        .header("Content-Type", "application/zip")
                        .header("Content-Disposition", "attachment; filename=\"tool.zip\"")
                        .body(b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec()),
                )
            });
        let server = match Server::bind("127.0.0.1:0", ServerConfig::default(), router) {
            Ok(server) => server,
            Err(error) => panic!("the env fixture server did not start: {error}"),
        };
        Fixture { server, status_hits, blocked_hits, locked_hits, media }
    }

    pub fn play(&self, env: &Env, mime: &'static str, bytes: Vec<u8>) -> Value {
        *self.media.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (mime, bytes);
        let tab = env.open(&self.url("/player"));
        let text = env.page_text_until(&tab, "#out", "played ");
        env.json(&["tab", "close", &tab]);
        serde_json::from_str(text.trim_start_matches("played ")).unwrap_or_else(|_| panic!("{mime}: {text}"))
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

pub struct Env {
    child: Option<Child>,
    data: TempDir,
    downloads: TempDir,
    _guard: MutexGuard<'static, ()>,
}

impl Env {
    pub fn launch() -> Env {
        Env::launch_with(&[])
    }

    pub fn launch_with(args: &[&str]) -> Env {
        Env::launch_seeded(None, args)
    }

    pub fn launch_seeded(state: Option<&orbweave_core::State>, args: &[&str]) -> Env {
        let guard = LAUNCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let data = TempDir::new("env");
        let downloads = TempDir::new("env-downloads");
        let settings = json!({ "agents": { "confirm_sensitive": false } });
        if let Err(error) = std::fs::write(data.path().join("settings.json"), settings.to_string()) {
            panic!("cannot seed settings: {error}");
        }
        if let Some(state) = state
            && let Err(error) = orbweave_core::store::Store::new(data.path()).save_state(state)
        {
            panic!("cannot seed state: {error}");
        }
        let child = command(data.path())
            .env("ORBWEAVE_DOWNLOADS_DIR", downloads.path())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn();
        let child = match child {
            Ok(child) => child,
            Err(error) => panic!("cannot start the browser: {error}"),
        };
        let mut env = Env { child: Some(child), data, downloads, _guard: guard };
        env.wait_ready();
        env
    }

    pub fn data_dir(&self) -> &Path {
        self.data.path()
    }

    pub fn downloads_dir(&self) -> &Path {
        self.downloads.path()
    }

    pub fn agent_folder(&self) -> PathBuf {
        self.downloads.path().join("orbweave").join("cli")
    }

    fn wait_ready(&mut self) {
        let started = Instant::now();
        let run = RunDir::new(self.data.path().join("run"));
        while run.live_endpoint().ok().flatten().is_none() {
            if let Some(child) = self.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                panic!("the browser exited before it was ready: {status}");
            }
            if started.elapsed() > READY_WAIT {
                panic!("the browser did not become ready within {READY_WAIT:?}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn cli(&self, args: &[&str]) -> Run {
        let output = command(self.data.path())
            .env("ORBWEAVE_DOWNLOADS_DIR", self.downloads.path())
            .args(args)
            .arg("--no-launch")
            .stdin(Stdio::null())
            .output();
        match output {
            Ok(output) => Run {
                status: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => panic!("cannot run the cli: {error}"),
        }
    }

    pub fn json(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let run = self.cli(&full);
        assert!(run.ok(), "orbweave {} failed with {:?}: {} {}", args.join(" "), run.status, run.stdout, run.stderr);
        run.json()
    }

    pub fn fails(&self, args: &[&str]) -> Run {
        let run = self.cli(args);
        assert!(!run.ok(), "orbweave {} should fail: {}", args.join(" "), run.stdout);
        run
    }

    pub fn open(&self, url: &str) -> String {
        let opened = self.json(&["tab", "open", url]);
        opened["tab"].as_str().map(str::to_owned).unwrap_or_else(|| panic!("tab open gave {opened}"))
    }

    pub fn until(&self, what: &str, timeout: Duration, mut check: impl FnMut() -> Option<Value>) -> Value {
        let started = Instant::now();
        loop {
            if let Some(value) = check() {
                return value;
            }
            if started.elapsed() > timeout {
                panic!("timed out waiting for {what}");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    pub fn page_text(&self, tab: &str, selector: &str) -> String {
        let created = self.json(&["watch", "create", "--tab", tab, "--selector", selector, "--mode", "live"]);
        let id = created["watcher"].as_str().unwrap_or_default().to_owned();
        let value = self.until(&format!("text of {selector}"), Duration::from_secs(15), || {
            let listed = self.json(&["watch", "list", "--id", &id]);
            listed["watchers"][0]["lastValue"].as_str().map(|text| json!(text))
        });
        let _ = self.cli(&["watch", "delete", &id]);
        value.as_str().unwrap_or_default().to_owned()
    }

    pub fn page_text_until(&self, tab: &str, selector: &str, wanted: &str) -> String {
        let started = Instant::now();
        loop {
            let text = self.page_text(tab, selector);
            if text.contains(wanted) {
                return text;
            }
            if started.elapsed() > Duration::from_secs(20) {
                panic!("{selector} never contained {wanted:?}; last {text:?}");
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    pub fn mcp(&self, args: &[&str], requests: &[Value]) -> Vec<Value> {
        use std::io::{BufRead, BufReader, Write};
        let child = command(self.data.path())
            .env("ORBWEAVE_DOWNLOADS_DIR", self.downloads.path())
            .arg("mcp")
            .args(args)
            .arg("--no-launch")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) => panic!("cannot start orbweave mcp: {error}"),
        };
        let mut stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let mut lines = BufReader::new(stdout).lines();
        let mut replies = Vec::new();
        for request in requests {
            writeln!(stdin, "{request}").expect("write request");
            stdin.flush().expect("flush request");
            if request.get("id").is_none() {
                continue;
            }
            loop {
                let line = lines.next().expect("a reply line").expect("read reply");
                let Ok(reply) = serde_json::from_str::<Value>(&line) else { continue };
                if reply.get("id") == request.get("id") {
                    replies.push(reply);
                    break;
                }
            }
        }
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        replies
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn quarantined(path: &str) -> bool {
    if cfg!(windows) {
        std::fs::read_to_string(format!("{path}:Zone.Identifier")).is_ok_and(|zone| zone.contains("ZoneId=3"))
    } else {
        std::process::Command::new("xattr").args(["-p", "com.apple.quarantine", path]).output().is_ok_and(|output| output.status.success())
    }
}
