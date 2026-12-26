#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::{EndpointInfo, RunDir};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

use crate::support::{self, TempDir};

pub const WAIT: Duration = Duration::from_secs(30);

static LAUNCHES: Mutex<()> = Mutex::new(());
static SLOW_RETURN_VISITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn html(title: &str, body: &str) -> Response {
    let page = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>");
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.into_bytes())
}

fn foreign(kind: &str) -> Response {
    let lines = |count: usize, height: usize| -> String {
        (1..=count).map(|n| format!("<p id=\"z{n}\" style=\"margin:0;height:{height}px\">zeile nummer {n}</p>")).collect()
    };
    let body = match kind {
        "repeats" => "<ul><li class=\"copy\">counted menue</li><li class=\"copy\">counted menue</li></ul><table><tr><td class=\"copy\">counted menue</td></tr></table><button class=\"copy\">counted   menue</button><p id=\"other\">counted absatz</p><a id=\"link\" href=\"/foreign/linked\">weiter</a>".to_owned(),
        "linked" => "<p class=\"copy\">counted menue</p><p id=\"fresh\">neue seite</p><a id=\"home\" href=\"/foreign/home\">startseite</a>".to_owned(),
        "home" => "<p id=\"home\">an english page</p><a id=\"back\" href=\"/foreign/linked\">back</a>".to_owned(),
        "spared" => "<p>3.14</p><p>12 kg</p><p>10:30 am</p><p>https://example.com/pfad</p><p>name@example.com</p><p>www.example.com</p><p>example.com</p><p>2026-01-02T10:00Z</p><p>3. Januar 2026</p><p>x</p><p>Hauptstr. 5, 10115 Berlin</p><address>Lange Gasse 7<br>10115 Berlin</address><ul><li>Deutsch</li><li>English</li><li>Fran\u{e7}ais</li></ul><div><a>Espa\u{f1}ol</a> | <a>Italiano (IT)</a></div><p><a hreflang=\"da\">Dansk</a></p><p class=\"sent\">im januar 2026</p><p class=\"sent\">zimmer 12</p><p class=\"sent\">deutsch</p><script>document.documentElement.lang = 'de';</script>".to_owned(),
        "long" => {
            let filler: String = (3..=6).map(|n| format!("Der satz mit der nummer {n} steht auch noch hier. ")).collect();
            format!(
                "<p id=\"long\">Der erste satz hat <a href=\"/page/one\">einen link</a> darin.\n Der zweite satz ist <b>sehr\n fett. Und</b> dann geht es am dritten satz weiter. {filler}<i>Ganz zum schluss</i> kommt das ende.</p><p id=\"after\">danach</p>"
            )
        }
        "live" => format!(
            "<p id=\"clock\">stand null</p><p id=\"stubborn\">bleibt so</p><p id=\"edited\">anfang</p><p id=\"part\">das <b>eine</b> wort</p><div id=\"feed\"></div>{}<script>window.fights = 0; const stubborn = document.getElementById('stubborn'); new MutationObserver(() => {{ if (stubborn.textContent !== 'bleibt so') {{ window.fights += 1; stubborn.textContent = 'bleibt so'; }} }}).observe(stubborn, {{ childList: true, characterData: true, subtree: true }}); let turn = 0; const timer = setInterval(() => {{ turn += 1; document.getElementById('clock').firstChild.data = 'stand ' + 'ab'.repeat(turn); if (turn === 25) {{ clearInterval(timer); document.getElementById('clock').textContent = 'uhr fertig'; }} }}, 40);</script>",
            lines(30, 20)
        ),
        "far" => format!("{}<script>window.order = []; new MutationObserver((records) => {{ for (const {{ target }} of records) window.order.push(Number(target.data.match(/\\d+/)[0])); }}).observe(document, {{ characterData: true, subtree: true }});</script>", lines(400, 50)),
        "many" => format!("<script>window.gaps = []; let last = performance.now(); const channel = new MessageChannel(); channel.port1.onmessage = () => {{ const now = performance.now(); if (now - last >= 2) window.gaps.push(now - last); last = now; channel.port2.postMessage(0); }}; channel.port2.postMessage(0);</script>{}", lines(5000, 20)),
        _ => String::new(),
    };
    html(kind, &body)
}

pub struct Pages {
    server: Server,
}

impl Pages {
    pub fn start() -> Pages {
        let router = Router::new()
            .get("/page/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or("page").to_owned();
                ex.respond(html(&name, &format!("<h1>{name}</h1><p>An orb weaver spins an orb web. The orb holds.</p>")))
            })
            .get("/article", |_req: Request, ex: &mut Exchange<'_>| {
                let sentence = "Orb weavers spin a fresh spiral every evening and recycle the old silk. ";
                let paragraph = format!("<p>{}</p>", sentence.repeat(5));
                let nav: String = (1..=20).map(|n| format!("<a href=\"/page/s{n}\">Section {n}</a> ")).collect();
                let body = format!(
                    "<nav>{nav}</nav><aside>{}</aside><article><h1>How orb webs work</h1>{p}{p}<h2>How the web holds</h2>{p}<aside><button>Share</button> Share this story with friends today</aside>{p}</article><footer>Copyright notice and many footer links for the whole site</footer>",
                    "Sponsored deal buy now. ".repeat(10),
                    p = paragraph
                );
                ex.respond(html("Spider journal", &body))
            })
            .get("/foreign", |_req: Request, ex: &mut Exchange<'_>| {
                let far: String = (1..=40).map(|n| format!("<p style=\"margin:80px 0\">zeile {n}</p>")).collect();
                let body = format!(
                    "<h1 id=\"title\">die spinne</h1><p id=\"mixed\">das <a href=\"/page/web\">rote <b>netz</b></a> haelt.</p><p id=\"jumbled\">jumbled <i>worte</i> hier</p><p id=\"frayed\">frayed (<i>eins</i>) und (<i>zwei</i>).</p><p id=\"kept\" translate=\"no\">orbweave</p><pre id=\"code\">let x = 1;</pre><p id=\"gone\" style=\"display:none\">versteckt</p><textarea id=\"field\">feld</textarea>{far}<p id=\"last\">ende</p>"
                );
                ex.respond(html("foreign", &body))
            })
            .get("/foreign/{kind}", |req: Request, ex: &mut Exchange<'_>| {
                let kind = req.param("kind").unwrap_or_default().to_owned();
                ex.respond(foreign(&kind))
            })
            .get("/form", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("form", "<input id=\"text\" value=\"set\"><input type=\"hidden\" id=\"hidden\"><input type=\"checkbox\" id=\"box\" checked><textarea id=\"area\">kept</textarea><select id=\"first\"><option>a</option><option>b</option></select><select id=\"preset\"><option>a</option><option selected>b</option></select><div id=\"editor\" contenteditable></div><iframe id=\"frame\" srcdoc=\"<input id='inner'>\"></iframe>"))
            })
            .get("/hop", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("hop", "<p>hop</p><script>if (performance.getEntriesByType('navigation')[0].type === 'navigate') { setTimeout(function () { location.href = '/page/landed'; }, 1500); }</script>"))
            })
            .get("/alert", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("alert", "<p>alert</p><script>setTimeout(function () { alert('hello from the fixture'); document.title = 'answered'; }, 100);</script>"))
            })
            .get("/early-alert", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("early", "<p>before</p><script>alert('hold on'); document.title = 'answered';</script><p>after</p>"))
            })
            .get("/confirm", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("confirm", "<button onclick=\"document.title = String(confirm('sure?'))\">Ask</button>"))
            })
            .get("/canvas", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("canvas", "<canvas id=\"c\" width=\"64\" height=\"32\"></canvas><script>const x = document.getElementById('c').getContext('2d'); x.fillStyle = '#3366cc'; x.fillRect(0, 0, 64, 32); x.fillStyle = '#ffcc00'; x.font = '16px sans-serif'; x.fillText('orb', 4, 20);</script>"))
            })
            .get("/shielded", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("shielded", "<div class=\"sponsor-box\">sponsored</div><script src=\"/ad-asset.js\"></script>"))
            })
            .get("/tagged", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("tagged", "<iframe id=\"frame\" src=\"/page/framed?utm_source=ad\"></iframe><a id=\"out\" href=\"/page/linked?id=1&amp;utm_source=mail#part\">Out</a>"))
            })
            .get("/redirect", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(302).header("Location", "/page/landed?id=1&utm_source=x"))
            })
            .get("/insists", |req: Request, ex: &mut Exchange<'_>| {
                let tagged = req.query_param("utm_source").is_some();
                ex.respond(if tagged { html("insists", "<p>tagged</p>") } else { Response::new(302).header("Location", "/insists?utm_source=x") })
            })
            .get("/scripted", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("scripted", "<p>scripted</p><script>if (!location.search) location.href = '/scripted?utm_source=x';</script>"))
            })
            .get("/ad-asset.js", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(200).header("Content-Type", "text/javascript").body(b"document.documentElement.dataset.ad = 'loaded';".to_vec()))
            })
            .get("/menu", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("menu", "<p style=\"font-size:24px\"><a href=\"/page/linked\">Read the docs</a></p>"))
            })
            .get("/popup", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("popup", "<p>popup</p><script>setTimeout(function () { window.open('/page/popped'); }, 50);</script>"))
            })
            .get("/slow-return", |_req: Request, ex: &mut Exchange<'_>| {
                if SLOW_RETURN_VISITS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
                    std::thread::sleep(Duration::from_millis(2500));
                }
                ex.respond(
                    html("slow return", "<p>slow return</p><script>addEventListener('unload', function () {});</script>")
                        .header("Cache-Control", "no-store"),
                )
            })
            .get("/busy", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html(
                    "busy",
                    "<p>busy</p><script>addEventListener('load', function () { setTimeout(function () { var end = Date.now() + 1500; while (Date.now() < end) {} }, 0); });</script>",
                ))
            })
            .get("/report.txt", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(
                    Response::new(200)
                        .header("Content-Type", "application/octet-stream")
                        .header("Content-Disposition", "attachment; filename=\"report.txt\"")
                        .body(b"synthetic report for the download test\n".to_vec()),
                )
            });
        let server = match Server::bind("127.0.0.1:0", ServerConfig::default(), router) {
            Ok(server) => server,
            Err(error) => panic!("the fixture server did not start: {error}"),
        };
        Pages { server }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

pub struct Session {
    child: Option<Child>,
    data: TempDir,
    home: TempDir,
    _guard: MutexGuard<'static, ()>,
}

impl Session {
    pub fn launch() -> Session {
        Session::launch_seeded(|_| {})
    }

    pub fn launch_seeded(seed: impl FnOnce(&Path)) -> Session {
        Session::launch_with(&[], seed)
    }

    pub fn launch_with(variables: &[(&str, &str)], seed: impl FnOnce(&Path)) -> Session {
        let guard = LAUNCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let data = TempDir::new("browse-data");
        let home = TempDir::new("browse-home");
        seed(data.path());
        let child = support::home(&mut support::command(data.path()), home.path())
            .envs(variables.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {}: {error}", support::BINARY));
        let mut session = Session { child: Some(child), data, home, _guard: guard };
        session.wait_ready();
        session
    }

    pub fn relaunch(&mut self) {
        self.relaunch_at(&[]);
    }

    pub fn relaunch_at(&mut self, words: &[&str]) {
        self.ok("app.quit", json!({}));
        assert!(self.exited(Duration::from_secs(20)), "app.quit did not end the process");
        let child = support::home(&mut support::command(self.data.path()), self.home.path())
            .args(words)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {}: {error}", support::BINARY));
        self.child = Some(child);
        self.wait_ready();
    }

    pub fn launch_again(&self, words: &[&str]) {
        let status = support::home(&mut support::command(self.data.path()), self.home.path())
            .args(words)
            .stdin(Stdio::null())
            .status()
            .unwrap_or_else(|error| panic!("cannot start {}: {error}", support::BINARY));
        assert!(status.success(), "{words:?} was not handed to the running browser");
    }

    fn run_dir(&self) -> RunDir {
        RunDir::new(self.data.path().join("run"))
    }

    fn endpoint(&self) -> Option<EndpointInfo> {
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
            assert!(started.elapsed() < support::READY_WAIT, "the browser did not become ready");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[cfg(target_os = "linux")]
    pub fn page_processes(&self) -> usize {
        let mut parents = std::collections::HashMap::new();
        let mut pages = Vec::new();
        for entry in std::fs::read_dir("/proc").expect("the process list").flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else { continue };
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
            let Some((name, rest)) = stat.rsplit_once(')') else { continue };
            let mut fields = rest.split_whitespace();
            if fields.next() == Some("Z") {
                continue;
            }
            parents.insert(pid, fields.next().and_then(|parent| parent.parse::<u32>().ok()).unwrap_or(0));
            if name.ends_with("(WebKitWebProces") {
                pages.push(pid);
            }
        }
        let browser = self.child.as_ref().expect("the browser is running").id();
        let ours = |pid: &u32| std::iter::successors(Some(*pid), |pid| parents.get(pid).copied()).any(|pid| pid == browser);
        pages.iter().filter(|pid| ours(pid)).count()
    }

    pub fn data_file(&self, name: &str) -> PathBuf {
        self.data.path().join(name)
    }

    pub fn home(&self) -> &Path {
        self.home.path()
    }

    pub fn scratch(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    pub fn call(&self, id: &str, args: Value) -> Result<Value, Value> {
        self.call_as(&json!({ "client": "cli", "human": true }), id, args)
    }

    pub fn agent(&self, id: &str, args: Value) -> Result<Value, Value> {
        self.call_as(&json!({ "client": "cli", "human": false, "agent": "helper" }), id, args)
    }

    fn call_as(&self, hello: &Value, id: &str, args: Value) -> Result<Value, Value> {
        let endpoint = self.endpoint().expect("the browser is running");
        let mut connection = Connection::open(&endpoint, hello).expect("connect to the browser");
        let reply =
            connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} failed to send: {error}"));
        match (reply.get("ok"), reply.get("error")) {
            (Some(ok), _) => Ok(ok.clone()),
            (None, Some(error)) => Err(error.clone()),
            _ => Err(reply),
        }
    }

    pub fn ok(&self, id: &str, args: Value) -> Value {
        match self.call(id, args.clone()) {
            Ok(value) => value,
            Err(error) => panic!("{id} {args} failed: {error}"),
        }
    }

    pub fn fails(&self, id: &str, args: Value) -> Value {
        match self.call(id, args.clone()) {
            Ok(value) => panic!("{id} {args} should fail but returned {value}"),
            Err(error) => error,
        }
    }

    pub fn open(&self, url: &str) -> String {
        let opened = self.ok("tab.open", json!({ "url": url, "background": false }));
        opened["tab"].as_str().expect("tab id").to_owned()
    }

    pub fn cli(&self, args: &[&str]) -> Value {
        let output = support::home(&mut support::command(self.data.path()), self.home.path())
            .args(args)
            .args(["--json", "--no-launch"])
            .stdin(Stdio::null())
            .output()
            .expect("run the cli");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "orbweave {} failed: {}", args.join(" "), String::from_utf8_lossy(&output.stderr));
        serde_json::from_str(stdout.trim()).unwrap_or_else(|error| panic!("not JSON ({error}): {stdout}"))
    }

    pub fn mcp(&self, args: &[&str], requests: &[Value]) -> Vec<Value> {
        let mut child = support::command(self.data.path())
            .arg("mcp")
            .args(args)
            .arg("--no-launch")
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

    pub fn exited(&mut self, limit: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if let Some(child) = self.child.as_mut()
                && let Ok(Some(_)) = child.try_wait()
            {
                self.child = None;
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[track_caller]
pub fn eventually<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[allow(dead_code)]
pub fn downloaded(session: &Session, name: &str) -> Value {
    let started = Instant::now();
    loop {
        let listed = session.ok("downloads.show", json!({}));
        let found = listed["downloads"].as_array().and_then(|list| list.iter().find(|item| item["name"] == json!(name)));
        match found {
            Some(item) if item["state"] == json!("done") => return item.clone(),
            Some(item) if item["state"] != json!("in_progress") => panic!("{name} did not download: {item}"),
            _ => assert!(started.elapsed() < WAIT, "timed out waiting for {name}: {listed}, tabs {:?}", user_tabs(session)),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn ids(value: &Value, list: &str, key: &str) -> Vec<String> {
    value[list].as_array().map(|items| items.iter().filter_map(|item| item[key].as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

pub fn user_tabs(session: &Session) -> Vec<Value> {
    session.ok("tabs.list", json!({ "scope": "user" }))["tabs"].as_array().cloned().unwrap_or_default()
}
