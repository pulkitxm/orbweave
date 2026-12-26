#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::{EndpointInfo, RunDir};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::Value;

#[allow(unused_imports)]
pub use tty::person;

mod tty;

pub const BINARY: &str = env!("CARGO_BIN_EXE_orbweave");
pub const READY_WAIT: Duration = Duration::from_secs(60);

const AGENT_MARKERS: &[&str] =
    &["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CODEX_SANDBOX", "CODEX_THREAD_ID", "CURSOR_AGENT", "GEMINI_CLI", "ORBWEAVE_AGENT"];

static LAUNCHES: Mutex<()> = Mutex::new(());
static NEXT: AtomicU32 = AtomicU32::new(0);

pub struct Fixture {
    server: Server,
}

fn page(title: &str, body: &str) -> Response {
    let html = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>");
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes())
}

impl Fixture {
    pub fn start() -> Fixture {
        let router = Router::new()
            .get("/", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(page("Fixture home", "<h1>Fixture home</h1><a href=\"/page/next\">Next</a>"))
            })
            .get("/page/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or("page").to_owned();
                ex.respond(page(&name, &format!("<h1>{name}</h1>")))
            })
            .get("/term", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(page(
                    "Term fixture",
                    "<button id=\"b\" style=\"position:fixed;inset:0;width:100%;height:100%\" onclick=\"document.title='clicked';document.getElementById('i').focus()\">press</button><input id=\"i\" style=\"position:fixed;top:0;left:0;width:40px\" oninput=\"document.title='typed '+this.value\">",
                ))
            })
            .get("/form", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(page(
                    "Sign in",
                    "<form><label>Email <input name=\"email\" type=\"email\"></label><button>Sign in</button></form>",
                ))
            });
        let server = match Server::bind("127.0.0.1:0", ServerConfig::default(), router) {
            Ok(server) => server,
            Err(error) => panic!("the fixture server did not start: {error}"),
        };
        Fixture { server }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> TempDir {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("ow-{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        if let Err(error) = std::fs::create_dir_all(&path) {
            panic!("cannot create {}: {error}", path.display());
        }
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Run {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    fn from(output: Output) -> Run {
        Run {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    pub fn ok(&self) -> bool {
        self.status == Some(0)
    }

    pub fn json(&self) -> Value {
        match serde_json::from_str(self.stdout.trim()) {
            Ok(value) => value,
            Err(error) => panic!("stdout is not JSON ({error}): {:?}; stderr: {:?}", self.stdout, self.stderr),
        }
    }
}

pub struct Browser {
    child: Option<Child>,
    data: TempDir,
    _guard: MutexGuard<'static, ()>,
}

pub fn command(data_dir: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command
        .env("ORBWEAVE_DATA_DIR", data_dir)
        .env("ORBWEAVE_HIDDEN", "1")
        .env("ORBWEAVE_FILTER_DOWNLOADS", "off")
        .env("ORBWEAVE_WATCH_PID", std::process::id().to_string());
    for key in AGENT_MARKERS {
        command.env_remove(key);
    }
    command
}

pub fn home<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command.env("HOME", home);
    if cfg!(windows) {
        command.env("USERPROFILE", home).env("APPDATA", home.join("AppData").join("Roaming"));
    }
    command
}

pub fn kill(pid: u32) {
    if cfg!(windows) {
        let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).status();
    } else {
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
    }
}

impl Browser {
    pub fn launch() -> Browser {
        Browser::launch_with(&[])
    }

    pub fn launch_with(args: &[&str]) -> Browser {
        let guard = LAUNCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let data = TempDir::new("e2e");
        let child = command(data.path()).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn();
        let child = match child {
            Ok(child) => child,
            Err(error) => panic!("cannot start {BINARY}: {error}"),
        };
        let mut browser = Browser { child: Some(child), data, _guard: guard };
        browser.wait_ready();
        browser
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
            if started.elapsed() > READY_WAIT {
                panic!("the browser did not write endpoint.json within {READY_WAIT:?}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn cli(&self, args: &[&str]) -> Run {
        let output = command(self.data.path()).args(args).arg("--no-launch").stdin(Stdio::null()).output();
        match output {
            Ok(output) => Run::from(output),
            Err(error) => panic!("cannot run {BINARY}: {error}"),
        }
    }

    pub fn json(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let run = self.cli(&full);
        assert!(run.ok(), "orbweave {} failed with {:?}: {}", args.join(" "), run.status, run.stderr);
        run.json()
    }

    pub fn mcp(&self, args: &[&str], requests: &[Value]) -> Vec<Value> {
        let child = command(self.data.path())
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

impl Drop for Browser {
    fn drop(&mut self) {
        self.stop();
    }
}
