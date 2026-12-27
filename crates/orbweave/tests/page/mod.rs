#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use orbweave::commands::page::totp::Totp;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

use crate::support::{Run, Seat, TempDir, command, start};

pub const EMAIL: &str = "ada@example.com";
pub const PASSWORD: &str = "correct-horse-battery";
pub const TOTP_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

pub struct Pages {
    server: Server,
    pub inflight: Arc<AtomicUsize>,
    pub peak: Arc<AtomicUsize>,
    pub challenged: Arc<AtomicUsize>,
    pub signed: Arc<AtomicUsize>,
}

fn html(title: &str, body: &str) -> Response {
    let page = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>");
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.into_bytes())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const SLOW_ANSWER: Duration = Duration::from_millis(1500);

const LOGIN_FORM: &str = "<h1>Acme sign in</h1>{error}<form action=\"/session\" method=\"get\">\
<label>Email <input name=\"email\" type=\"email\" autocomplete=\"username\"></label>\
<label>Password <input name=\"password\" type=\"password\" autocomplete=\"current-password\"></label>\
<button type=\"submit\">Sign in</button></form>";

const OTP_FORM: &str = "<h1>Two-step verification</h1>{error}<form action=\"/verify\" method=\"get\">\
<label>Verification code <input name=\"code\" autocomplete=\"one-time-code\" inputmode=\"numeric\"></label>\
<button type=\"submit\">Verify</button></form>";

const SIGNUP: &str = "<h1>Create account</h1><form action=\"/signup/done\" method=\"get\">\
<label>Full name <input name=\"name\" autocomplete=\"name\" required></label>\
<label>Email <input name=\"email\" type=\"email\" autocomplete=\"email\" required></label>\
<label>Country <select name=\"country\"><option value=\"\">Choose</option><option value=\"in\">India</option><option value=\"fr\">France</option></select></label>\
<label><input type=\"checkbox\" name=\"terms\" required> Accept the terms</label>\
<button type=\"submit\">Create account</button></form>";

const CHECKOUT: &str = "<h1>Checkout</h1><form id=\"ship\" action=\"/done\" method=\"get\">\
<label>Full name <input name=\"name\" autocomplete=\"name\"></label>\
<label>Email <input name=\"email\" autocomplete=\"email\"></label>\
<label>Street <textarea name=\"street\" autocomplete=\"street-address\"></textarea></label>\
<label>City <input name=\"city\" autocomplete=\"address-level2\"></label>\
<label>Country <select name=\"country\" autocomplete=\"country\"><option value=\"\">Choose</option><option value=\"FR\">France</option><option value=\"GB\">United Kingdom</option></select></label>\
<input name=\"tel\" autocomplete=\"tel\" style=\"position:absolute;left:-9999px\">\
<button type=\"submit\">Continue</button></form>\
<form id=\"pay\" action=\"/done\" method=\"post\">\
<label>Name on card <input name=\"owner\" autocomplete=\"cc-name\"></label>\
<label>Card number <input name=\"number\" autocomplete=\"cc-number\"></label>\
<label>Month <select name=\"month\" autocomplete=\"cc-exp-month\"><option value=\"\">MM</option><option>07</option><option>08</option></select></label>\
<label>Expiry <input name=\"expiry\" autocomplete=\"cc-exp\" placeholder=\"MM/YY\"></label>\
<label>Security code <input name=\"code\" autocomplete=\"cc-csc\"></label>\
<button type=\"submit\">Pay</button></form>";

const DYNAMIC: &str = "<h1>Dynamic</h1>\
<button id=\"more\" onclick=\"setTimeout(function () { var li = document.createElement('li'); li.textContent = 'Loaded item ' + (document.querySelectorAll('#items li').length + 1); document.getElementById('items').appendChild(li); }, 400)\">Load more</button>\
<ul id=\"items\"><li>Loaded item 1</li><li>Loaded item 2</li></ul>\
<label>Search <input id=\"q\" onkeydown=\"if (event.key === 'Enter') document.getElementById('out').textContent = 'searched ' + this.value\"></label>\
<label>Size <select id=\"size\" onchange=\"document.getElementById('out').textContent = 'size ' + this.value\"><option>S</option><option>M</option><option>L</option></select></label>\
<label><input type=\"checkbox\" id=\"news\" onchange=\"document.getElementById('out').textContent = 'news ' + this.checked\"> Newsletter</label>\
<button id=\"trust\" onclick=\"document.getElementById('out').textContent = 'trusted ' + event.isTrusted\">Trusted check</button>\
<p id=\"out\">idle</p><div id=\"spinner\">Loading</div>\
<script>setTimeout(function () { document.getElementById('spinner').hidden = true; var p = document.createElement('p'); p.textContent = 'Ready now'; document.body.appendChild(p); }, 700);</script>";

const DIALOGS: &str = "<h1>Dialogs</h1>\
<button onclick=\"document.getElementById('out').textContent = confirm('Delete 3 items?') ? 'confirmed' : 'cancelled'\">Delete</button>\
<button onclick=\"document.getElementById('out').textContent = 'name ' + prompt('Your name?', 'guest')\">Rename</button>\
<button onclick=\"alert('Saved'); document.getElementById('out').textContent = 'alerted'\">Save</button>\
<p id=\"out\">none</p>";

const UPLOAD: &str = "<h1>Upload</h1>\
<label>Attachment <input type=\"file\" id=\"file\" multiple onchange=\"document.getElementById('out').textContent = Array.from(this.files).map(function (f) { return f.name + ':' + f.size; }).join(',')\"></label>\
<p id=\"out\">no files</p>";

const FRAMES: &str = "<h1>Frames</h1><p>Outer text</p><iframe src=\"/inner\" title=\"Inner\"></iframe>";

const CONSOLE: &str = "<h1>Console</h1><script>console.error('boom happened'); console.log('hello there'); setTimeout(function () { throw new Error('kaboom'); }, 50);</script>";

fn list_page() -> String {
    let items: String = (1..=5)
        .map(|n| format!("<li class=\"result\"><a href=\"/item/{n}\">Result {n}</a> <span class=\"price\">${n}</span></li>"))
        .collect();
    format!("<h1>Results</h1><ul>{items}</ul>")
}

fn code_ok(code: &str) -> bool {
    let totp = Totp::parse(TOTP_SECRET).expect("secret");
    let now = orbweave_sys::now_secs() as u64;
    [now.saturating_sub(30), now, now + 30].iter().any(|at| totp.code_at(*at) == code)
}

impl Pages {
    pub fn start() -> Pages {
        let inflight = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let challenged = Arc::new(AtomicUsize::new(0));
        let signed = Arc::new(AtomicUsize::new(0));
        let (busy, top, asked, carried) = (Arc::clone(&inflight), Arc::clone(&peak), Arc::clone(&challenged), Arc::clone(&signed));
        let router = Router::new()
            .get("/login", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Sign in", &LOGIN_FORM.replace("{error}", ""))))
            .get("/session", |req: Request, ex: &mut Exchange<'_>| {
                let ok = req.query_param("email").as_deref() == Some(EMAIL) && req.query_param("password").as_deref() == Some(PASSWORD);
                if ok {
                    std::thread::sleep(SLOW_ANSWER);
                    ex.respond(html("Verify", &OTP_FORM.replace("{error}", "")))
                } else {
                    ex.respond(html("Sign in", &LOGIN_FORM.replace("{error}", "<p role=\"alert\">Wrong email or password</p>")))
                }
            })
            .get("/verify", |req: Request, ex: &mut Exchange<'_>| {
                if req.query_param("code").is_some_and(|code| code_ok(&code)) {
                    ex.respond(html("Dashboard", "<h1>Welcome Ada</h1><nav><a href=\"/login\">Sign out</a></nav>"))
                } else {
                    ex.respond(html("Verify", &OTP_FORM.replace("{error}", "<p role=\"alert\">That code is not valid</p>")))
                }
            })
            .get("/staff", move |req: Request, ex: &mut Exchange<'_>| {
                let expected = format!("Basic {}", orbweave_sys::base64::encode(format!("{EMAIL}:{PASSWORD}").as_bytes()));
                carried.fetch_add(usize::from(req.header("authorization").is_some()), Ordering::SeqCst);
                if req.header("authorization") == Some(expected.as_str()) {
                    ex.respond(html("Staff", "<h1>Staff area</h1>"))
                } else {
                    asked.fetch_add(1, Ordering::SeqCst);
                    let page = "<!doctype html><title>Locked</title><h1>Locked out</h1>";
                    ex.respond(
                        Response::new(401)
                            .header("WWW-Authenticate", "Basic realm=\"Staff\"")
                            .header("Content-Type", "text/html; charset=utf-8")
                            .body(page.as_bytes().to_vec()),
                    )
                }
            })
            .get("/headers", |req: Request, ex: &mut Exchange<'_>| {
                let trace = escape(req.header("x-trace").unwrap_or("none"));
                let referer = escape(req.header("referer").unwrap_or("none"));
                ex.respond(html("Headers", &format!("<p>trace {trace}</p><p>referer {referer}</p>")))
            })
            .get("/otp", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Verify", &OTP_FORM.replace("{error}", ""))))
            .get("/signup", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Sign up", SIGNUP)))
            .get("/signup/done", |req: Request, ex: &mut Exchange<'_>| {
                let get = |key: &str| escape(&req.query_param(key).unwrap_or_default());
                ex.respond(html(
                    "Done",
                    &format!("<h1>Thanks {}</h1><p>Country {} terms {}</p>", get("name"), get("country"), get("terms")),
                ))
            })
            .get("/checkout", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Checkout", CHECKOUT)))
            .get("/dynamic", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Dynamic", DYNAMIC)))
            .get("/dialogs", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Dialogs", DIALOGS)))
            .get("/upload", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Upload", UPLOAD)))
            .get("/frames", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Frames", FRAMES)))
            .get("/inner", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("Inner", "<button onclick=\"this.textContent = 'clicked inside'\">Inner button</button>"))
            })
            .get("/console", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Console", CONSOLE)))
            .get("/list", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("Results", &list_page())))
            .get("/item/{n}", move |req: Request, ex: &mut Exchange<'_>| {
                let now = busy.fetch_add(1, Ordering::SeqCst) + 1;
                top.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(400));
                busy.fetch_sub(1, Ordering::SeqCst);
                let n = req.param("n").unwrap_or("0").to_owned();
                ex.respond(html(&format!("Item {n}"), &format!("<h1>Item {n}</h1><p class=\"price\">${n}</p>")))
            });
        let server = match Server::bind("127.0.0.1:0", ServerConfig::default(), router) {
            Ok(server) => server,
            Err(error) => panic!("the page fixture server did not start: {error}"),
        };
        Pages { server, inflight, peak, challenged, signed }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }

    pub fn origin(&self) -> String {
        self.url("")
    }
}

pub struct App {
    child: Option<Child>,
    data: TempDir,
    pub files: TempDir,
    _seat: Seat,
}

pub fn default_settings() -> Value {
    json!({ "agents": { "confirm_sensitive": false } })
}

impl App {
    pub fn launch() -> App {
        App::launch_with(default_settings(), None)
    }

    pub fn launch_alone() -> App {
        App::launch_seated(Seat::take_all(), default_settings(), None, None, Duration::ZERO)
    }

    pub fn launch_late(settings: Value, vault: Value, late: Duration) -> App {
        App::launch_seated(Seat::take(), settings, Some(vault), None, late)
    }

    pub fn launch_with(settings: Value, vault: Option<Value>) -> App {
        App::launch_full(settings, vault, None)
    }

    pub fn launch_full(settings: Value, vault: Option<Value>, state: Option<Value>) -> App {
        App::launch_seated(Seat::take(), settings, vault, state, Duration::ZERO)
    }

    fn launch_seated(seat: Seat, settings: Value, vault: Option<Value>, state: Option<Value>, late: Duration) -> App {
        let data = TempDir::new("page");
        let files = TempDir::new("page-files");
        std::fs::write(data.path().join("settings.json"), settings.to_string()).expect("write settings");
        if let Some(state) = state {
            std::fs::write(data.path().join("state.json"), state.to_string()).expect("write state");
        }
        let mut launcher = command(data.path());
        launcher.env("ORBWEAVE_DOWNLOADS_DIR", files.path().join("downloads"));
        if let Some(vault) = vault {
            let path = files.path().join("vault.json");
            std::fs::write(&path, vault.to_string()).expect("write vault seed");
            launcher.env("ORBWEAVE_TEST_VAULT", &path).env("ORBWEAVE_TEST_VAULT_DELAY_MS", late.as_millis().to_string());
        }
        let child = start(&mut launcher, data.path());
        App { child: Some(child), data, files, _seat: seat }
    }

    pub fn ends(&mut self) {
        let child = self.child.as_mut().expect("the browser was started");
        let started = Instant::now();
        while child.try_wait().expect("the state of the browser").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "the browser did not quit");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.files.path().join(name)
    }

    pub fn cli(&self, args: &[&str]) -> Run {
        let output = command(self.data.path()).args(args).arg("--no-launch").stdin(Stdio::null()).output().expect("run orbweave");
        Run {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    pub fn json(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let run = self.cli(&full);
        assert!(run.ok(), "orbweave {} failed with {:?}: {}", args.join(" "), run.status, run.stderr);
        run.json()
    }

    pub fn text(&self, args: &[&str]) -> String {
        let run = self.cli(args);
        assert!(run.ok(), "orbweave {} failed with {:?}: {}", args.join(" "), run.status, run.stderr);
        run.stdout
    }

    pub fn open(&self, url: &str) -> String {
        let opened = self.json(&["tab", "open", url]);
        opened["tab"].as_str().expect("tab id").to_owned()
    }

    pub fn eval(&self, tab: &str, js: &str) -> Value {
        self.json(&["evaluate", js, "--tab", tab])["value"].clone()
    }

    pub fn reads(&self, args: &[&str], text: &str) {
        let started = Instant::now();
        loop {
            let found = self.json(args);
            if found.to_string().contains(text) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "{args:?} never held {text:?}: {found}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn wait_text(&self, tab: &str, text: &str) -> Value {
        self.json(&["wait", "for", "--text", text, "--tab", tab, "--timeout", "10000"])
    }

    pub fn mcp(&self, requests: &[Value]) -> Vec<Value> {
        let mut child = command(self.data.path())
            .args(["mcp", "--profile", "full", "--no-launch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start orbweave mcp");
        let mut stdin = child.stdin.take().expect("stdin");
        let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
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

    pub fn data_dir(&self) -> &Path {
        self.data.path()
    }
}

impl App {
    pub fn wait_for_the_end(&mut self) {
        let started = Instant::now();
        while self.child.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None))) {
            assert!(started.elapsed() < Duration::from_secs(20), "the browser did not end");
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn first_ref(found: &Value) -> String {
    found["matches"][0]["ref"].as_str().unwrap_or_else(|| panic!("no match in {found}")).to_owned()
}

pub fn initialize() -> Vec<Value> {
    vec![
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1" }
        }}),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    ]
}
