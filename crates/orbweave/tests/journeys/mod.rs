#![allow(dead_code)]

use std::io::{BufRead, BufReader, Lines, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use orbweave::client::Connection;
use orbweave::commands::page::totp::Totp;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

use crate::page::{App, EMAIL, PASSWORD, TOTP_SECRET};
use crate::support::{Run, command};

const CITIES: &[&str] = &["Lisbon", "Lisburn", "Lima", "Lille", "Porto"];
const STOCK_PAGES: usize = 3;
const STOCK_ROWS: usize = 24;
static STARTING: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct Ledger {
    pub orders: Vec<Value>,
    pub uploads: Vec<(String, Vec<u8>)>,
    pub stock: Vec<u64>,
    pub clip: Vec<u8>,
}

pub struct Sites {
    server: Server,
    pub ledger: Arc<Mutex<Ledger>>,
}

fn html(status: u16, page: &str) -> Response {
    Response::new(status).header("Content-Type", "text/html; charset=utf-8").body(page.as_bytes().to_vec())
}

fn simple(title: &str, body: &str) -> Response {
    html(
        200,
        &format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>"),
    )
}

fn body(req: &Request) -> Value {
    req.body_text().and_then(|text| serde_json::from_str(text).ok()).unwrap_or(Value::Null)
}

fn cookie(req: &Request, wanted: &str) -> bool {
    req.header("cookie").is_some_and(|cookies| cookies.split("; ").any(|cookie| cookie == wanted))
}

fn code_ok(code: &str) -> bool {
    let totp = Totp::parse(TOTP_SECRET).expect("secret");
    let now = orbweave_sys::now_secs() as u64;
    [now.saturating_sub(30), now, now + 30].iter().any(|at| totp.code_at(*at) == code)
}

fn page(router: Router, path: &str, source: &'static str) -> Router {
    router.get(path, move |_req: Request, ex: &mut Exchange<'_>| ex.respond(html(200, source)))
}

fn shop(router: Router, ledger: &Arc<Mutex<Ledger>>) -> Router {
    let (placed, shown) = (Arc::clone(ledger), Arc::clone(ledger));
    let router = page(router, "/shop", include_str!("sites/shop.html"));
    let router = page(router, "/shop/cart", include_str!("sites/cart.html"));
    page(router, "/shop/checkout", include_str!("sites/checkout.html"))
        .post("/shop/orders", move |req: Request, ex: &mut Exchange<'_>| {
            std::thread::sleep(Duration::from_millis(600));
            let mut ledger = placed.lock().expect("ledger");
            ledger.orders.push(body(&req));
            ex.respond(Response::json(200, &json!({ "id": ledger.orders.len() })))
        })
        .get("/shop/orders/{id}", move |req: Request, ex: &mut Exchange<'_>| {
            let id = req.param("id").and_then(|id| id.parse::<usize>().ok()).unwrap_or(0);
            let order = shown.lock().expect("ledger").orders.get(id.wrapping_sub(1)).cloned().unwrap_or_default();
            let items: Vec<&str> =
                order["items"].as_array().map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let line = format!("{} by {} delivery", items.join(", "), order["delivery"].as_str().unwrap_or_default());
            ex.respond(simple("Order placed", &format!("<h1>Order {id} placed</h1><p>{line}</p>")))
        })
}

fn signin(router: Router) -> Router {
    page(router, "/signin", include_str!("sites/signin.html"))
        .post("/signin/password", |req: Request, ex: &mut Exchange<'_>| {
            std::thread::sleep(Duration::from_millis(400));
            let sent = body(&req);
            if sent["email"] != EMAIL || sent["password"] != PASSWORD {
                return ex.respond(Response::json(403, &json!({})));
            }
            ex.respond(Response::json(200, &json!({})).header("Set-Cookie", "harbor=password; Path=/signin; HttpOnly"))
        })
        .post("/signin/code", |req: Request, ex: &mut Exchange<'_>| {
            if !cookie(&req, "harbor=password") || !body(&req)["code"].as_str().is_some_and(code_ok) {
                return ex.respond(Response::json(403, &json!({})));
            }
            ex.respond(Response::json(200, &json!({})).header("Set-Cookie", "harbor=full; Path=/signin; HttpOnly"))
        })
        .get("/signin/home", |req: Request, ex: &mut Exchange<'_>| {
            if cookie(&req, "harbor=full") {
                ex.respond(simple("Harbor", "<h1>Your moorings</h1><p>Berth 14 is paid until June</p><a href=\"/signin\">Sign out</a>"))
            } else {
                ex.respond(simple("Harbor", "<h1>Please sign in</h1><a href=\"/signin\">Sign in</a>"))
            }
        })
}

fn table(router: Router, ledger: &Arc<Mutex<Ledger>>) -> Router {
    let (read, written) = (Arc::clone(ledger), Arc::clone(ledger));
    page(router, "/table", include_str!("sites/table.html"))
        .get("/table/rows", move |req: Request, ex: &mut Exchange<'_>| {
            std::thread::sleep(Duration::from_millis(300));
            let page = req.query_param("page").and_then(|page| page.parse::<usize>().ok()).unwrap_or(1).max(1);
            let per_page = STOCK_ROWS / STOCK_PAGES;
            let stock = read.lock().expect("ledger").stock.clone();
            let rows: Vec<Value> = stock
                .iter()
                .enumerate()
                .skip((page - 1) * per_page)
                .take(per_page)
                .map(|(id, quantity)| json!({ "id": id, "name": format!("Item {}", id + 1), "quantity": quantity }))
                .collect();
            ex.respond(Response::json(200, &json!({ "rows": rows, "pages": STOCK_PAGES })))
        })
        .post("/table/rows", move |req: Request, ex: &mut Exchange<'_>| {
            let sent = body(&req);
            let id = sent["id"].as_u64().unwrap_or(0) as usize;
            written.lock().expect("ledger").stock[id] = sent["quantity"].as_u64().unwrap_or(0);
            ex.respond(Response::json(200, &json!({})))
        })
}

fn files(router: Router, ledger: &Arc<Mutex<Ledger>>) -> Router {
    let uploads = Arc::clone(ledger);
    page(router, "/files", include_str!("sites/files.html"))
        .post("/files", move |req: Request, ex: &mut Exchange<'_>| {
            std::thread::sleep(Duration::from_millis(500));
            let name = req.query_param("name").unwrap_or_default();
            let size = req.body.len();
            uploads.lock().expect("ledger").uploads.push((name.clone(), req.body));
            ex.respond(Response::json(200, &json!({ "name": name, "size": size })))
        })
        .get("/files/report.csv", |_req: Request, ex: &mut Exchange<'_>| {
            ex.respond(
                Response::new(200)
                    .header("Content-Type", "text/csv")
                    .header("Content-Disposition", "attachment; filename=\"report.csv\"")
                    .body(b"item,quantity\nTwine,7\n".to_vec()),
            )
        })
}

fn flaky(router: Router) -> Router {
    let (saves, visits) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    page(router, "/flaky", include_str!("sites/flaky.html"))
        .post("/flaky/save", move |_req: Request, ex: &mut Exchange<'_>| {
            let first = saves.fetch_add(1, Ordering::SeqCst) == 0;
            ex.respond(Response::json(if first { 503 } else { 200 }, &json!({})))
        })
        .get("/flaky/report", |_req: Request, ex: &mut Exchange<'_>| {
            std::thread::sleep(Duration::from_secs(6));
            ex.respond(Response::json(200, &json!({ "title": "Report ready" })))
        })
        .get("/flaky/slow", |_req: Request, ex: &mut Exchange<'_>| {
            std::thread::sleep(Duration::from_secs(3));
            ex.respond(simple("Slow page", "<h1>Worth the wait</h1>"))
        })
        .get("/flaky/broken", move |_req: Request, ex: &mut Exchange<'_>| {
            if visits.fetch_add(1, Ordering::SeqCst) == 0 {
                return ex.respond(html(503, "<!doctype html><title>Unavailable</title><h1>Back in a moment</h1>"));
            }
            ex.respond(simple("Mended page", "<h1>Working again</h1>"))
        })
}

impl Sites {
    pub fn start() -> Sites {
        let ledger = Arc::new(Mutex::new(Ledger { stock: (1..=STOCK_ROWS as u64).collect(), ..Ledger::default() }));
        let router = shop(Router::new(), &ledger);
        let router = files(table(signin(router), &ledger), &ledger);
        let router =
            page(router, "/booking", include_str!("sites/booking.html")).get("/booking/cities", |req: Request, ex: &mut Exchange<'_>| {
                std::thread::sleep(Duration::from_millis(300));
                let query = req.query_param("q").unwrap_or_default().to_lowercase();
                let found: Vec<&&str> = CITIES.iter().filter(|city| city.to_lowercase().starts_with(&query)).collect();
                ex.respond(Response::json(200, &json!(found)))
            });
        let router = page(router, "/editor", include_str!("sites/editor.html"));
        let router = page(router, "/nested", include_str!("sites/nested.html"));
        let router = page(router, "/nested/billing", include_str!("sites/billing.html"));
        let router = page(router, "/nested/address", include_str!("sites/address.html"));
        let router = page(router, "/spa", include_str!("sites/spa.html"));
        let router = page(router, "/spa/done", include_str!("sites/spa.html"));
        let router = flaky(page(router, "/wall", include_str!("sites/wall.html")));
        let router = router.get("/desk/{name}", |req: Request, ex: &mut Exchange<'_>| {
            let name = req.param("name").unwrap_or_default().to_owned();
            ex.respond(simple(&name, &format!("<h1>{name}</h1><label>Note <input></label><button onclick=\"document.querySelector('p').textContent = '{name} says ' + document.querySelector('input').value\">Send</button><p>quiet</p>")))
        });
        let shown = Arc::clone(&ledger);
        let router = router
            .get("/cinema", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(simple("Cinema", "<h1>Cinema</h1><p>loading</p><video muted src=\"/cinema/clip\"></video>"))
            })
            .get("/cinema/clip", move |_req: Request, ex: &mut Exchange<'_>| {
                let clip = shown.lock().expect("ledger").clip.clone();
                let mime = if clip.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) { "video/webm" } else { "video/mp4" };
                ex.respond(Response::new(200).header("Content-Type", mime).body(clip))
            });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = listener.local_addr().expect("the address of the journey sites");
        let config = ServerConfig { allowed_origins: vec![format!("http://{address}")], ..ServerConfig::default() };
        let server = Server::serve(listener, config, router).expect("the journey sites start");
        Sites { server, ledger }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }

    pub fn origin(&self) -> String {
        self.url("")
    }
}

pub struct Shell<'a> {
    app: &'a App,
    name: &'a str,
}

impl<'a> Shell<'a> {
    pub fn new(app: &'a App, name: &'a str) -> Shell<'a> {
        Shell { app, name }
    }

    fn run(&self, args: &[&str]) -> Run {
        let mut words = vec!["--agent", self.name];
        words.extend(args);
        self.app.cli(&words)
    }

    pub fn ok(&self, args: &[&str]) -> String {
        let run = self.run(args);
        assert!(run.ok(), "orbweave {} failed with {:?}: {}", args.join(" "), run.status, run.stderr);
        run.stdout
    }

    pub fn fails(&self, args: &[&str]) -> String {
        let run = self.run(args);
        assert!(!run.ok(), "orbweave {} worked: {}", args.join(" "), run.stdout);
        run.stderr
    }
}

pub fn person(app: &App, id: &str, args: Value) -> Value {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let mut connection = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("connect to the browser");
    let reply = connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} failed to send: {error}"));
    reply.get("ok").cloned().unwrap_or_else(|| panic!("{id} failed: {reply}"))
}

pub struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Agent {
    pub fn join(app: &App, name: &str, flags: &[&str]) -> Agent {
        Agent::connect(app, name, &[&["mcp"], flags].concat())
    }

    pub fn known(app: &App, name: &str) -> Agent {
        Agent::connect(app, name, &["--agent", name, "mcp"])
    }

    fn connect(app: &App, name: &str, words: &[&str]) -> Agent {
        let one_at_a_time = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut child = command(app.data_dir())
            .args(words)
            .arg("--no-launch")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start orbweave mcp");
        drop(one_at_a_time);
        let stdin = child.stdin.take();
        let lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
        let mut agent = Agent { child, stdin, lines, next: 0 };
        agent.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": name, "version": "1" } }),
        );
        agent.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        agent
    }

    fn write(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("the agent is still connected");
        writeln!(stdin, "{message}").and_then(|()| stdin.flush()).expect("write a request");
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let line = self.lines.next().expect("a reply line").expect("read a reply");
            let Ok(reply) = serde_json::from_str::<Value>(&line) else { continue };
            if reply["id"] == json!(id) {
                return reply.get("result").unwrap_or(&reply).clone();
            }
        }
    }

    pub fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let result = self.request("tools/call", json!({ "name": tool, "arguments": arguments }));
        if result["isError"] == json!(false) {
            return Ok(result["structuredContent"].clone());
        }
        Err(result["content"][0]["text"].as_str().unwrap_or("the call failed without a message").to_owned())
    }

    pub fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        self.call(tool, arguments.clone()).unwrap_or_else(|error| panic!("{tool} {arguments} failed: {error}"))
    }

    pub fn fails(&mut self, tool: &str, arguments: Value) -> String {
        match self.call(tool, arguments.clone()) {
            Ok(value) => panic!("{tool} {arguments} worked: {value}"),
            Err(error) => error,
        }
    }

    pub fn says(&mut self, tool: &str, arguments: Value) -> String {
        let result = self.request("tools/call", json!({ "name": tool, "arguments": arguments }));
        let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
        assert_eq!(result["isError"], json!(false), "{tool} {arguments} failed: {result}");
        text
    }

    pub fn act(&mut self, action: &str, target: &str) -> String {
        self.says("act", json!({ "action": action, "target": target }))
    }

    pub fn fill(&mut self, target: &str, value: &str) -> String {
        self.says("act", json!({ "action": "fill", "target": target, "value": value }))
    }

    pub fn open(&mut self, url: &str) -> String {
        self.says("tab_open", json!({ "url": url, "snapshot": true }))
    }

    pub fn step(&mut self, step: Value) -> String {
        let text = self.says("run", json!({ "steps": [step] }));
        assert!(text.starts_with("1 ok "), "{text}");
        text
    }

    pub fn leave(mut self) {
        self.stdin.take();
        let _ = self.child.wait();
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
