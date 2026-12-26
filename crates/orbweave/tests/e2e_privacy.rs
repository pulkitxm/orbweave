mod browse;
mod support;

use std::sync::{Arc, Mutex, PoisonError};

use browse::{Session, eventually};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

const SETTINGS: [&str; 4] = ["privacy.block_third_party_cookies", "privacy.safe_browsing", "privacy.trim_referrer", "general.spell_check"];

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
            .get("/plain", |_req: Request, ex: &mut Exchange<'_>| ex.respond(page(&[], "", "<p>plain</p>")))
            .get("/seen/{name}", move |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or_default().to_owned();
                let cookie = format!("{name}=synthetic; Path=/");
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

#[cfg(target_os = "linux")]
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
