mod browse;
mod support;

use std::sync::{Arc, Mutex, PoisonError};

use browse::{Session, eventually};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

const SETTINGS: [&str; 4] = ["privacy.block_third_party_cookies", "privacy.safe_browsing", "privacy.trim_referrer", "general.spell_check"];

const CROSS_SITE: &str = if cfg!(target_os = "windows") { "; SameSite=None; Secure" } else { "" };

#[derive(Debug, Clone)]
struct Visit {
    path: String,
    referrer: String,
}

struct Recorder {
    server: Server,
    visits: Arc<Mutex<Vec<Visit>>>,
}

fn page(headers: &[(&str, &str)], head: &str, body: &str) -> Response {
    let html = format!("<!doctype html><html><head><meta charset=\"utf-8\">{head}</head><body>{body}</body></html>");
    let response = Response::new(200).header("Content-Type", "text/html; charset=utf-8").header("Cache-Control", "no-store");
    headers.iter().fold(response, |response, (name, value)| response.header(*name, *value)).body(html.into_bytes())
}

const AUTOPLAY_SCRIPT: &str = include_str!("../src/commands/env/js/autoplay.js");
const SHIELDED_SCRIPT: &str = include_str!("../src/commands/env/js/shielded.js");
const WEBRTC_SCRIPT: &str = include_str!("../src/commands/env/js/webrtc.js");
const MEDIA: &str = "for (const kind of ['audible', 'muted']) { const media = document.createElement('video'); media.src = '/tone.wav'; media.muted = kind === 'muted'; document.body.append(media); media.play().then(() => 'played', (error) => error.name).then((result) => { document.documentElement.dataset[kind] = result; }); }";
#[cfg(target_os = "linux")]
const PLAYERS: &str = "Array.from(document.querySelectorAll('video'), (media) => ['muted', 'paused', 'readyState', 'networkState', 'currentTime'].map((key) => key + ' ' + media[key]).concat(media.error ? media.error.message : 'no error').join(', ')).join('; ')";
const FAKE_CALLS: &str = "window.RTCPeerConnection = class RTCPeerConnection { constructor(given) { this.given = given; } setConfiguration(given) { this.given = given; } getConfiguration() { return this.given; } }";

fn tone() -> Vec<u8> {
    let rate = 8000u32;
    let samples: Vec<u8> = (0..rate * 2).map(|index| if index / 10 % 2 == 0 { 90 } else { 166 }).collect();
    let size = samples.len() as u32;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(rate.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend([1, 0, 8, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(samples);
    wav
}

fn lax_meta(policy: &str) -> String {
    format!("<meta name=\"referrer\" content=\"{policy}\">")
}

impl Recorder {
    fn start() -> Recorder {
        let visits: Arc<Mutex<Vec<Visit>>> = Arc::default();
        let log = Arc::clone(&visits);
        let router = Router::new()
            .get("/from/{kind}", |req: Request, ex: &mut Exchange<'_>| {
                let other = format!("http://localhost:{}", req.header("host").and_then(|host| host.rsplit(':').next()).unwrap_or_default());
                let kind = req.param("kind").unwrap_or_default();
                let link = |extra: &str| {
                    format!(
                        "<a id=\"out\" href=\"{other}/seen/{kind}\"{extra}>Out</a><a id=\"near\" href=\"/seen/near-{kind}\"{extra}>Near</a>"
                    )
                };
                ex.respond(match kind {
                    "meta" => page(&[], &lax_meta("unsafe-url"), &link("")),
                    "header" => page(&[("Referrer-Policy", "no-referrer-when-downgrade")], "", &link("")),
                    "attribute" => page(&[], "", &link(" referrerpolicy=\"unsafe-url\"")),
                    "script" => {
                        let script = format!("<script>if (location.search) location.href = '{other}/seen/script';</script>");
                        page(&[], &format!("{}{script}", lax_meta("unsafe-url")), "")
                    }
                    "strict-header" => page(&[("Referrer-Policy", "no-referrer")], "", &link("")),
                    "strict-meta" => page(&[("Referrer-Policy", "unsafe-url")], &lax_meta("no-referrer"), &link("")),
                    _ => page(&[], "", &link("")),
                })
            })
            .get("/embed/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let port = req.header("host").and_then(|host| host.rsplit(':').next()).unwrap_or_default().to_owned();
                let name = req.param("name").unwrap_or_default();
                ex.respond(page(&[], "", &format!("<iframe src=\"http://localhost:{port}/seen/{name}\"></iframe>")))
            })
            .get("/editor", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(page(
                    &[],
                    "<style>body{margin:0}#text{font-size:40px;caret-color:transparent;outline:none}</style>",
                    "<div id=\"text\" contenteditable></div>",
                ))
            })
            .get("/notice", |_req: Request, ex: &mut Exchange<'_>| {
                let head = "<style>.consent-wall{display:block}</style><script src=\"/consent-kit.js\"></script>";
                ex.respond(page(&[], head, "<div class=\"consent-wall\">cookies?</div>"))
            })
            .get("/consent-kit.js", |_req: Request, ex: &mut Exchange<'_>| {
                let script = b"document.documentElement.dataset.consent = 'loaded';".to_vec();
                ex.respond(Response::new(200).header("Content-Type", "text/javascript").body(script))
            })
            .get("/tone.wav", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(200).header("Content-Type", "audio/wav").body(tone()))
            })
            .get("/media", |_req: Request, ex: &mut Exchange<'_>| ex.respond(page(&[], "", &format!("<script>{MEDIA}</script>"))))
            .get("/media-script", |_req: Request, ex: &mut Exchange<'_>| {
                let body = format!("<script>{AUTOPLAY_SCRIPT}({{}})</script><script>{MEDIA}</script>");
                ex.respond(page(&[], "", &body))
            })
            .get("/calls", |_req: Request, ex: &mut Exchange<'_>| {
                let body = format!("<script>{FAKE_CALLS}</script><script>{WEBRTC_SCRIPT}({{\"iceTransportPolicy\":\"relay\"}})</script>");
                ex.respond(page(&[], "", &body))
            })
            .get("/shielded", |_req: Request, ex: &mut Exchange<'_>| {
                let check = |site: &str| format!("{SHIELDED_SCRIPT}({{\"off\":[\"{site}\"]}})");
                let script = format!("document.title = [{}, {}].join()", check("127.0.0.1"), check("example.com"));
                ex.respond(page(&[], &format!("<script>{script}</script>"), ""))
            })
            .get("/remember", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(page(
                    &[("Set-Cookie", "signed=synthetic; Path=/; Max-Age=3600")],
                    "",
                    "<script>localStorage.setItem('signed', 'synthetic')</script>",
                ))
            })
            .get("/plain", |_req: Request, ex: &mut Exchange<'_>| ex.respond(page(&[], "", "<p>plain</p>")))
            .get("/seen/{name}", move |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or_default().to_owned();
                let cookie = format!("{name}=synthetic; Path=/{CROSS_SITE}");
                let visit = Visit { path: name, referrer: req.header("referer").unwrap_or_default().to_owned() };
                log.lock().unwrap_or_else(PoisonError::into_inner).push(visit);
                ex.respond(page(&[("Set-Cookie", &cookie)], "", "<p>seen</p>"))
            });
        let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the recording server");
        Recorder { server, visits }
    }

    fn origin(&self) -> String {
        format!("http://{}", self.server.local_addr())
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin())
    }

    fn next(&self, name: &str) -> Visit {
        eventually(&format!("a request for {name}"), || {
            let mut visits = self.visits.lock().unwrap_or_else(PoisonError::into_inner);
            let index = visits.iter().position(|visit| visit.path == name)?;
            let visit = visits.remove(index);
            visits.clear();
            Some(visit)
        })
    }
}

fn eval(session: &Session, tab: &str, js: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone()
}

fn visit(session: &Session, tab: &str, url: &str) {
    session.ok("navigate", json!({ "tab": tab, "url": url }));
    eventually(url, || (eval(session, tab, "document.readyState + ' ' + location.href") == json!(format!("complete {url}"))).then_some(()));
}

fn set(session: &Session, key: &str, value: bool) {
    assert_eq!(session.ok("settings.set", json!({ "key": key, "value": value }))["value"], json!(value));
}

fn state(session: &Session, key: &str) -> Value {
    let status = session.ok("shields.status", json!({}));
    let protections = status["protections"].as_array().cloned().unwrap_or_default();
    protections.into_iter().find(|entry| entry["setting"] == json!(key)).unwrap_or_else(|| panic!("{key} is missing in {status}"))["state"]
        .clone()
}

fn expected_state(key: &str, on: bool) -> &'static str {
    match key {
        "privacy.block_third_party_cookies" if cfg!(target_os = "macos") => "fixed_on",
        "privacy.safe_browsing" if !cfg!(target_os = "macos") => "unsupported",
        "general.spell_check" if cfg!(windows) => "unsupported",
        "privacy.webrtc" if cfg!(target_os = "linux") => "fixed_on",
        _ if on => "on",
        _ => "off",
    }
}

#[test]
fn protections_are_settings_with_an_honest_status() {
    let session = Session::launch();
    for key in SETTINGS {
        assert_eq!(session.ok("settings.get", json!({ "key": key }))["value"], json!(true), "{key}");
        assert_eq!(state(&session, key), json!(expected_state(key, true)), "{key}");
        set(&session, key, false);
        assert_eq!(session.ok("settings.get", json!({ "key": key }))["value"], json!(false), "{key}");
        assert_eq!(state(&session, key), json!(expected_state(key, false)), "{key}");
        session.ok("settings.reset", json!({ "key": key }));
        assert_eq!(state(&session, key), json!(expected_state(key, true)), "{key}");
    }
}

#[test]
fn lax_pages_send_only_their_origin_to_other_sites() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let parked = [session.open(&recorder.url("/plain")), session.open(&recorder.url("/plain"))];
    let origin = format!("{}/", recorder.origin());
    let address = |kind: &str| recorder.url(&format!("/from/{kind}?private=1"));
    let click = |tab: &str, link: &str| eval(&session, tab, &format!("setTimeout(() => document.getElementById('{link}').click(), 50); 0"));
    let follow = |kind: &str, link: &str, seen: &str| {
        let opened = session.call("tab.open", json!({ "url": address(kind), "background": false }));
        if kind != "script" {
            click(opened.expect("the tab")["tab"].as_str().expect("tab id"), link);
        }
        recorder.next(seen).referrer
    };

    for kind in ["default", "meta", "header", "attribute", "script"] {
        assert_eq!(follow(kind, "out", kind), origin, "{kind}");
    }
    for kind in ["strict-header", "strict-meta"] {
        assert_eq!(follow(kind, "out", kind), "", "{kind} stays stricter");
    }
    for kind in ["default", "meta", "header", "attribute"] {
        assert_eq!(follow(kind, "near", &format!("near-{kind}")), address(kind), "{kind} keeps the full address on its own site");
    }

    set(&session, "privacy.trim_referrer", false);
    for kind in ["meta", "header", "attribute", "script"] {
        assert_eq!(follow(kind, "out", kind), address(kind), "{kind} decides for itself once the setting is off");
    }
    assert_eq!(follow("strict-header", "out", "strict-header"), "");
    visit(&session, &parked[0], &address("meta"));
    click(&parked[0], "out");
    assert_eq!(recorder.next("meta").referrer, address("meta"), "an open tab stops trimming at its next load");

    set(&session, "privacy.trim_referrer", true);
    visit(&session, &parked[1], &address("meta"));
    click(&parked[1], "out");
    assert_eq!(recorder.next("meta").referrer, origin, "an open tab trims again at its next load");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn third_party_cookies_follow_the_setting_in_open_tabs() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/plain"));
    let stored = |name: &str| {
        visit(&session, &tab, &recorder.url(&format!("/embed/{name}")));
        recorder.next(name);
        visit(&session, &tab, &recorder.url("/plain"));
        let found = session.ok("cookies.get", json!({ "domain": "localhost", "names": [name] }));
        found["cookies"].as_array().is_some_and(|cookies| !cookies.is_empty())
    };

    assert!(!stored("default"), "an embedded site stores nothing by default");
    set(&session, "privacy.block_third_party_cookies", false);
    assert!(stored("allowed"), "it can once the setting is off");
    set(&session, "privacy.block_third_party_cookies", true);
    assert!(!stored("blocked"), "it is blocked again without a restart");
}

#[cfg(target_os = "linux")]
#[test]
fn misspelled_words_are_marked_while_spell_check_is_on() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/plain"));
    let typed = |name: &str| {
        visit(&session, &tab, &recorder.url("/plain"));
        visit(&session, &tab, &recorder.url("/editor"));
        eval(
            &session,
            &tab,
            "document.getElementById('text').focus(); for (const letter of 'wrlldq tsetx ') document.execCommand('insertText', false, letter)",
        );
        std::thread::sleep(std::time::Duration::from_secs(1));
        let output = session.scratch(name);
        session.ok("screenshot", json!({ "tab": tab, "format": "png", "output": output }));
        std::fs::read(&output).expect("the screenshot")
    };

    let marked = typed("on.png");
    set(&session, "general.spell_check", false);
    let plain = typed("off.png");
    assert!(marked != plain, "the marks disappear");
    assert!(typed("still-off.png") == plain, "the page looks the same while the setting is off");
    set(&session, "general.spell_check", true);
    assert!(typed("on-again.png") == marked, "the marks come back without a restart");
}

#[test]
fn clicked_redirector_links_open_their_destination() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/plain"));
    let config = json!({ "names": ["track"], "prefixes": [], "redirectors": [["hop.test", "/out", "to"], ["any.test", "", "next"]] });
    let source = include_str!("../src/commands/env/js/links.js").trim_end();
    let rewritten = |href: &str| {
        let js = format!(
            "{source}({config}); const link = document.createElement('a'); link.href = {}; document.body.append(link); link.addEventListener('click', (event) => event.preventDefault()); link.click(); return link.href;",
            json!(href)
        );
        visit(&session, &tab, &recorder.url("/plain"));
        eval(&session, &tab, &js)
    };

    let kept = [
        "https://hop.test/out?to=javascript:alert(1)",
        "https://hop.test/other?to=https://a.test/",
        "https://hop.test.evil.test/out?to=https://a.test/",
    ];
    for href in kept {
        assert_eq!(rewritten(href), json!(href));
    }
    for (href, destination) in [
        ("https://www.hop.test/out?id=1&to=https%3A%2F%2Fshop.test%2Fitem%3Fid%3D7%26track%3Dx%23part", "https://shop.test/item?id=7#part"),
        ("https://any.test/t3_abc?next=http%3A%2F%2Fa.test%2F", "http://a.test/"),
        ("https://hop.test/out?to=https%3A%2F%2Fany.test%2F%3Fnext%3Dhttps%253A%252F%252Fa.test%252F", "https://a.test/"),
    ] {
        assert_eq!(rewritten(href), json!(destination), "{href}");
    }
}

fn choose(session: &Session, key: &str, value: &str) {
    assert_eq!(session.ok("settings.set", json!({ "key": key, "value": value }))["value"], json!(value));
}

#[test]
fn webrtc_and_autoplay_report_their_state_and_reject_unknown_values() {
    let session = Session::launch();
    for (key, off, on, default) in
        [("privacy.webrtc", "default", "proxied_only", "default"), ("privacy.autoplay", "allow", "block", "block_audible")]
    {
        assert_eq!(session.ok("settings.get", json!({ "key": key }))["value"], json!(default), "{key}");
        choose(&session, key, on);
        assert_eq!(state(&session, key), json!(expected_state(key, true)), "{key}");
        choose(&session, key, off);
        assert_eq!(state(&session, key), json!(expected_state(key, false)), "{key}");
        assert!(session.call("settings.set", json!({ "key": key, "value": "sometimes" })).is_err(), "{key}");
    }
}

#[test]
fn cookie_notices_are_blocked_only_while_their_switch_is_on() {
    let recorder = Recorder::start();
    let session = Session::launch_seeded(|data| {
        std::fs::create_dir_all(data.join("filters")).expect("filters folder");
        std::fs::write(data.join("filters/cookie-notices.txt"), "! synthetic list\n/consent-kit.js\n##.consent-wall\n").expect("list");
    });
    let tab = session.open(&recorder.url("/plain"));
    let shown = || {
        visit(&session, &tab, &recorder.url("/plain"));
        visit(&session, &tab, &recorder.url("/notice"));
        eval(
            &session,
            &tab,
            "[document.documentElement.dataset.consent === 'loaded', getComputedStyle(document.querySelector('.consent-wall')).display].join()",
        )
    };
    assert_eq!(shown(), json!("true,block"), "nothing is blocked by default");

    set(&session, "privacy.block_cookie_notices", true);
    set(&session, "privacy.cosmetic_filtering", false);
    let status = eventually("the cookie notice list", || {
        let status = session.ok("shields.status", json!({ "tab": tab }));
        (status["ready"] == json!(true)).then_some(status)
    });
    assert_eq!(status["cookieNotices"], json!(true), "{status}");
    let list = status["lists"].as_array().and_then(|lists| lists.iter().find(|list| list["name"] == json!("cookie-notices")).cloned());
    let list = list.unwrap_or_else(|| panic!("the list is missing in {status}"));
    assert_eq!((&list["converted"], &list["url"]), (&json!(2), &json!("https://secure.fanboy.co.nz/fanboy-cookiemonster.txt")));
    assert_eq!(shown(), json!("false,none"), "an open tab blocks notices at its next load");

    set(&session, "privacy.block_trackers", false);
    assert_eq!(shown(), json!("false,none"), "the switch works without tracker blocking");
    session.ok("shields.site", json!({ "tab": tab, "state": "down" }));
    assert_eq!(shown(), json!("true,block"), "Shields down shows them on this site");
    session.ok("shields.site", json!({ "tab": tab, "state": "up" }));
    assert_eq!(shown(), json!("false,none"));
    set(&session, "privacy.block_cookie_notices", false);
    assert_eq!(shown(), json!("true,block"));
}

#[cfg(target_os = "linux")]
fn autoplayed(session: &Session, tab: &str, url: &str) -> Value {
    const TRIES: usize = 3;
    for _ in 0..TRIES {
        visit(session, tab, url);
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(10) {
            let found = eval(session, tab, "[document.documentElement.dataset.audible, document.documentElement.dataset.muted].join()");
            if found.as_str().is_some_and(|text| !text.starts_with(',') && !text.ends_with(',')) {
                return found;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        eprintln!("a sound never started at {url}: {}", eval(session, tab, PLAYERS));
    }
    panic!("no sound was played or refused at {url} in {TRIES} loads");
}

#[cfg(target_os = "linux")]
#[test]
fn autoplay_follows_the_setting_and_shields_at_the_next_load() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/plain"));
    let tried = || autoplayed(&session, &tab, &recorder.url("/media"));
    assert_eq!(tried(), json!("NotAllowedError,played"), "sound waits for a click by default");
    choose(&session, "privacy.autoplay", "block");
    visit(&session, &tab, &recorder.url("/plain"));
    assert_eq!(tried(), json!("NotAllowedError,NotAllowedError"));
    session.ok("shields.site", json!({ "tab": tab, "state": "down" }));
    visit(&session, &tab, &recorder.url("/plain"));
    assert_eq!(tried(), json!("played,played"), "Shields down allows autoplay on this site");
    session.ok("shields.site", json!({ "tab": tab, "state": "up" }));
    choose(&session, "privacy.autoplay", "allow");
    visit(&session, &tab, &recorder.url("/plain"));
    assert_eq!(tried(), json!("played,played"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_guard_scripts_do_what_the_docs_say() {
    let recorder = Recorder::start();
    let session = Session::launch();
    choose(&session, "privacy.autoplay", "allow");
    let tab = session.open(&recorder.url("/plain"));
    assert_eq!(eval_page(&session, &tab, "return typeof RTCPeerConnection"), json!("undefined"), "WebKitGTK pages have no WebRTC");
    assert_eq!(autoplayed(&session, &tab, &recorder.url("/media-script")), json!("NotAllowedError,NotAllowedError"));

    visit(&session, &tab, &recorder.url("/shielded"));
    assert_eq!(eval_page(&session, &tab, "return document.title"), json!("false,true"));

    visit(&session, &tab, &recorder.url("/calls"));
    let calls = "const plain = new RTCPeerConnection(); const given = { iceServers: [{ urls: 'turn:relay.test' }], iceTransportPolicy: 'all' }; const asked = new RTCPeerConnection(given); const first = asked.getConfiguration(); asked.setConfiguration({ iceTransportPolicy: 'all' }); return [plain.getConfiguration().iceTransportPolicy, first.iceTransportPolicy, first.iceServers[0].urls, asked.getConfiguration().iceTransportPolicy, asked instanceof RTCPeerConnection, asked.constructor === RTCPeerConnection, given.iceTransportPolicy].join()";
    assert_eq!(eval_page(&session, &tab, calls), json!("relay,relay,turn:relay.test,relay,true,true,all"));
}

#[cfg(target_os = "linux")]
fn eval_page(session: &Session, tab: &str, js: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone()
}

const REMEMBERED: &str = "[document.cookie.includes('signed=synthetic'), localStorage.getItem('signed') === 'synthetic'].join()";

fn remembered(session: &Session, url: &str, space: &str) -> Value {
    let opened = session.ok("tab.open", json!({ "url": url, "space": space, "background": false }));
    let tab = opened["tab"].as_str().expect("tab id").to_owned();
    eventually(url, || {
        (eval(session, &tab, "document.readyState + ' ' + location.href") == json!(format!("complete {url}"))).then_some(())
    });
    let found = eval(session, &tab, REMEMBERED);
    session.ok("tab.close", json!({ "tab": tab }));
    found
}

fn active_space(session: &Session) -> String {
    let spaces = session.ok("spaces.list", json!({}));
    let spaces = spaces["spaces"].as_array().expect("spaces").clone();
    let active = spaces.iter().find(|space| space["active"] == json!(true)).unwrap_or(&spaces[0]);
    active["space"].as_str().or(active["id"].as_str()).unwrap_or_else(|| panic!("no id in {active}")).to_owned()
}

fn forgotten(session: &Session) -> usize {
    let events = session.ok("events.read", json!({ "types": ["data.cleared"] }));
    events["events"].as_array().map_or(0, Vec::len)
}

fn settle() {
    std::thread::sleep(std::time::Duration::from_secs(3));
}

#[test]
fn a_forgotten_site_loses_its_data_when_its_last_tab_closes() {
    let recorder = Recorder::start();
    let mut held = std::path::PathBuf::new();
    let mut session = Session::launch_seeded(|data| held = data.join("forget-sites.json"));
    let home = active_space(&session);
    let made = session.ok("space.create", json!({ "name": "Other" }));
    let other = made["space"].as_str().or(made["id"].as_str()).unwrap_or_else(|| panic!("no id in {made}")).to_owned();
    let port = recorder.server.local_addr().port();
    let (listed, unlisted) = (recorder.url("/plain"), format!("http://localhost:{port}/plain"));
    let open = |session: &Session, url: &str, space: &str| {
        let opened = session.ok("tab.open", json!({ "url": url, "space": space, "background": false }));
        let tab = opened["tab"].as_str().expect("tab id").to_owned();
        eventually(url, || (eval(session, &tab, REMEMBERED) == json!("true,true")).then_some(()));
        tab
    };
    let first = open(&session, &recorder.url("/remember"), &home);
    let second = open(&session, &recorder.url("/remember"), &home);
    let elsewhere = open(&session, &recorder.url("/remember"), &other);
    let neighbour = open(&session, &format!("http://localhost:{port}/remember"), &home);

    let status = session.ok("shields.forget", json!({ "tab": first, "state": "on" }));
    assert_eq!((&status["forgetOnClose"], &status["sitesForgotten"]), (&json!(true), &json!(["127.0.0.1"])), "{status}");
    session.ok("tab.close", json!({ "tab": first }));
    settle();
    assert_eq!(forgotten(&session), 0, "another tab still uses the site");
    assert_eq!(eval(&session, &second, REMEMBERED), json!("true,true"));

    session.ok("tab.close", json!({ "tab": second }));
    eventually("the site to be forgotten", || (forgotten(&session) == 1).then_some(()));
    assert_eq!(remembered(&session, &listed, &home), json!("false,false"));
    eventually("the site to be forgotten again", || (forgotten(&session) == 2).then_some(()));
    assert_eq!(remembered(&session, &unlisted, &home), json!("true,true"), "other sites keep their data");
    assert_eq!(remembered(&session, &listed, &other), json!("true,true"), "the other Space still has the site open");
    session.ok("tab.close", json!({ "tab": neighbour }));

    session.relaunch();
    settle();
    assert_eq!(forgotten(&session), 0, "a restored tab still counts as open");
    let stored = |session: &Session| remembered(session, &listed, &other).as_str().is_some_and(|found| found.ends_with(",true"));
    assert!(stored(&session), "storage is kept while the restored tab is open");

    session.ok("tab.close", json!({ "tab": elsewhere }));
    session.relaunch();
    eventually("a site closed just before quitting to be forgotten", || {
        let saved = std::fs::read_to_string(&held).unwrap_or_default();
        (saved == "[]").then_some(())
    });
    assert_eq!(remembered(&session, &listed, &other), json!("false,false"));

    session.ok("shields.forget", json!({ "site": "127.0.0.1", "state": "off" }));
    let kept = open(&session, &recorder.url("/remember"), &home);
    let before = forgotten(&session);
    session.ok("tab.close", json!({ "tab": kept }));
    settle();
    assert_eq!(forgotten(&session), before);
    assert_eq!(remembered(&session, &listed, &home), json!("true,true"), "nothing is removed once the switch is off");
}

#[test]
fn clean_links_are_copied_without_tracking_parameters() {
    let recorder = Recorder::start();
    let session = Session::launch();
    set(&session, "privacy.clean_links", false);
    let tab = session.open(&recorder.url("/plain?id=7&utm_source=mail&fbclid=abc#part"));
    let copied = |command: &str| session.ok(command, json!({ "tab": tab }))["text"].clone();
    assert_eq!(copied("tab.copy.url"), json!(recorder.url("/plain?id=7&utm_source=mail&fbclid=abc#part")));
    assert_eq!(copied("tab.copy.clean"), json!(recorder.url("/plain?id=7#part")));

    let catalogue = orbweave::catalogue::Catalogue::load();
    let command = catalogue.registry.get("tab.copy.clean").expect("the command");
    assert!(command.surfaces.palette && command.params.iter().all(|field| !field.required), "the command bar lists it");

    visit(&session, &tab, &recorder.url("/notice"));
    session.ok("snapshot", json!({ "tab": tab }));
    session.ok("click", json!({ "tab": tab, "target": "text:cookies?", "button": "right", "input": "native" }));
    let items = eventually("the page menu", || {
        let events = session.ok("events.read", json!({ "types": ["context_menu"] }));
        events["events"].as_array().and_then(|list| list.last()).map(|event| event["data"]["items"].clone())
    });
    assert!(items.as_array().is_some_and(|items| items.contains(&json!("Copy Clean Link"))), "{items}");
}
