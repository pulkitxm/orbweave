mod browse;
mod support;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use browse::{Session, eventually};
use serde_json::{Value, json};
use support::TempDir;

const SHOP: &str = "https://shop.test";
const NEWS: &str = "https://news.test";
const TRACKER: &str = "https://tracker.test";
const HOSTS: &[&str] = &[
    "shop.test",
    "news.test",
    "tracker.test",
    "www.shop.test",
    "metrics.shop.test",
    "login.test",
    "ads.tracker.test",
    "example.com",
    "accounts.example.com",
];
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };
const NAME_ACROSS_SITES: Outcome = if cfg!(windows) { Open } else { Blocked };
const THE_CACHE_FOLLOWS_THE_SETTING: bool = cfg!(target_os = "linux");
const WORKERS_IN_A_FRAME: Outcome = if cfg!(target_os = "linux") { Blocked } else { Open };
const CACHE_BEHIND_A_SERVICE_WORKER: Outcome = if cfg!(target_os = "linux") { Open } else { Blocked };
const EVERY_SPACE_ASKS_FOR_THE_ICON: bool = cfg!(target_os = "linux");
const LINKS_OPENED_BY_A_SCRIPT: Outcome = if cfg!(windows) { Open } else { Blocked };
const DEVICE_INTERFACES: Outcome = if cfg!(target_os = "linux") { Blocked } else { Open };
const GRAPHICS_CARD: Outcome = if cfg!(windows) { Open } else { Blocked };
const CLOCK_STEP: Outcome = if cfg!(windows) { Open } else { Reduced };
const TEST_SCREEN: Option<&str> = if cfg!(target_os = "linux") { Some("1920,1080") } else { None };
const TLS: &str = "
import socket, ssl, sys, threading
certificate, key, pages = sys.argv[1:4]
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(certificate, key)
listener = socket.create_server(('127.0.0.1', 0), backlog=128)
print(listener.getsockname()[1], flush=True)
def serve(client):
    try:
        client.settimeout(20)
        with context.wrap_socket(client, server_side=True) as secure:
            request = b''
            while b'\\r\\n\\r\\n' not in request:
                more = secure.recv(65536)
                if not more:
                    return
                request += more
            head, body = request.split(b'\\r\\n\\r\\n', 1)
            length = [int(line[15:]) for line in head.split(b'\\r\\n') if line.lower().startswith(b'content-length:')]
            while length and len(body) < length[0]:
                more = secure.recv(65536)
                if not more:
                    return
                body += more
            with socket.create_connection(('127.0.0.1', int(pages))) as server:
                server.sendall(head + b'\\r\\n\\r\\n' + body)
                while answer := server.recv(65536):
                    secure.sendall(answer)
            secure.unwrap()
    except OSError:
        pass
while True:
    threading.Thread(target=serve, args=(listener.accept()[0],), daemon=True).start()
";

const LISTENER: &str = "<script>
addEventListener('message', async (event) => {
  if (!event.data || !event.data.run) return;
  let value;
  try { value = await (new Function('return (async () => {' + event.data.run + '})()'))(); } catch (error) { value = 'error: ' + error; }
  event.source.postMessage({ ran: event.data.id, value }, '*');
});
parent.postMessage({ up: true }, '*');
</script>";

const FRAMES: &str = "<script>
window.inFrame = (src, run, sandbox) => new Promise((done, fail) => {
  const frame = document.createElement('iframe');
  const id = Math.random();
  let loaded = false;
  if (sandbox) frame.setAttribute('sandbox', sandbox);
  addEventListener('message', (event) => {
    if (event.source !== frame.contentWindow) return;
    if (event.data.up) {
      loaded = true;
      frame.contentWindow.postMessage({ run, id }, '*');
    }
    if (event.data.ran === id) done(event.data.value ?? null);
  });
  frame.src = src;
  document.body.append(frame);
  setTimeout(() => { if (!loaded) frame.src = src; }, 10000);
  setTimeout(() => fail(new Error(loaded ? 'the frame never answered' : 'the frame never loaded')), 25000);
});
</script>";

#[derive(Clone, Debug)]
struct Seen {
    url: String,
    headers: HashMap<String, String>,
}

type Log = Arc<Mutex<Vec<Seen>>>;

struct Tls {
    port: u16,
    process: Child,
}

impl Drop for Tls {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

struct Web {
    port: u16,
    log: Log,
    certificates: TempDir,
    _tls: Tls,
}

fn certificate(folder: &Path) {
    let names: Vec<String> = HOSTS.iter().map(|host| format!("DNS:{host}")).collect();
    let made = Command::new("openssl")
        .args(["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"])
        .args(["-subj", "/CN=shop.test", "-addext", &format!("subjectAltName={}", names.join(","))])
        .arg("-keyout")
        .arg(folder.join("key.pem"))
        .arg("-out")
        .arg(folder.join("certificate.pem"))
        .output()
        .expect("the openssl command makes certificates for this test");
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
}

fn trusted_key(folder: &Path) -> String {
    let public = Command::new("openssl").args(["pkey", "-pubout", "-outform", "DER", "-in"]).arg(folder.join("key.pem")).output();
    let public = public.expect("the openssl command reads the key").stdout;
    assert!(!public.is_empty(), "the public key of the test certificate");
    orbweave_sys::base64::encode(&orbweave_sys::sha256(&public))
}

fn start_tls(folder: &Path, pages: u16) -> Tls {
    certificate(folder);
    let mut process = Command::new(PYTHON)
        .args(["-c", TLS])
        .arg(folder.join("certificate.pem"))
        .arg(folder.join("key.pem"))
        .arg(pages.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("python serves https for this test");
    let mut line = String::new();
    BufReader::new(process.stdout.take().expect("stdout")).read_line(&mut line).expect("the port");
    Tls { port: line.trim().parse().expect("a port"), process }
}

fn listen(serve: impl Fn(TcpStream) + Clone + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the test network");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let serve = serve.clone();
            std::thread::spawn(move || serve(client));
        }
    });
    port
}

fn pipe(mut from: TcpStream, mut to: TcpStream) {
    let _ = std::io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

fn relay(mut client: TcpStream, port: u16) {
    let server = TcpStream::connect(("127.0.0.1", port)).expect("the https server");
    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").expect("answer CONNECT");
    let (reader, writer) = (client.try_clone().expect("clone"), server.try_clone().expect("clone"));
    std::thread::spawn(move || pipe(reader, writer));
    std::thread::spawn(move || pipe(server, client));
}

fn head(stream: &mut impl Read) -> Option<(String, String, HashMap<String, String>)> {
    let mut bytes = Vec::new();
    let mut byte = [0];
    while !bytes.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        bytes.push(byte[0]);
    }
    let text = String::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let mut words = lines.next()?.split_whitespace();
    let (method, target) = (words.next()?.to_owned(), words.next()?.to_owned());
    let headers = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()));
    Some((method, target, headers.collect()))
}

fn parameter(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let value = query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))?;
    let mut bytes = value.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            u8::from_str_radix(&String::from_utf8(vec![bytes.next()?, bytes.next()?]).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok()
}

fn answer(seen: &Seen) -> (u16, Vec<(&'static str, String)>, String) {
    static NEXT: AtomicU32 = AtomicU32::new(1000);
    let fresh = || format!("id{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let path = seen.url.splitn(4, '/').nth(3).unwrap_or_default();
    let html = |body: String| {
        (
            200,
            vec![("Content-Type", "text/html; charset=utf-8".to_owned())],
            format!("<!doctype html><html><head><title>page</title></head><body>{body}</body></html>"),
        )
    };
    let script = |body: &str| (200, vec![("Content-Type", "text/javascript".to_owned())], body.to_owned());
    match path.split('?').next().unwrap_or_default() {
        "frame" => html(LISTENER.to_owned()),
        "identify" => {
            let known = seen
                .headers
                .get("cookie")
                .and_then(|cookies| cookies.split("; ").find_map(|cookie| cookie.strip_prefix("uid=").map(str::to_owned)));
            let id = known.unwrap_or_else(fresh);
            (
                200,
                vec![
                    ("Content-Type", "text/plain".into()),
                    ("Set-Cookie", format!("uid={id}; Max-Age=86400; Path=/; Secure; SameSite=None")),
                ],
                id,
            )
        }
        "cached" => (200, vec![("Content-Type", "text/plain".into()), ("Cache-Control", "public, max-age=86400".into())], fresh()),
        "tagged" => match seen.headers.get("if-none-match") {
            Some(tag) => (
                200,
                vec![("Content-Type", "text/plain".into()), ("ETag", tag.clone()), ("Cache-Control", "no-cache".into())],
                tag.trim_matches('"').to_owned(),
            ),
            None => {
                let id = fresh();
                (200, vec![("Content-Type", "text/plain".into()), ("ETag", format!("\"{id}\"")), ("Cache-Control", "no-cache".into())], id)
            }
        },
        "pin" => (200, vec![("Content-Type", "text/plain".into()), ("Strict-Transport-Security", "max-age=86400".into())], "pinned".into()),
        "scheme" => (200, vec![("Content-Type", "text/plain".into())], seen.url.split(':').next().unwrap_or_default().to_owned()),
        "headers" => (200, vec![("Content-Type", "application/json".into())], json!(seen.headers).to_string()),
        "bounce" => {
            let known = seen
                .headers
                .get("cookie")
                .and_then(|cookies| cookies.split("; ").find_map(|cookie| cookie.strip_prefix("bounce=").map(str::to_owned)));
            let id = known.unwrap_or_else(fresh);
            let to = parameter(&seen.url, "to").unwrap_or_default();
            (
                302,
                vec![
                    ("Location", format!("{to}?seen={id}")),
                    ("Set-Cookie", format!("bounce={id}; Max-Age=86400; Path=/; Secure; SameSite=None")),
                ],
                String::new(),
            )
        }
        "worker.js" => script(
            "self.onmessage = async (event) => { let value; try { value = await (new Function('return (async () => {' + event.data + '})()'))(); } catch (error) { value = 'error: ' + error; } postMessage(value); };",
        ),
        "service.js" => script(
            "self.addEventListener('install', () => skipWaiting()); self.addEventListener('activate', (event) => event.waitUntil(clients.claim())); self.addEventListener('message', (event) => event.waitUntil(fetch(event.data).then((found) => found.text()).then((text) => event.ports[0].postMessage(text))));",
        ),
        "watch.js" => script(
            "self.addEventListener('install', () => skipWaiting()); self.addEventListener('activate', (event) => event.waitUntil(clients.claim())); self.saw = []; self.addEventListener('message', (event) => event.source.postMessage(saw)); self.addEventListener('fetch', (event) => { saw.push(event.request.url); event.respondWith(fetch(event.request).catch((error) => new Response('service failed ' + error))); });",
        ),
        "challenge" => {
            let mut denied =
                (401, vec![("WWW-Authenticate", "Basic realm=\"x\"".to_owned())], json!(seen.headers.get("authorization")).to_string());
            if seen.headers.contains_key("authorization") {
                denied.0 = 200;
            }
            denied
        }
        "style.css" => (200, vec![("Content-Type", "text/css".into())], "body { background: url(/bg.png) }".into()),
        "icon.svg" => (
            200,
            vec![("Content-Type", "image/svg+xml".into()), ("Cache-Control", "public, max-age=86400".into())],
            "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect width='16' height='16' fill='#993366'/></svg>".into(),
        ),
        "tile.svg" => (
            200,
            vec![("Content-Type", "image/svg+xml".into())],
            "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect width='16' height='16' fill='#336699'/></svg>".into(),
        ),
        "favicon.ico" => (404, Vec::new(), String::new()),
        _ => html(format!("{FRAMES}{}", parameter(&seen.url, "body").unwrap_or_default())),
    }
}

fn respond(mut client: TcpStream, seen: Seen, log: &Log) {
    let (status, mut headers, body) = answer(&seen);
    if !headers.iter().any(|(name, _)| *name == "Cache-Control") {
        headers.push(("Cache-Control", "no-store".into()));
    }
    headers.push(("Access-Control-Allow-Origin", "*".into()));
    log.lock().unwrap_or_else(PoisonError::into_inner).push(seen);
    let lines: String = headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
    let _ = client
        .write_all(format!("HTTP/1.1 {status} OK\r\n{lines}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
}

impl Web {
    fn start() -> Web {
        let certificates = TempDir::new("tracking-certificates");
        let log: Log = Arc::default();
        let kept = Arc::clone(&log);
        let pages = listen(move |mut client| {
            if let Some((_, target, headers)) = head(&mut client) {
                let url = format!("https://{}{target}", headers.get("host").cloned().unwrap_or_default());
                respond(client, Seen { url, headers }, &kept);
            }
        });
        let tls = start_tls(certificates.path(), pages);
        let (secure, kept) = (tls.port, Arc::clone(&log));
        let port = listen(move |mut client| {
            let Some((method, target, headers)) = head(&mut client) else { return };
            if method == "CONNECT" {
                if !target.starts_with("plain") {
                    relay(client, secure)
                }
            } else {
                respond(client, Seen { url: target, headers }, &kept)
            }
        });
        Web { port, log, certificates, _tls: tls }
    }

    fn launch(&self) -> Session {
        self.launch_with(|_| {})
    }

    fn launch_with(&self, seed: impl FnOnce(&Path)) -> Session {
        let pem = self.certificates.path().join("certificate.pem");
        let key = trusted_key(self.certificates.path());
        let trust: HashMap<&str, &Path> = HOSTS.iter().map(|host| (*host, pem.as_path())).collect();
        let plan = json!({ "proxy": format!("http://127.0.0.1:{}", self.port), "trust": trust, "trusted_key": key }).to_string();
        Session::launch_with(&[("ORBWEAVE_TEST_NETWORK", &plan), ("ORBWEAVE_TEST_PASSED_SITES_MS", "2000")], seed)
    }

    fn seen(&self, url: &str) -> Vec<Seen> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|seen| seen.url.contains(url)).cloned().collect()
    }
}

fn eval(session: &Session, tab: &str, js: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone()
}

fn visit(session: &Session, tab: &str, url: &str) {
    session.ok("navigate", json!({ "tab": tab, "url": url }));
    eventually(url, || (eval(session, tab, "document.readyState + ' ' + location.href") == json!(format!("complete {url}"))).then_some(()));
}

fn in_frame(session: &Session, tab: &str, src: &str, run: &str) -> Value {
    eval(session, tab, &format!("return await inFrame({}, {})", json!(src), json!(run)))
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Blocked,
    Reduced,
    Open,
}

use Outcome::{Blocked, Open, Reduced};

fn verdict(vector: &str, expected: Outcome, found: Outcome, evidence: &impl std::fmt::Debug) {
    println!("{vector}: {}", format!("{found:?}").to_lowercase());
    assert_eq!(found, expected, "{vector}: {evidence:?}");
}

fn crosses(first: &Value, second: &Value) -> Outcome {
    assert!(first.is_string() && second.is_string(), "the tracker planted {first} and read {second}");
    if first == second { Open } else { Blocked }
}

fn page_at(session: &Session, url: &str) -> String {
    let tab = session.open(url);
    visit(session, &tab, url);
    tab
}

const STORES: &[(&str, &str, &str)] = &[
    (
        "third-party cookies",
        "return await (await fetch('/identify', { credentials: 'include' })).text()",
        "return await (await fetch('/identify', { credentials: 'include' })).text()",
    ),
    ("localStorage", "localStorage.id = 'kept'; return localStorage.id", "return localStorage.id ?? 'nothing'"),
    ("sessionStorage", "sessionStorage.id = 'kept'; return sessionStorage.id", "return sessionStorage.id ?? 'nothing'"),
    (
        "IndexedDB",
        "return await new Promise((done, fail) => { const open = indexedDB.open('ids', 1); open.onerror = fail; open.onupgradeneeded = () => open.result.createObjectStore('ids'); open.onsuccess = () => { const change = open.result.transaction('ids', 'readwrite'); change.objectStore('ids').put('kept', 'id'); change.oncomplete = () => done('kept'); }; })",
        "return await new Promise((done, fail) => { const open = indexedDB.open('ids', 1); open.onerror = fail; open.onupgradeneeded = () => open.result.createObjectStore('ids'); open.onsuccess = () => { const read = open.result.transaction('ids').objectStore('ids').get('id'); read.onsuccess = () => done(read.result ?? 'nothing'); }; })",
    ),
    (
        "Cache Storage",
        "await (await caches.open('ids')).put('/id', new Response('kept')); return await (await caches.match('/id')).text()",
        "const found = await caches.match('/id'); return found ? await found.text() : 'nothing'",
    ),
    ("window.name in a frame", "window.name = 'kept'; return window.name", "return window.name || 'nothing'"),
];

#[test]
fn a_framed_tracker_finds_nothing_it_stored_on_another_site() {
    let web = Web::start();
    let session = web.launch();
    let frame = format!("{TRACKER}/frame");
    let shop = page_at(&session, &format!("{SHOP}/page"));
    let planted: Vec<Value> = STORES.iter().map(|(_, plant, _)| in_frame(&session, &shop, &frame, plant)).collect();
    let news = page_at(&session, &format!("{NEWS}/page"));
    for ((vector, _, read), planted) in STORES.iter().zip(&planted) {
        let found = in_frame(&session, &news, &frame, read);
        verdict(vector, Blocked, crosses(planted, &found), &(planted, &found));
    }
}

#[test]
fn a_page_leaves_no_name_and_only_its_origin_behind() {
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page?order=7"));
    eval(&session, &tab, "window.name = 'kept'");
    let sent = eval(
        &session,
        &tab,
        &format!("return (await (await fetch('{TRACKER}/headers', {{ referrerPolicy: 'unsafe-url' }})).json()).referer"),
    );
    let framed = in_frame(&session, &tab, &format!("{TRACKER}/frame"), "return document.referrer");
    let origin = json!(format!("{SHOP}/"));
    verdict("referrer", Reduced, if (&sent, &framed) == (&origin, &origin) { Reduced } else { Open }, &(sent, framed));
    visit(&session, &tab, &format!("{NEWS}/page"));
    let name = eval(&session, &tab, "window.name");
    verdict("window.name across sites", NAME_ACROSS_SITES, if name == json!("") { Blocked } else { Open }, &name);
}

#[test]
fn a_framed_tracker_gets_no_storage_access_without_a_person() {
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page"));
    let asked = "return await document.requestStorageAccess().then(() => 'granted', () => 'refused')";
    let found = in_frame(&session, &tab, &format!("{TRACKER}/frame"), asked);
    verdict("storage access without a click", Blocked, if found == json!("refused") { Blocked } else { Open }, &found);
}

fn fetched(session: &Session, tab: &str, url: &str) -> Value {
    eval(session, tab, &format!("return await (await fetch({})).text()", json!(url)))
}

#[test]
fn a_cached_answer_does_not_follow_a_person() {
    let web = Web::start();
    let session = web.launch();
    session.ok("settings.set", json!({ "key": "privacy.separate_caches", "value": true }));
    let frame = format!("{TRACKER}/frame");
    let [cached, tagged] = ["cached", "tagged"].map(|path| format!("{TRACKER}/{path}"));
    let hop = format!("{TRACKER}/bounce?to={TRACKER}/cached");
    let visited = page_at(&session, &format!("{TRACKER}/page"));
    let own = [fetched(&session, &visited, &cached), fetched(&session, &visited, &tagged)];
    assert_eq!(own, [fetched(&session, &visited, &cached), fetched(&session, &visited, &tagged)], "a site's own cache still works");
    let shop = page_at(&session, &format!("{SHOP}/page"));
    let from_shop = [fetched(&session, &shop, &cached), fetched(&session, &shop, &tagged)];
    let news = page_at(&session, &format!("{NEWS}/page"));
    let from_news = [fetched(&session, &news, &cached), fetched(&session, &news, &tagged)];
    for (index, vector) in ["HTTP cache", "ETag"].into_iter().enumerate() {
        verdict(vector, Blocked, crosses(&from_shop[index], &from_news[index]), &(&from_shop, &from_news));
        let after_a_visit = format!("{vector} filled during a visit to the tracker");
        verdict(&after_a_visit, Blocked, crosses(&own[index], &from_shop[index]), &(&own, &from_shop));
    }
    let framed = "return await (await fetch('/cached')).text()";
    let (first, second) = (in_frame(&session, &shop, &frame, framed), in_frame(&session, &news, &frame, framed));
    verdict("HTTP cache in a frame", Blocked, crosses(&first, &second), &(&first, &second));
    let hopped = "const text = await (await fetch(url)).text(); return text";
    let hopped = |tab: &str| eval(&session, tab, &hopped.replace("url", &json!(hop).to_string()));
    let (first, second) = (hopped(&shop), hopped(&news));
    verdict("HTTP cache behind a redirect", Blocked, crosses(&first, &second), &(&first, &second));
    session.ok("settings.set", json!({ "key": "privacy.separate_caches", "value": false }));
    let shared = fetched(&session, &shop, &cached) == fetched(&session, &news, &cached);
    assert_eq!(shared, THE_CACHE_FOLLOWS_THE_SETTING, "the setting covers the cache in open tabs, where the engine leaves a choice");
}

const IDENTITY: &str = "const sent = JSON.parse(await (await fetch('/headers')).text());
    return { cores: navigator.hardwareConcurrency, agent: navigator.userAgent, sentAgent: sent['user-agent'], languages: navigator.languages,
      language: navigator.language, sentLanguage: sent['accept-language'], zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
      locale: Intl.DateTimeFormat().resolvedOptions().locale, sentSignal: sent['sec-gpc'] ?? null }";

fn in_worker(session: &Session, tab: &str, run: &str) -> Value {
    let start = "const worker = new Worker('/worker.js'); return await new Promise((done) => { worker.onmessage = (event) => done(event.data); worker.postMessage(run); })";
    eval(session, tab, &start.replace("(run)", &format!("({})", json!(run))))
}

#[test]
fn pages_frames_and_workers_describe_one_browser() {
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page"));
    let page = eval(&session, &tab, IDENTITY);
    assert_eq!(page, in_worker(&session, &tab, IDENTITY), "a worker");
    assert_eq!(page, in_frame(&session, &tab, &format!("{TRACKER}/frame"), IDENTITY), "a frame of another site");
    assert_eq!(page["agent"], page["sentAgent"]);
    assert_eq!(page["language"], page["languages"][0]);
    assert!(page["sentLanguage"].as_str().is_some_and(|sent| page["language"].as_str().is_some_and(|own| sent.starts_with(own))), "{page}");
    assert_eq!((&page["sentSignal"], eval(&session, &tab, "navigator.globalPrivacyControl")), (&json!("1"), json!(true)));
    verdict("core count", Reduced, if [2, 4, 8].iter().any(|cores| page["cores"] == json!(cores)) { Reduced } else { Open }, &page);
    session.ok("settings.set", json!({ "key": "privacy.global_privacy_control", "value": false }));
    assert_eq!(eval(&session, &tab, IDENTITY)["sentSignal"], Value::Null, "open tabs stop sending the signal");
}

#[test]
fn a_page_shown_at_the_start_carries_the_privacy_signal() {
    let web = Web::start();
    let mut session = web.launch();
    for start in ["/first-start", "/second-start"] {
        session.relaunch_at(&[&format!("{SHOP}{start}")]);
        let asked = eventually("the page of the start", || web.seen(start).first().cloned());
        assert_eq!(asked.headers.get("sec-gpc").map(String::as_str), Some("1"), "{start}: {asked:?}");
    }
}

const DRAW: &str = "const draw = (canvas) => { canvas.width = 220; canvas.height = 40; const pen = canvas.getContext('2d'); pen.fillStyle = '#3366cc'; pen.fillRect(0, 0, 220, 40);
      pen.fillStyle = '#ffcc00'; pen.font = '18px sans-serif'; pen.fillText('Weaving orbs 0123', 4, 25); return pen; };
    const sum = (bytes) => bytes.reduce((total, byte) => (Math.imul(total, 31) + byte) >>> 0, 7);";

const PRINT: &str = "const element = document.createElement('canvas'); const pen = draw(element); const whole = pen.getImageData(0, 0, 220, 40).data;
    const parts = new Uint8ClampedArray(whole.length);
    for (let x = 0; x < 220; x += 20) { const part = pen.getImageData(x, 0, 20, 40).data; for (let y = 0; y < 40; y += 1) parts.set(part.subarray(y * 80, y * 80 + 80), (y * 220 + x) * 4); }
    const image = new Image(); await new Promise((done, failed) => { image.onload = done; image.onerror = failed; image.src = element.toDataURL(); });
    const again = document.createElement('canvas'); again.width = 220; again.height = 40; again.getContext('2d').drawImage(image, 0, 0);
    const offscreen = new OffscreenCanvas(9, 9);
    const readings = [whole, pen.getImageData(0, 0, 220, 40).data, parts, again.getContext('2d').getImageData(0, 0, 220, 40).data, draw(offscreen).getImageData(0, 0, 220, 40).data].map(sum);
    if (new Set(readings).size !== 1) throw new Error('readings differ ' + readings);
    const glass = document.createElement('canvas'); glass.width = glass.height = 64; const gl = glass.getContext('webgl2');
    gl.enable(gl.SCISSOR_TEST);
    for (let x = 0; x < 64; x += 1) for (let y = 0; y < 8; y += 1) { gl.scissor(x, y * 8, 1, 8); gl.clearColor(x / 64, y / 8, (x * y) / 512, 1); gl.clear(gl.COLOR_BUFFER_BIT); }
    const pixels = new Uint8Array(64 * 64 * 4); gl.readPixels(0, 0, 64, 64, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    const sound = new OfflineAudioContext(1, 5000, 44100); const tone = sound.createOscillator(); tone.type = 'triangle'; tone.connect(sound.destination); tone.start();
    const samples = (await sound.startRendering()).getChannelData(0); let heard = 0; for (const sample of samples) heard += Math.abs(sample);
    return JSON.stringify({ canvas: readings[0], webgl: sum(pixels), audio: heard });";

fn print_of(answer: &Value) -> Value {
    answer.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_else(|| panic!("no fingerprint: {answer}"))
}

#[test]
fn canvas_webgl_and_audio_read_differently_on_every_site_and_alike_within_one() {
    let web = Web::start();
    let session = web.launch();
    let run = format!("{DRAW}{PRINT}");
    let frame = format!("{TRACKER}/frame");
    let shop = page_at(&session, &format!("{SHOP}/page"));
    let news = page_at(&session, &format!("{NEWS}/page"));
    let own = print_of(&eval(&session, &shop, &run));
    assert_eq!(own, print_of(&eval(&session, &shop, &run)), "a second reading");
    let framed = [&shop, &news].map(|tab| print_of(&in_frame(&session, tab, &frame, &run)));
    assert_eq!(own, framed[0], "a frame reads what its page reads");
    let blob = format!("{DRAW} onmessage = () => postMessage(sum(draw(new OffscreenCanvas(9, 9)).getImageData(0, 0, 220, 40).data));");
    let make = "const worker = new Worker(URL.createObjectURL(new Blob([source]))); return await new Promise((done) => { worker.onmessage = (event) => done(event.data); worker.postMessage(1); })";
    assert_eq!(own["canvas"], eval(&session, &shop, &make.replace("source", &json!(blob).to_string())), "a worker made by the page");
    for part in ["canvas", "webgl", "audio"] {
        let found = if framed[0][part] == framed[1][part] { Open } else { Reduced };
        verdict(&format!("{part} fingerprint"), Reduced, found, &framed);
    }
}

#[test]
fn workers_in_a_frame_of_another_site_are_refused() {
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page"));
    let register = "return await navigator.serviceWorker.register('/service.js').then(() => 'started', (error) => error.name)";
    let share = "try { new SharedWorker('/worker.js'); return 'started'; } catch (error) { return error.name; }";
    for (vector, run) in [("service worker in a frame", register), ("shared worker in a frame", share)] {
        let framed = in_frame(&session, &tab, &format!("{TRACKER}/frame"), run);
        verdict(vector, WORKERS_IN_A_FRAME, if framed == json!("SecurityError") { Blocked } else { Open }, &framed);
        assert_eq!(in_frame(&session, &tab, "https://www.shop.test/frame", run), json!("started"), "{vector} of the same site");
        assert_eq!(eval(&session, &tab, run), json!("started"), "{vector} on the page itself");
    }
    let ask = "await navigator.serviceWorker.register('/service.js'); const { active } = await navigator.serviceWorker.ready; const line = new MessageChannel();
        return await new Promise((done) => { line.port1.onmessage = (event) => done(event.data); active.postMessage('https://tracker.test/cached', [line.port2]); })";
    let first = eval(&session, &tab, ask);
    visit(&session, &tab, &format!("{NEWS}/page"));
    let second = eval(&session, &tab, ask);
    verdict("HTTP cache through a site's own service worker", CACHE_BEHIND_A_SERVICE_WORKER, crosses(&first, &second), &(&first, &second));
}

#[test]
fn a_site_meets_a_stranger_in_every_space() {
    let web = Web::start();
    let session = web.launch();
    let page = format!("{TRACKER}/page");
    let other = session.ok("space.create", json!({ "name": "Other" }))["space"].clone();
    let home = page_at(&session, &page);
    let print = format!("{DRAW}{PRINT}");
    let lasting: Vec<_> = STORES.iter().filter(|(vector, ..)| *vector != "window.name in a frame").collect();
    let planted: Vec<Value> = lasting.iter().map(|(_, plant, _)| eval(&session, &home, plant)).collect();
    let cached: Vec<Value> = ["cached", "tagged"].map(|path| fetched(&session, &home, &format!("{TRACKER}/{path}"))).into();
    let pages_known = "await navigator.serviceWorker.register('/service.js'); return 'kept'";
    eval(&session, &home, pages_known);
    let own = print_of(&eval(&session, &home, &print));
    let opened = session.ok("tab.open", json!({ "url": page, "space": other, "background": false }));
    let away = opened["tab"].as_str().expect("a tab").to_owned();
    visit(&session, &away, &page);
    for ((vector, _, read), planted) in lasting.iter().zip(&planted) {
        let found = eval(&session, &away, read);
        verdict(&format!("{vector} between Spaces"), Blocked, crosses(planted, &found), &(planted, &found));
    }
    for (path, planted) in ["cached", "tagged"].iter().zip(&cached) {
        let found = fetched(&session, &away, &format!("{TRACKER}/{path}"));
        verdict(&format!("HTTP cache between Spaces ({path})"), Blocked, crosses(planted, &found), &(planted, &found));
    }
    let workers = eval(&session, &away, "return (await navigator.serviceWorker.getRegistrations()).length");
    verdict("service workers between Spaces", Blocked, if workers == json!(0) { Blocked } else { Open }, &workers);
    let icon = format!("{TRACKER}/page?body=%3Clink%20rel%3Dicon%20href%3D/icon-7%3E");
    let spaces = session.ok("spaces.list", json!({}))["spaces"].clone();
    let first =
        spaces.as_array().and_then(|spaces| spaces.iter().find(|space| space["space"] != other)).expect("the first Space")["space"].clone();
    for (index, space) in [first, other].iter().enumerate() {
        session.ok("tab.open", json!({ "url": icon, "space": space, "background": false }));
        let wanted = if EVERY_SPACE_ASKS_FOR_THE_ICON { index } else { 0 };
        eventually("the icon in each Space", || (web.seen("tracker.test/icon-7").len() > wanted).then_some(()));
    }
    let icons = web.seen("tracker.test/icon-7");
    let marked = icons.iter().any(|seen| ["cookie", "if-none-match", "referer"].iter().any(|name| seen.headers.contains_key(*name)));
    verdict("favicon store between Spaces", Blocked, if marked { Open } else { Blocked }, &icons);
    let theirs = print_of(&eval(&session, &away, &print));
    for part in ["canvas", "webgl", "audio"] {
        verdict(
            &format!("{part} fingerprint between Spaces"),
            Reduced,
            if own[part] == theirs[part] { Open } else { Reduced },
            &(&own, &theirs),
        );
    }
}

#[test]
fn list_rules_for_a_site_follow_it_into_its_frames() {
    const LIST: &str = "||news.test/only$domain=tracker.test\n||news.test/not$domain=~tracker.test\n||news.test/page$domain=shop.test\n||news.test/all\n@@||news.test/all$domain=tracker.test\n";
    const ASK: &str = "const ask = (path) => fetch('https://news.test/' + path).then(() => 'ok', () => 'blocked'); return (await Promise.all(['only', 'not', 'page', 'all'].map(ask))).join(' ')";
    let web = Web::start();
    let session = web.launch_with(|data| {
        std::fs::create_dir_all(data.join("filters")).expect("filters folder");
        std::fs::write(data.join("filters/easylist.txt"), LIST).expect("list");
    });
    eventually("the filter list", || (session.ok("shields.status", json!({}))["ready"] == json!(true)).then_some(()));
    let tab = page_at(&session, &format!("{SHOP}/page"));
    eventually("the list on the page", || (eval(&session, &tab, ASK) == json!("ok blocked blocked blocked")).then_some(()));
    assert_eq!(in_frame(&session, &tab, &format!("{TRACKER}/frame"), ASK), json!("blocked ok blocked ok"), "a frame");
    let blank = "const frame = document.createElement('iframe'); document.body.append(frame); return await frame.contentWindow.eval(run)";
    let run = json!(format!("(async () => {{ {ASK} }})()")).to_string();
    assert_eq!(eval(&session, &tab, &blank.replace("run", &run)), json!("ok blocked blocked blocked"), "an empty frame counts as its page");
    visit(&session, &tab, &format!("{TRACKER}/page"));
    assert_eq!(eval(&session, &tab, ASK), json!("blocked ok ok ok"), "the site itself");
}

fn bounced(session: &Session, tab: &str, through: &str, to: &str) -> Value {
    session.ok("navigate", json!({ "tab": tab, "url": format!("https://{through}/bounce?to={to}/page") }));
    eventually("the end of the bounce", || {
        let found = eval(session, tab, "return document.readyState === 'complete' && location.href");
        let id = found.as_str()?.strip_prefix(&format!("{to}/page?seen="))?.to_owned();
        Some(json!(id))
    })
}

#[cfg(target_os = "linux")]
fn forgotten(session: &Session, tab: &str, tracked: &Value) -> Value {
    eventually("a site only passed through to be cleared", || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        Some(bounced(session, tab, "tracker.test", NEWS)).filter(|later| later != tracked)
    })
}

#[cfg(target_os = "linux")]
#[test]
fn a_site_only_passed_through_forgets_the_person_within_the_hour() {
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, "https://login.test/page");
    let known = bounced(&session, &tab, "login.test", SHOP);
    let first = bounced(&session, &tab, "tracker.test", SHOP);
    let soon = bounced(&session, &tab, "tracker.test", NEWS);
    verdict("bounce tracking before the hour is over", Open, crosses(&first, &soon), &(&first, &soon));
    let later = forgotten(&session, &tab, &first);
    verdict("bounce tracking after it", Blocked, crosses(&first, &later), &(&first, &later));
    assert_eq!(bounced(&session, &tab, "login.test", NEWS), known, "a site the person opened keeps its sign-in");
}

#[cfg(target_os = "linux")]
fn kept_sites(session: &Session) -> Value {
    std::fs::read(session.data_file("kept-sites.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn listed_as_kept(session: &Session) -> Value {
    eventually("the sites with kept data", || {
        let kept = kept_sites(session);
        (kept["unsure"] == json!([]) && kept["sites"] != json!({})).then_some(kept)
    })
}

#[cfg(target_os = "linux")]
fn stays_signed_in(session: &Session, tab: &str, known: &Value) {
    assert_eq!(bounced(session, tab, "login.test", NEWS), *known, "the redirect finds the sign-in");
    std::thread::sleep(std::time::Duration::from_secs(4));
    assert_eq!(bounced(session, tab, "login.test", SHOP), *known, "the redirect did not cost the sign-in");
}

fn signed_in(session: &Session) -> (String, Value) {
    let tab = page_at(session, "https://login.test/page");
    let known = bounced(session, &tab, "login.test", SHOP);
    (tab, known)
}

#[test]
fn cookies_last_across_a_restart_unless_they_end_with_the_session() {
    let web = Web::start();
    let mut session = web.launch();
    let (tab, known) = signed_in(&session);
    let cookies = json!([{ "name": "lasting", "value": "1", "url": SHOP, "expires": 4_000_000_000_u64 }, { "name": "passing", "value": "1", "url": SHOP }]);
    session.ok("cookies.set", json!({ "cookies": cookies }));
    session.relaunch();
    assert_eq!(bounced(&session, &tab, "login.test", NEWS), known);
    let left = session.ok("cookies.get", json!({ "url": SHOP }))["cookies"].to_string();
    assert!(left.contains("lasting") && !left.contains("passing"), "{left}");
}

#[cfg(target_os = "linux")]
#[test]
fn clearing_the_history_and_restarting_keeps_a_sign_in_by_redirect() {
    for range in [json!({}), json!({ "since": "1h" }), json!({ "url": ["https://login.test/page"] })] {
        let web = Web::start();
        let mut session = web.launch();
        let (tab, known) = signed_in(&session);
        let tracked = bounced(&session, &tab, "tracker.test", SHOP);
        session.ok("history.clear", range);
        session.relaunch();
        let kept = listed_as_kept(&session);
        let space = session.ok("spaces.list", json!({}))["spaces"][0]["space"].clone();
        assert_eq!(kept["sites"], json!({ space.as_str().expect("a Space"): ["login.test"] }));
        stays_signed_in(&session, &tab, &known);
        forgotten(&session, &tab, &tracked);

        session.ok("site.data.clear", json!({ "origin": "login.test" }));
        assert_eq!(kept_sites(&session)["sites"], json!({}), "a cleared site leaves the list");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_history_that_is_off_or_cleared_on_exit_keeps_a_sign_in_by_redirect() {
    for (key, during, after) in [("privacy.record_history", false, true), ("privacy.clear_history_on_exit", true, false)] {
        let web = Web::start();
        let mut session = web.launch();
        session.ok("settings.set", json!({ "key": key, "value": during }));
        let (tab, known) = signed_in(&session);
        session.relaunch();
        assert_eq!(kept_sites(&session)["sites"], json!({}), "no site is listed while the history does not last");
        session.ok("settings.set", json!({ "key": key, "value": after }));
        listed_as_kept(&session);
        stays_signed_in(&session, &tab, &known);
        session.ok("data.clear", json!({ "types": ["cookies"] }));
        eventually("the list to be empty", || (kept_sites(&session)["sites"] == json!({})).then_some(()));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_private_space_leaves_no_list_of_its_sites() {
    let web = Web::start();
    let session = web.launch();
    let space = session.ok("space.create", json!({ "name": "Private", "ephemeral": true }))["space"].clone();
    let tab = session.ok("tab.open", json!({ "url": "https://login.test/page", "space": space, "background": false }))["tab"].clone();
    let tab = tab.as_str().expect("a tab").to_owned();
    bounced(&session, &tab, "login.test", SHOP);
    session.ok("settings.set", json!({ "key": "privacy.record_history", "value": false }));
    visit(&session, &tab, "https://login.test/page");
    session.ok("history.clear", json!({}));
    std::thread::sleep(std::time::Duration::from_secs(1));
    let written = std::fs::read_to_string(session.data_file("kept-sites.json")).unwrap_or_default();
    assert!(!written.contains("login.test") && !written.contains(space.as_str().expect("a Space")), "{written}");
}

#[test]
fn decorated_links_and_cloaked_hosts_say_nothing_about_other_sites() {
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page"));
    let decorated = format!("{NEWS}/page?utm_source=shop&fbclid=person7&gclid=person7&item=1");
    eval(&session, &tab, &format!("setTimeout(() => {{ location.href = {}; }}, 0)", json!(decorated)));
    let arrived = eventually("the decorated link", || {
        let found = eval(&session, &tab, "document.readyState === 'complete' && location.href");
        found.as_str().filter(|url| url.starts_with(NEWS)).map(str::to_owned)
    });
    let sent = web.seen("person7").iter().any(|seen| seen.url.starts_with(NEWS));
    verdict(
        "link decoration with known names",
        LINKS_OPENED_BY_A_SCRIPT,
        if sent || arrived.contains("person7") { Open } else { Blocked },
        &arrived,
    );
    assert!(arrived.contains("item=1"), "{arrived}");
    let private = bounced(&session, &tab, "tracker.test", NEWS);
    verdict("link decoration with a private name", Open, if private.is_string() { Open } else { Blocked }, &private);

    visit(&session, &tab, &format!("{SHOP}/page"));
    let ask = "return await (await fetch(url, { credentials: 'include', mode: 'no-cors' })).type";
    let ask = |tab: &str, host: &str| eval(&session, tab, &ask.replace("url", &json!(format!("https://{host}/identify")).to_string()));
    ask(&tab, "metrics.shop.test");
    ask(&tab, "metrics.shop.test");
    let known = web.seen("metrics.shop.test/identify").iter().filter(|seen| seen.headers.contains_key("cookie")).count();
    visit(&session, &tab, &format!("{NEWS}/page"));
    ask(&tab, "metrics.shop.test");
    let crossed = web.seen("metrics.shop.test/identify").iter().filter(|seen| seen.headers.contains_key("cookie")).count() > known;
    verdict("CNAME cloaking", Reduced, if crossed || known == 0 { Open } else { Reduced }, &(known, crossed));
}

#[test]
fn a_page_learns_only_common_facts_about_the_machine() {
    const ABSENT: &str = "return ['getBattery', 'connection', 'deviceMemory', 'gpu', 'usb', 'bluetooth', 'hid', 'keyboard'].filter((name) => name in navigator).concat('queryLocalFonts' in window ? ['fonts'] : [])";
    const GLASS: &str =
        "const gl = document.createElement('canvas').getContext('webgl'); if (!gl) return 'no graphics'; const more = gl.getExtension('WEBGL_debug_renderer_info');
        return [gl.getParameter(gl.RENDERER), gl.getParameter(more.UNMASKED_RENDERER_WEBGL)].join()";
    const CLOCK: &str = "const seen = new Set(); while (seen.size < 5) seen.add(performance.now()); const all = [...seen]; return Math.min(...all.slice(1).map((time, index) => Math.round((time - all[index]) * 1000) / 1000))";
    const FONTS: &str = "const pen = document.createElement('canvas').getContext('2d'); const width = (font) => { pen.font = '40px ' + font; return pen.measureText('mmmwwwlli').width; };
        return ['DejaVu Sans', 'Liberation Sans', 'Noto Sans', 'Ubuntu', 'Cantarell'].filter((name) => width(`'${name}', monospace`) !== width('monospace')).length";
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page"));
    let read = |js: &str| eval(&session, &tab, js);
    let absent = read(ABSENT);
    verdict("battery, network, memory and device interfaces", DEVICE_INTERFACES, if absent == json!([]) { Blocked } else { Open }, &absent);
    let devices = read(
        "return navigator.mediaDevices ? (await navigator.mediaDevices.enumerateDevices()).filter((device) => device.label || device.deviceId).length : 0",
    );
    verdict("media devices before a permission", Blocked, if devices == json!(0) { Blocked } else { Open }, &devices);
    let glass = read(GLASS);
    verdict("graphics card name", GRAPHICS_CARD, if glass == json!("WebKit WebGL,Apple GPU") { Blocked } else { Open }, &glass);
    let clock = read(CLOCK);
    verdict("clock", CLOCK_STEP, if clock.as_f64().is_some_and(|step| step >= 1.0) { Reduced } else { Open }, &clock);
    let screen = read("return [screen.width, screen.height].join()");
    verdict(
        "screen size",
        Open,
        if screen.as_str().is_some_and(|screen| TEST_SCREEN.is_none_or(|known| screen == known)) { Open } else { Reduced },
        &screen,
    );
    let zone = read("return Intl.DateTimeFormat().resolvedOptions().timeZone");
    verdict("time zone", Open, if zone.is_string() { Open } else { Reduced }, &zone);
    let fonts = read(FONTS);
    println!("installed fonts: open, {fonts} of 5 told apart");
}

#[test]
fn a_site_with_protection_switched_off_runs_unchanged() {
    let web = Web::start();
    let session = web.launch();
    let run = format!("{DRAW}{PRINT}");
    let decorated = format!("{TRACKER}/page?fbclid=person7&item=1");
    let link = encoded(&format!("<a id=out target=_self href='{decorated}'>out</a>"));
    let page = |site: &str| format!("{site}/page?body={link}");
    let register = "return await navigator.serviceWorker.register('/service.js').then(() => 'started', (error) => error.name)";
    let click = "const link = document.getElementById('out'); link.addEventListener('click', (event) => event.preventDefault()); link.click(); return link.href";
    for site in ["shop.test", "login.test"] {
        session.ok("shields.site", json!({ "site": site, "state": "down" }));
    }
    let [shop, login, news] = [SHOP, "https://login.test", NEWS].map(|site| page_at(&session, &page(site)));
    let [first, second, kept] = [&shop, &login, &news].map(|tab| print_of(&eval(&session, tab, &run)));
    assert_eq!(first, second, "without protection every site reads the same values");
    assert_ne!(first["canvas"], kept["canvas"], "other sites stay protected");
    if cfg!(any(target_os = "linux", target_os = "windows")) {
        assert_eq!(eval(&session, &shop, click), json!(decorated), "links stay as the site wrote them");
        assert_eq!(eval(&session, &news, click), json!(format!("{TRACKER}/page?item=1")), "links on other sites are cleaned");
    }
    let frame = format!("{TRACKER}/frame");
    assert_eq!(in_frame(&session, &shop, &frame, register), json!("started"), "a frame may start its worker");
    session.ok("shields.site", json!({ "site": "shop.test", "state": "up" }));
    visit(&session, &shop, &page(SHOP));
    assert_ne!(print_of(&eval(&session, &shop, &run))["canvas"], second["canvas"], "protection is back");
}

#[test]
fn a_payment_through_a_bank_and_back_works() {
    let web = Web::start();
    let session = web.launch();
    let bank = "https://login.test";
    let form = encoded(&format!("<form id=pay method=post action='{bank}/bounce?to={SHOP}/page'><input name=card value=4242></form>"));
    let tab = page_at(&session, &format!("{SHOP}/page?body={form}"));
    let framed =
        "document.cookie = 'step=1; Secure; SameSite=None'; const sent = await fetch('/headers', { method: 'POST', body: 'card=4242' });
        const heard = await sent.json(); sessionStorage.paid = 'yes'; return [sent.status, heard.origin, sessionStorage.paid].join()";
    assert_eq!(in_frame(&session, &tab, &format!("{bank}/frame"), framed), json!("200,https://login.test,yes"), "the frame of the bank");
    eval(&session, &tab, "sessionStorage.basket = 'orb'; setTimeout(() => document.getElementById('pay').submit(), 0)");
    let back = eventually("the way back from the bank", || {
        let found = eval(
            &session,
            &tab,
            "return document.readyState === 'complete' && location.search.startsWith('?seen=') && sessionStorage.basket",
        );
        found.as_str().map(str::to_owned)
    });
    assert_eq!(back, "orb", "the shop still knows the basket");
    let asked = web.seen("login.test/bounce");
    assert_eq!(asked[0].headers.get("origin").map(String::as_str), Some(SHOP), "the bank learns which shop sent the person: {asked:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_fresh_start_asks_only_for_its_lists() {
    let asked: Arc<Mutex<std::collections::BTreeSet<String>>> = Arc::default();
    let kept = Arc::clone(&asked);
    let port = listen(move |mut client| {
        if let Some((_, target, _)) = head(&mut client) {
            kept.lock().unwrap_or_else(PoisonError::into_inner).insert(target);
        }
    });
    let proxy = format!("http://127.0.0.1:{port}");
    let everything = [("https_proxy", proxy.as_str()), ("http_proxy", &proxy), ("no_proxy", ""), ("ORBWEAVE_FILTER_DOWNLOADS", "on")];
    let session = Session::launch_with(&everything, |_| {});
    let expected = ["easylist.to:443", "malware-filter.gitlab.io:443"].map(str::to_owned);
    let asked = || asked.lock().unwrap_or_else(PoisonError::into_inner).clone();
    eventually("the filter lists to be asked for", || (asked().len() >= expected.len()).then_some(()));
    session.open("about:blank");
    std::thread::sleep(std::time::Duration::from_secs(5));
    assert_eq!(asked(), std::collections::BTreeSet::from(expected));
}

fn encoded(html: &str) -> String {
    html.bytes().map(|byte| if byte.is_ascii_alphanumeric() { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
}

#[cfg(target_os = "linux")]
fn newest_tab(session: &Session, before: &[Value]) -> String {
    eventually("the new tab", || {
        let tab = browse::user_tabs(session).into_iter().find(|tab| before.iter().all(|old| old["tab"] != tab["tab"]))?;
        tab["tab"].as_str().map(str::to_owned)
    })
}

#[cfg(target_os = "linux")]
#[test]
fn the_shared_cache_is_open_until_a_person_separates_it() {
    let web = Web::start();
    let session = web.launch();
    let shop = page_at(&session, &format!("{SHOP}/page"));
    let news = page_at(&session, &format!("{NEWS}/page"));
    for (vector, path) in [("HTTP cache with default settings", "cached"), ("ETag with default settings", "tagged")] {
        let [first, second] = [&shop, &news].map(|tab| fetched(&session, tab, &format!("{TRACKER}/{path}")));
        verdict(vector, Open, crosses(&first, &second), &(&first, &second));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_forced_https_address_marks_nobody_on_another_site() {
    let web = Web::start();
    let session = web.launch();
    let shop = page_at(&session, &format!("{SHOP}/page"));
    assert_eq!(fetched(&session, &shop, "https://ads.tracker.test/pin"), json!("pinned"));
    let plain = page_at(&session, "http://plain.test/page");
    let marked = fetched(&session, &plain, "http://ads.tracker.test/scheme");
    let clean = fetched(&session, &plain, "http://metrics.shop.test/scheme");
    assert_eq!(clean, json!("http"), "a plain request stays plain");
    verdict("HSTS", Blocked, if marked == clean { Blocked } else { Open }, &(&marked, &clean));
    let own = page_at(&session, "https://ads.tracker.test/page");
    assert_eq!(fetched(&session, &own, "https://ads.tracker.test/pin"), json!("pinned"));
    let pinned = fetched(&session, &plain, "http://ads.tracker.test/scheme");
    verdict("HSTS set during a visit to the tracker", Blocked, if pinned == clean { Blocked } else { Open }, &(&pinned, &clean));
    session.ok("settings.set", json!({ "key": "privacy.https_upgrade", "value": false }));
    for (host, scheme) in [("metrics.shop.test", "http"), ("ads.tracker.test", "https")] {
        session.ok("navigate", json!({ "tab": own, "url": format!("http://{host}/scheme") }));
        let expected = json!(format!("{scheme}://{host}/scheme {scheme}"));
        eventually("the pinned site itself", || {
            (eval(&session, &own, "location.href + ' ' + document.body.innerText") == expected).then_some(())
        });
    }
}

#[cfg(target_os = "linux")]
#[test]
fn pings_and_beacons_name_only_the_site() {
    let web = Web::start();
    let session = web.launch();
    let own = page_at(&session, &format!("{TRACKER}/page"));
    fetched(&session, &own, &format!("{TRACKER}/identify"));
    let body = encoded("<a id=out href='#there' ping='https://tracker.test/ping'>out</a>");
    let address = format!("{SHOP}/page?order=person7&body={body}");
    let tab = page_at(&session, &address);
    session.ok("click", json!({ "tab": tab, "target": "css:#out" }));
    eval(&session, &tab, "navigator.sendBeacon('https://tracker.test/beacon', 'left')");
    eval(&session, &tab, "fetch('https://tracker.test/lasting', { keepalive: true, mode: 'no-cors', credentials: 'include' }); return 0");
    assert_eq!(eval(&session, &tab, "location.hash"), json!("#there"), "the link still works");
    for (vector, path) in [("beacon", "test/beacon"), ("request that outlives its page", "test/lasting")] {
        let seen = eventually(vector, || web.seen(path).first().cloned());
        assert!(!seen.headers.contains_key("cookie"), "{vector}: {seen:?}");
        let told = seen.headers.values().any(|value| value.contains("person7"));
        verdict(vector, Reduced, if told { Open } else { Reduced }, &seen);
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    let pings = web.seen("test/ping");
    verdict("link ping", Blocked, if pings.is_empty() { Blocked } else { Open }, &pings);
}

#[cfg(target_os = "linux")]
#[test]
fn a_tab_opened_by_a_page_carries_nothing_along() {
    let web = Web::start();
    let session = web.launch();
    let script = format!(
        "sessionStorage.id = 'person7'; document.getElementById('open').onclick = () => {{ window.open('{TRACKER}/page', 'person7'); }};
         document.getElementById('own').onclick = () => {{ window.open('{SHOP}/page?own', 'person7'); }};"
    );
    let body = encoded(&format!(
        "<button id=open>open</button><button id=own>own</button><a id=named target=person7 rel=opener href='{TRACKER}/page?named'>named</a><script>{script}</script>"
    ));
    let tab = page_at(&session, &format!("{SHOP}/page?order=person7&body={body}"));
    for (vector, button) in
        [("pop-up of another site", "css:#open"), ("pop-up of the same site", "css:#own"), ("named link of another site", "css:#named")]
    {
        let before = browse::user_tabs(&session);
        session.ok("click", json!({ "tab": tab, "target": button }));
        let opened = newest_tab(&session, &before);
        let carried = eventually("the opened page", || {
            let found = eval(
                &session,
                &opened,
                "return document.readyState === 'complete' && location.protocol === 'https:' && JSON.stringify([window.name, !!window.opener, sessionStorage.id ?? '', document.referrer])",
            );
            found.as_str().map(str::to_owned)
        });
        let clean = !carried.contains("person7") && !carried.contains("true");
        verdict(vector, Blocked, if clean { Blocked } else { Open }, &carried);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_site_icon_tells_only_whether_it_was_shown_before() {
    let web = Web::start();
    let session = web.launch();
    let icon = format!("{TRACKER}/icon.svg");
    let link = encoded(&format!("<link rel=icon href='{icon}'>"));
    page_at(&session, &format!("{SHOP}/page?body={link}"));
    eventually("the icon of the first site", || web.seen(&icon).first().cloned());
    std::thread::sleep(std::time::Duration::from_secs(1));
    let first = web.seen(&icon).len();
    page_at(&session, &format!("{NEWS}/page?body={link}"));
    std::thread::sleep(std::time::Duration::from_secs(3));
    let asked = web.seen(&icon);
    let marked = asked.iter().any(|seen| ["cookie", "if-none-match", "referer"].iter().any(|name| seen.headers.contains_key(*name)));
    assert!(!marked, "{asked:?}");
    verdict("favicon cache between sites", Open, if asked.len() > first { Blocked } else { Open }, &asked);
}

#[cfg(target_os = "linux")]
#[test]
fn a_password_in_an_address_does_not_follow_a_person() {
    const LOAD: &str =
        "const image = new Image(); await new Promise((done) => { image.onload = image.onerror = done; image.src = address; }); return 0";
    let web = Web::start();
    let session = web.launch();
    let load = |tab: &str, address: &str| eval(&session, tab, &LOAD.replace("address", &json!(address).to_string()));
    let shop = page_at(&session, &format!("{SHOP}/page"));
    load(&shop, "https://person7:x@tracker.test/challenge?planted");
    let news = page_at(&session, &format!("{NEWS}/page"));
    load(&news, &format!("{TRACKER}/challenge?read"));
    let sent = web.seen("challenge?read");
    assert!(!sent.is_empty(), "the second request arrived");
    let known = sent.iter().any(|seen| seen.headers.contains_key("authorization"));
    verdict("HTTP sign-in planted by an address", Blocked, if known { Open } else { Blocked }, &(web.seen("challenge?planted"), sent));

    let plant = "const ask = new XMLHttpRequest(); ask.open('GET', '/challenge?framed', true, 'person7', 'x'); await new Promise((done) => { ask.onloadend = done; ask.send(); }); return ask.status";
    let planted = in_frame(&session, &shop, &format!("{TRACKER}/frame"), plant);
    let read = in_frame(&session, &news, &format!("{TRACKER}/frame"), "return (await fetch('/challenge?again')).status");
    let sent = web.seen("challenge?again");
    let known = sent.iter().any(|seen| seen.headers.contains_key("authorization"));
    verdict("HTTP sign-in planted by a frame", Blocked, if known { Open } else { Blocked }, &(planted, read, sent));

    let own = page_at(&session, "https://example.com/page");
    load(&own, "https://person7:x@accounts.example.com/challenge?own");
    let own = web.seen("challenge?own");
    assert!(own.iter().any(|seen| seen.headers.contains_key("authorization")), "a site may still sign in to itself: {own:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_page_cannot_read_the_addresses_of_the_machine() {
    const ASK: &str = "if (!window.RTCPeerConnection) return 'none'; const line = new RTCPeerConnection({ iceServers: [] }); line.createDataChannel('x'); const found = [];
        line.onicecandidate = (event) => { if (event.candidate) found.push(event.candidate.candidate); }; await line.setLocalDescription(await line.createOffer());
        await new Promise((done) => setTimeout(done, 2000)); return found.join('\\n') || 'none'";
    let web = Web::start();
    let session = web.launch();
    let tab = page_at(&session, &format!("{SHOP}/page"));
    let found = eval(&session, &tab, ASK);
    let hidden = found.as_str().is_some_and(|text| text == "none" || text.lines().all(|line| line.contains(".local ")));
    verdict("WebRTC addresses", Blocked, if hidden { Blocked } else { Open }, &found);
}

#[test]
fn ordinary_pages_keep_working() {
    let web = Web::start();
    let session = web.launch();
    let form = "%3Cform%20action%3D/headers%20method%3Dpost%3E%3Cinput%20name%3Dq%20value%3Dorb%3E%3Cbutton%3ESend%3C/button%3E%3C/form%3E";
    let tab = page_at(&session, &format!("{SHOP}/page?body={form}"));
    let read = |js: &str| eval(&session, &tab, js);
    let game = "const canvas = document.createElement('canvas'); canvas.width = canvas.height = 64; const pen = canvas.getContext('2d');
        const put = pen.createImageData(64, 64); for (let at = 0; at < put.data.length; at += 4) put.data.set([200, 100, 50, 255], at); pen.putImageData(put, 0, 0);
        const same = pen.getImageData(0, 0, 64, 64).data.every((byte, at) => byte === put.data[at]);
        for (let id = 0; id < 8; id += 1) { pen.fillStyle = `rgb(${id * 7}, ${id * 3 + 1}, ${id})`; pen.fillRect(id * 8, 0, 8, 8); }
        const picked = Array.from({ length: 8 }, (_, id) => pen.getImageData(id * 8, 0, 1, 1).data[2]);
        return JSON.stringify([same, picked])";
    assert_eq!(read(game), json!("[true,[0,1,2,3,4,5,6,7]]"), "a canvas game reads its own colours");
    let saved = "const canvas = document.createElement('canvas'); canvas.width = canvas.height = 40; const pen = canvas.getContext('2d'); pen.fillStyle = '#123456'; pen.fillRect(0, 0, 40, 40);
        const blob = await new Promise((done) => canvas.toBlob(done)); const map = await createImageBitmap(blob); pen.drawImage(map, 0, 0); return [...pen.getImageData(5, 5, 1, 1).data].join()";
    assert_eq!(read(saved), json!("18,52,86,255"), "a drawing is saved exactly");
    let map = "const canvas = document.createElement('canvas'); canvas.width = canvas.height = 32; const pen = canvas.getContext('2d');
        await Promise.all([0, 1, 2, 3].map(async (tile) => { const image = new Image(); image.crossOrigin = 'anonymous'; image.src = `https://news.test/tile.svg?${tile}`; await image.decode(); pen.drawImage(image, (tile % 2) * 16, (tile >> 1) * 16); }));
        return [...pen.getImageData(20, 20, 1, 1).data].join()";
    assert_eq!(read(map), json!("51,102,153,255"), "a map draws tiles of another site");
    let drawn = "const canvas = document.createElement('canvas'); const surface = canvas.transferControlToOffscreen();
        const worker = new Worker(URL.createObjectURL(new Blob(['\"use strict\"; onmessage = ({ data }) => { const pen = data.getContext(\"2d\"); pen.fillRect(0, 0, 9, 9); postMessage(\"drawn\"); };'])));
        return await new Promise((done) => { worker.onmessage = (event) => done(event.data); worker.onerror = (event) => done(event.message); worker.postMessage(surface, [surface]); })";
    assert_eq!(read(drawn), json!("drawn"), "a worker draws for its page");
    let video = "const canvas = document.createElement('canvas'); canvas.width = canvas.height = 64; const pen = canvas.getContext('2d'); let turn = 0;
        const paint = setInterval(() => { pen.fillStyle = (turn += 1) % 2 ? '#f00' : '#00f'; pen.fillRect(0, 0, 64, 64); }, 30);
        const video = document.createElement('video'); video.muted = true; video.srcObject = canvas.captureStream(20); document.body.append(video); await video.play();
        await new Promise((done) => { video.ontimeupdate = done; }); clearInterval(paint); return video.videoWidth";
    assert_eq!(read(video), json!(64), "a video plays");
    let sign_in = "const frame = document.createElement('iframe'); return JSON.stringify(await inFrame('https://login.test/frame', `sessionStorage.token = 'signed'; localStorage.person = 'orb'; return [sessionStorage.token, localStorage.person, await fetch('/headers').then((found) => found.status)]`))";
    assert_eq!(read(sign_in), json!(r#"["signed","orb",200]"#), "a sign-in frame hands its answer to the page");
    read("document.querySelector('button').click()");
    eventually("the form to arrive", || {
        let found = eval(&session, &tab, "location.pathname + document.body.innerText.includes('shop.test')");
        (found == json!("/headerstrue")).then_some(())
    });
    let back = bounced(&session, &tab, "login.test", SHOP);
    assert_eq!(back, bounced(&session, &tab, "login.test", SHOP), "a sign-in by redirect keeps its session");
}
