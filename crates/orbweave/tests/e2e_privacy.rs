mod browse;
mod support;

use std::sync::{Arc, Mutex, PoisonError};

use browse::{Session, eventually};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

const SETTINGS: [&str; 5] =
    ["privacy.block_third_party_cookies", "privacy.safe_browsing", "privacy.trim_referrer", "privacy.https_upgrade", "general.spell_check"];

const THIRD_PARTY_COOKIES_ARE_A_CHOICE: bool = cfg!(not(target_os = "macos"));
const AUTOPLAY_NEEDS_A_NEW_TAB: bool = cfg!(target_os = "macos");
const ALLOWED_AUTOPLAY_NEEDS_A_RESTART: bool = cfg!(windows);
const ALLOWED_COOKIES_NEED_A_RESTART: bool = cfg!(windows);
const BLOCKED_AUTOPLAY_WITH_SHIELDS_DOWN: &str = if cfg!(target_os = "linux") {
    "played,played"
} else if cfg!(windows) {
    "NotAllowedError,played"
} else {
    "NotAllowedError,NotAllowedError"
};
const CALLS: &str = if cfg!(target_os = "linux") { "undefined" } else { "function" };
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
const MEDIA: &str = "for (const kind of ['audible', 'muted']) { const media = document.createElement(kind === 'muted' ? 'video' : 'audio'); media.src = '/tone.wav'; media.muted = kind === 'muted'; document.body.append(media); media.play().then(() => 'played', (error) => error.name).then((result) => { document.documentElement.dataset[kind] = result; }); }";
const UNCLICKED: &str = "Object.defineProperty(navigator, 'userActivation', { value: { isActive: false } });";
const WATCH_FOR_CLICKS: &str = "const end = performance.now() + 2000; let felt = 'untouched'; const look = () => { if (navigator.userActivation.isActive) felt = 'clicked'; if (performance.now() < end) setTimeout(look, 5); else fetch('/seen/' + felt); }; look();";
const PLAYERS: &str = "Array.from(document.querySelectorAll('audio, video'), (media) => ['muted', 'paused', 'readyState', 'networkState', 'currentTime'].map((key) => key + ' ' + media[key]).concat(media.error ? media.error.message : 'no error').join(', ')).join('; ')";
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
                    "late" => {
                        let script = "<script>addEventListener('load', () => document.body.insertAdjacentHTML('beforeend', \"<meta name='referrer' content='unsafe-url'>\"));</script>";
                        page(&[], "", &format!("{}{script}", link("")))
                    }
                    "image" => page(&[], "", &format!("<img referrerpolicy=\"unsafe-url\" src=\"{other}/seen/image\">")),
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
                    "<style>body{margin:0}#text{width:400px;font-size:40px;caret-color:transparent;outline:none}</style>",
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
                let body = format!("<script>{UNCLICKED}{AUTOPLAY_SCRIPT}({{}})</script><script>{MEDIA}</script>");
                ex.respond(page(&[], "", &body))
            })
            .get("/untouched", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(page(&[], "", &format!("<p>untouched</p><script>{WATCH_FOR_CLICKS}</script>")))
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

    fn forget(&self) {
        self.visits.lock().unwrap_or_else(PoisonError::into_inner).clear();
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
        if kind != "script" && kind != "image" {
            click(opened.expect("the tab")["tab"].as_str().expect("tab id"), link);
        }
        recorder.next(seen).referrer
    };

    for kind in ["default", "meta", "header", "attribute", "script", "late"] {
        assert_eq!(follow(kind, "out", kind), origin, "{kind}");
    }
    if cfg!(target_os = "linux") {
        assert_eq!(follow("image", "", "image"), origin, "an image");
        visit(&session, &parked[0], &address("meta"));
        click(&parked[0], "out");
        let path = || session.call("evaluate", json!({ "tab": parked[0], "js": "location.pathname" })).ok();
        eventually("the other site", || path()?["value"].as_str()?.starts_with("/seen/").then_some(()));
        assert_eq!(eval(&session, &parked[0], "document.referrer"), json!(origin));
    }
    for kind in ["strict-header", "strict-meta"] {
        assert_eq!(follow(kind, "out", kind), "", "{kind} stays stricter");
    }
    for kind in ["default", "meta", "header", "attribute", "late"] {
        assert_eq!(follow(kind, "near", &format!("near-{kind}")), address(kind), "{kind} keeps the full address on its own site");
    }

    set(&session, "privacy.trim_referrer", false);
    for kind in ["meta", "header", "attribute", "script"] {
        assert_eq!(follow(kind, "out", kind), address(kind), "{kind} decides for itself once the setting is off");
    }
    assert_eq!(follow("strict-header", "out", "strict-header"), "");
    for asleep in [true, false] {
        if asleep {
            assert_eq!(session.ok("tab.sleep", json!({ "tab": parked[0] }))["state"], json!("asleep"));
        }
        visit(&session, &parked[0], &address("meta"));
        recorder.forget();
        click(&parked[0], "out");
        let referrer = recorder.next("meta").referrer;
        assert_eq!(referrer, address("meta"), "an open tab stops trimming at its next load, asleep before: {asleep}");
    }

    set(&session, "privacy.trim_referrer", true);
    visit(&session, &parked[1], &address("meta"));
    recorder.forget();
    click(&parked[1], "out");
    assert_eq!(recorder.next("meta").referrer, origin, "an open tab trims again at its next load");
}

#[cfg(target_os = "linux")]
#[test]
fn a_sleeping_tab_goes_to_a_new_address_without_asking_for_its_old_page() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/seen/old"));
    session.open(&recorder.url("/plain"));
    recorder.next("old");
    session.ok("tab.sleep", json!({ "tab": tab }));
    session.ok("navigate", json!({ "tab": tab, "url": recorder.url("/seen/new"), "snapshot": false }));
    assert_eq!(eval(&session, &tab, "location.pathname"), json!("/seen/new"));
    let asked: Vec<String> = recorder.visits.lock().expect("the visits").iter().map(|visit| visit.path.clone()).collect();
    assert_eq!(asked, ["new"], "the page the tab leaves is not loaded again");
    session.ok("history.nav", json!({ "action": "back", "tab": tab }));
    eventually("the page before", || (eval(&session, &tab, "location.pathname") == json!("/seen/old")).then_some(()));
}

#[test]
fn third_party_cookies_follow_the_setting_in_open_tabs() {
    let recorder = Recorder::start();
    let mut session = Session::launch();
    let mut tab = session.open(&recorder.url("/plain"));
    let stored = |session: &Session, tab: &str, name: &str| {
        visit(session, tab, &recorder.url(&format!("/embed/{name}")));
        recorder.next(name);
        visit(session, tab, &recorder.url("/plain"));
        let found = session.ok("cookies.get", json!({ "domain": "localhost", "names": [name] }));
        found["cookies"].as_array().is_some_and(|cookies| !cookies.is_empty())
    };

    assert!(!stored(&session, &tab, "default"), "an embedded site stores nothing by default");
    set(&session, "privacy.block_third_party_cookies", false);
    if ALLOWED_COOKIES_NEED_A_RESTART {
        session.relaunch();
        tab = session.open(&recorder.url("/plain"));
    }
    assert_eq!(
        stored(&session, &tab, "allowed"),
        THIRD_PARTY_COOKIES_ARE_A_CHOICE,
        "it can once the setting is off, where the engine leaves a choice"
    );
    set(&session, "privacy.block_third_party_cookies", true);
    assert!(!stored(&session, &tab, "blocked"), "it is blocked again without a restart");
}

#[cfg(target_os = "linux")]
#[test]
fn misspelled_words_are_marked_while_spell_check_is_on() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/plain"));
    let picture = || {
        let output = session.scratch("text.png");
        session.ok("screenshot", json!({ "tab": tab, "target": "css:#text", "format": "png", "output": output }));
        std::fs::read(&output).expect("the screenshot")
    };
    let typed = |checked: bool| {
        visit(&session, &tab, &recorder.url("/plain"));
        visit(&session, &tab, &recorder.url("/editor"));
        let js = format!(
            "const text = document.getElementById('text'); text.spellcheck = {checked}; text.focus(); for (const letter of 'wrlldq tsetx ') document.execCommand('insertText', false, letter)"
        );
        eval(&session, &tab, &js);
    };
    let marked = |plain: &[u8], what: &str| {
        typed(true);
        eventually(what, || (picture() != plain).then_some(()));
    };

    typed(false);
    let plain = picture();
    marked(&plain, "marks while the setting is on");
    set(&session, "general.spell_check", false);
    typed(true);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(picture() == plain, "the page has no marks while the setting is off");
    set(&session, "general.spell_check", true);
    marked(&plain, "the marks to come back without a restart");
}

#[cfg(target_os = "windows")]
#[test]
fn fields_are_not_spell_checked_while_the_setting_is_off() {
    let recorder = Recorder::start();
    let session = Session::launch();
    let tab = session.open(&recorder.url("/plain"));
    let checked = || {
        visit(&session, &tab, &recorder.url("/plain"));
        visit(&session, &tab, &recorder.url("/editor"));
        eval(&session, &tab, "document.getElementById('text').spellcheck")
    };

    assert_eq!(checked(), json!(true));
    set(&session, "general.spell_check", false);
    assert_eq!(checked(), json!(false));
    set(&session, "general.spell_check", true);
    assert_eq!(checked(), json!(true));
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

#[test]
fn autoplay_follows_the_setting_and_shields_at_the_next_load() {
    let recorder = Recorder::start();
    let mut session = Session::launch();
    let mut tab = session.open(&recorder.url("/plain"));
    let tried = |session: &Session, tab: &mut String| {
        if AUTOPLAY_NEEDS_A_NEW_TAB {
            *tab = session.open(&recorder.url("/plain"));
        }
        visit(session, tab, &recorder.url("/plain"));
        autoplayed(session, tab, &recorder.url("/media"))
    };
    assert_eq!(tried(&session, &mut tab), json!("NotAllowedError,played"), "sound waits for a click by default");
    choose(&session, "privacy.autoplay", "block");
    assert_eq!(tried(&session, &mut tab), json!("NotAllowedError,NotAllowedError"));
    session.ok("shields.site", json!({ "tab": tab, "state": "down" }));
    assert_eq!(tried(&session, &mut tab), json!(BLOCKED_AUTOPLAY_WITH_SHIELDS_DOWN), "Shields down on this site");
    session.ok("shields.site", json!({ "tab": tab, "state": "up" }));
    choose(&session, "privacy.autoplay", "allow");
    if ALLOWED_AUTOPLAY_NEEDS_A_RESTART {
        session.relaunch();
        tab = session.open(&recorder.url("/plain"));
    }
    assert_eq!(tried(&session, &mut tab), json!("played,played"));
}

#[test]
#[cfg(not(target_os = "linux"))]
fn a_page_nobody_touched_is_not_told_of_a_click() {
    let recorder = Recorder::start();
    let session = Session::launch();
    session.open(&recorder.url("/plain"));
    for background in [false, true] {
        recorder.forget();
        let opened = session.ok("tab.open", json!({ "url": recorder.url("/untouched"), "background": background }));
        session.ok("snapshot", json!({ "tab": opened["tab"] }));
        let told = || recorder.visits.lock().unwrap_or_else(PoisonError::into_inner).last().map(|visit| visit.path.clone());
        assert_eq!(eventually("what the page felt", told), "untouched", "background {background}");
    }
}

#[test]
fn the_guard_scripts_do_what_the_docs_say() {
    let recorder = Recorder::start();
    let session = Session::launch();
    choose(&session, "privacy.autoplay", "allow");
    let tab = session.open(&recorder.url("/plain"));
    assert_eq!(eval_page(&session, &tab, "return typeof RTCPeerConnection"), json!(CALLS), "WebKitGTK pages have no WebRTC");
    assert_eq!(autoplayed(&session, &tab, &recorder.url("/media-script")), json!("NotAllowedError,NotAllowedError"));

    visit(&session, &tab, &recorder.url("/shielded"));
    assert_eq!(eval_page(&session, &tab, "return document.title"), json!("false,true"));

    visit(&session, &tab, &recorder.url("/calls"));
    let calls = "const plain = new RTCPeerConnection(); const given = { iceServers: [{ urls: 'turn:relay.test' }], iceTransportPolicy: 'all' }; const asked = new RTCPeerConnection(given); const first = asked.getConfiguration(); asked.setConfiguration({ iceTransportPolicy: 'all' }); return [plain.getConfiguration().iceTransportPolicy, first.iceTransportPolicy, first.iceServers[0].urls, asked.getConfiguration().iceTransportPolicy, asked instanceof RTCPeerConnection, asked.constructor === RTCPeerConnection, given.iceTransportPolicy].join()";
    assert_eq!(eval_page(&session, &tab, calls), json!("relay,relay,turn:relay.test,relay,true,true,all"));
}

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
    let found = eval_page(session, &tab, REMEMBERED);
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
        eventually(url, || (eval_page(session, &tab, REMEMBERED) == json!("true,true")).then_some(()));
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
    assert_eq!(eval_page(&session, &second, REMEMBERED), json!("true,true"));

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
    assert!(items.as_array().is_some_and(|items| items.contains(&json!("Copy clean link"))), "{items}");
}

#[cfg(not(target_os = "macos"))]
mod https_upgrade {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::browse::{Session, eventually};
    use super::support::TempDir;
    use super::{eval, set, state};

    const TRUSTED: [&str; 4] = ["good.example.com", "other.example.com", "bounce.example.com", "script.example.com"];
    const SETTING: &str = "privacy.https_upgrade";

    const SECURE_SERVER: &str = r"
import socket, ssl, sys, threading
certificate, key, pages = sys.argv[1:]
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(certificate, key)
listener = socket.create_server(('127.0.0.1', 0))
print(listener.getsockname()[1], flush=True)
def serve(client):
    try:
        client.settimeout(20)
        with context.wrap_socket(client, server_side=True) as secure:
            request = b''
            while b'\r\n\r\n' not in request:
                more = secure.recv(4096)
                if not more:
                    return
                request += more
            with socket.create_connection(('127.0.0.1', int(pages))) as server:
                server.sendall(request)
                while answer := server.recv(65536):
                    secure.sendall(answer)
            secure.unwrap()
    except OSError:
        pass
while True:
    threading.Thread(target=serve, args=(listener.accept()[0],), daemon=True).start()
";

    type Log = Arc<Mutex<Vec<String>>>;

    struct SecureServer {
        port: u16,
        process: Child,
    }

    impl SecureServer {
        fn start(folder: &Path, name: &str, pages: u16) -> SecureServer {
            certificate(folder, name);
            let mut process = Command::new(if cfg!(target_os = "windows") { "python" } else { "python3" })
                .args(["-c", SECURE_SERVER])
                .arg(folder.join(format!("{name}.pem")))
                .arg(folder.join(format!("{name}.key")))
                .arg(pages.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .expect("python serves https for this test");
            let mut line = String::new();
            BufReader::new(process.stdout.take().expect("stdout")).read_line(&mut line).expect("the port");
            SecureServer { port: line.trim().parse().expect("a port"), process }
        }
    }

    impl Drop for SecureServer {
        fn drop(&mut self) {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    pub struct Network {
        port: u16,
        log: Log,
        certificates: TempDir,
        _secure: [SecureServer; 2],
    }

    fn certificate(folder: &Path, name: &str) {
        let names: Vec<String> = TRUSTED.iter().chain(&["badcert.example.com"]).map(|host| format!("DNS:{host}")).collect();
        let made = Command::new("openssl")
            .args(["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"])
            .args(["-subj", "/CN=example.com", "-addext", &format!("subjectAltName={}", names.join(","))])
            .arg("-keyout")
            .arg(folder.join(format!("{name}.key")))
            .arg("-out")
            .arg(folder.join(format!("{name}.pem")))
            .output()
            .expect("the openssl command makes certificates for this test");
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    }

    fn head(stream: &mut impl Read) -> Option<String> {
        let mut bytes = Vec::new();
        let mut byte = [0];
        while !bytes.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).ok()? == 0 {
                return None;
            }
            bytes.push(byte[0]);
        }
        String::from_utf8(bytes).ok()
    }

    fn answer(scheme: &str, host: &str, path: &str) -> String {
        let link = |id: &str, href: &str| format!("<a id=\"{id}\" href=\"{href}\">{id}</a>");
        let redirect = |to: String| format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let body = match (scheme, host, path) {
            ("https", "bounce.example.com", _) => return redirect(format!("http://{host}{path}")),
            (_, _, "/tagged-form") => "<form method=\"post\" action=\"/posted?utm_source=x\"><button>post</button></form>".into(),
            (_, _, "/danger") => return redirect("http://danger.test/landed".into()),
            (_, _, "/hop") => return redirect("http://good.example.com/hopped".into()),
            ("https", "script.example.com", _) => format!("<script>location.href = 'http://{host}{path}'</script>"),
            (_, _, "/links") => [
                link("out", "http://good.example.com/linked"),
                "<iframe id=\"frame\" name=\"inner\" src=\"http://good.example.com/framed\"></iframe>".into(),
                "<a id=\"inside\" target=\"inner\" href=\"http://good.example.com/inside\">inside</a>".into(),
                "<form id=\"post\" method=\"post\" action=\"http://good.example.com/posted\"><button>post</button></form>".into(),
                "<form id=\"get\" action=\"http://good.example.com/searched\"><input name=\"q\" value=\"x\"><button>get</button></form>"
                    .into(),
            ]
            .concat(),
            _ => "<p>page</p>".into(),
        };
        let page = format!("<!doctype html><html><head><title>{scheme} {host}{path}</title></head><body>{body}</body></html>");
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        )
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

    fn serve_https(mut client: TcpStream, log: &Log) {
        let Some(request) = head(&mut client) else {
            return;
        };
        let mut words = request.split_whitespace();
        let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        let host = request.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("host:").map(|host| host.trim().to_owned()));
        let host = host.unwrap_or_default();
        log.lock().unwrap_or_else(PoisonError::into_inner).push(format!("{method} https://{host}{path}"));
        let _ = client.write_all(answer("https", &host, path).as_bytes());
    }

    fn serve(mut client: TcpStream, trusted: u16, untrusted: u16, log: &Log) {
        let Some(request) = head(&mut client) else {
            return;
        };
        let mut words = request.split_whitespace();
        let (method, target) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        let note = |line: String| log.lock().unwrap_or_else(PoisonError::into_inner).push(line);
        if method == "CONNECT" {
            let host = target.split(':').next().unwrap_or_default();
            note(format!("CONNECT {host}"));
            match host {
                "silent.example.com" => {
                    let _ = client.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                    let _ = client.read_to_end(&mut Vec::new());
                }
                "dropped.example.com" => {}
                "badcert.example.com" => relay(client, untrusted),
                host if TRUSTED.contains(&host) => relay(client, trusted),
                _ => drop(client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")),
            }
            return;
        }
        note(format!("{method} {target}"));
        let (host, path) = target.trim_start_matches("http://").split_once('/').unwrap_or_default();
        let _ = client.write_all(answer("http", host, &format!("/{path}")).as_bytes());
    }

    impl Network {
        pub fn start() -> Network {
            let certificates = TempDir::new("certificates");
            let log: Log = Arc::default();
            let seen = Arc::clone(&log);
            let pages = listen(move |client| serve_https(client, &seen));
            let secure = ["trusted", "untrusted"].map(|name| SecureServer::start(certificates.path(), name, pages));
            let (trusted, untrusted, seen) = (secure[0].port, secure[1].port, Arc::clone(&log));
            let port = listen(move |client| serve(client, trusted, untrusted, &seen));
            Network { port, log, certificates, _secure: secure }
        }

        fn launch(&self) -> Session {
            let (name, value) = self.plan();
            Session::launch_with(&[(name, &value)], |_| {})
        }

        pub fn plan(&self) -> (&'static str, String) {
            let pem = self.certificates.path().join("trusted.pem");
            let trust: serde_json::Map<String, Value> = TRUSTED.iter().map(|host| ((*host).to_owned(), json!(pem))).collect();
            ("ORBWEAVE_TEST_NETWORK", json!({ "proxy": format!("http://127.0.0.1:{}", self.port), "trust": trust }).to_string())
        }

        pub fn take(&self, host: &str) -> Vec<String> {
            let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
            let all = std::mem::take(&mut *log);
            all.into_iter().filter(|line| line.contains(host) && !line.contains("favicon")).collect()
        }

        fn saw(&self, line: &str) {
            eventually(line, || {
                let log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
                log.iter().any(|seen| seen == line).then_some(())
            });
        }
    }

    fn open(session: &Session, url: &str) -> (String, Value) {
        let opened = session.ok("tab.open", json!({ "url": url, "background": false }));
        (opened["tab"].as_str().expect("tab id").to_owned(), opened["url"].clone())
    }

    pub fn navigate(session: &Session, tab: &str, url: &str) -> Value {
        session.ok("navigate", json!({ "tab": tab, "url": url }))["url"].clone()
    }

    pub fn go(session: &Session, tab: &str, action: &str) -> Value {
        session.ok("history.nav", json!({ "tab": tab, "action": action }));
        eval(session, tab, "location.href")
    }

    pub fn arrives(session: &Session, tab: &str, url: &str) {
        eventually(url, || {
            let shown = session.call("evaluate", json!({ "tab": tab, "js": "document.readyState + ' ' + location.href" })).ok()?;
            (shown["value"] == json!(format!("complete {url}"))).then_some(())
        });
    }

    fn events(session: &Session, tab: &str) -> Vec<(String, String)> {
        let events = session.ok("events.read", json!({ "types": ["navigation", "load", "load_failed"] }));
        let events = events["events"].as_array().cloned().unwrap_or_default();
        let field = |event: &Value, name: &str| event["data"][name].as_str().unwrap_or_default().to_owned();
        events
            .iter()
            .filter(|event| field(event, "tab") == tab)
            .map(|event| (event["kind"].as_str().unwrap_or_default().to_owned(), field(event, "url")))
            .collect()
    }

    #[test]
    fn http_addresses_open_with_https_first() {
        let network = Network::start();
        let session = network.launch();
        let (tab, url) = open(&session, "http://good.example.com/first");
        assert_eq!(url, json!("https://good.example.com/first"));
        let seen = network.take("good.example.com");
        let pages: Vec<_> = seen.iter().filter(|line| line.starts_with("GET")).collect();
        assert_eq!(pages, ["GET https://good.example.com/first"], "{seen:?}");
        assert_eq!(navigate(&session, &tab, "http://other.example.com/second"), json!("https://other.example.com/second"));
        assert_eq!(go(&session, &tab, "back"), json!("https://good.example.com/first"));
        session.fails("history.nav", json!({ "tab": tab, "action": "back" }));
        assert_eq!(go(&session, &tab, "forward"), json!("https://other.example.com/second"));

        assert_eq!(state(&session, SETTING), json!("on"));
        set(&session, SETTING, false);
        assert_eq!(state(&session, SETTING), json!("off"));
        assert_eq!(navigate(&session, &tab, "http://good.example.com/off"), json!("http://good.example.com/off"));
        set(&session, SETTING, true);
        assert_eq!(navigate(&session, &tab, "http://good.example.com/on"), json!("https://good.example.com/on"));
    }

    #[test]
    fn hosts_without_https_open_over_http_and_are_remembered() {
        let network = Network::start();
        let session = network.launch();
        for host in ["refused.example.com", "dropped.example.com", "badcert.example.com", "silent.example.com"] {
            let (first, second) = (format!("http://{host}/first"), format!("http://{host}/second"));
            let (tab, _) = open(&session, "http://good.example.com/start");
            network.take(host);
            assert_eq!(navigate(&session, &tab, &first), json!(first));
            let seen = network.take(host);
            assert_eq!(seen.iter().filter(|line| line.starts_with("GET")).collect::<Vec<_>>(), [&format!("GET {first}")], "{seen:?}");
            assert_eq!(seen[0], format!("CONNECT {host}"), "https is tried first");
            let expected = [("navigation", "https://good.example.com/start"), ("load", "https://good.example.com/start")];
            let expected: Vec<_> = expected.into_iter().chain([("navigation", first.as_str()), ("load", &first)]).collect();
            let found = events(&session, &tab);
            assert_eq!(found.iter().map(|(kind, url)| (kind.as_str(), url.as_str())).collect::<Vec<_>>(), expected);

            assert_eq!(go(&session, &tab, "back"), json!("https://good.example.com/start"), "{host} is one entry");
            assert_eq!(go(&session, &tab, "forward"), json!(first));
            session.fails("history.nav", json!({ "tab": tab, "action": "forward" }));
            network.take(host);
            assert_eq!(open(&session, &second).1, json!(second), "{host}");
            assert_eq!(network.take(host), [format!("GET {second}")], "{host} is remembered");
        }
        let error =
            session.fails("navigate", json!({ "tab": open(&session, "about:blank").0, "url": "https://badcert.example.com/typed" }));
        assert!(error.to_string().to_lowercase().contains("certificate"), "{error}");
        assert!(!network.take("badcert.example.com").iter().any(|line| line.starts_with("GET")), "a typed https address stays https");
    }

    #[test]
    fn sites_that_send_https_back_to_http_load() {
        let network = Network::start();
        let session = network.launch();
        let (tab, url) = open(&session, "http://bounce.example.com/page");
        assert_eq!(url, json!("http://bounce.example.com/page"));
        let mut seen = network.take("bounce.example.com");
        seen.dedup();
        assert_eq!(seen, ["CONNECT bounce.example.com", "GET https://bounce.example.com/page", "GET http://bounce.example.com/page"]);
        assert_eq!(navigate(&session, &tab, "http://bounce.example.com/next"), json!("http://bounce.example.com/next"));
        assert_eq!(network.take("bounce.example.com"), ["GET http://bounce.example.com/next"]);

        let (tab, _) = open(&session, "http://script.example.com/page");
        arrives(&session, &tab, "http://script.example.com/page");
        std::thread::sleep(Duration::from_secs(1));
        let seen = network.take("script.example.com");
        let pages: Vec<_> = seen.iter().filter(|line| line.starts_with("GET")).collect();
        assert_eq!(pages, ["GET https://script.example.com/page", "GET http://script.example.com/page"], "{seen:?}");
    }

    #[test]
    fn pages_upgrade_their_main_frame_and_nothing_else() {
        let network = Network::start();
        let session = network.launch();
        let links = "http://refused.example.com/links";
        let fresh = || {
            let (tab, url) = open(&session, links);
            assert_eq!(url, json!(links));
            network.saw("GET http://good.example.com/framed");
            network.take("");
            tab
        };
        let run = |tab: &str, js: &str| eval(&session, tab, &format!("setTimeout(() => {{ {js} }}, 50); 0"));

        let tab = fresh();
        run(&tab, "document.getElementById('inside').click()");
        network.saw("GET http://good.example.com/inside");
        run(&tab, "document.getElementById('frame').src = 'http://good.example.com/moved'");
        network.saw("GET http://good.example.com/moved");
        assert_eq!(eval(&session, &tab, "location.href"), json!(links), "frames stay as they are");

        run(&tab, "document.getElementById('out').click()");
        arrives(&session, &tab, "https://good.example.com/linked");
        assert_eq!(go(&session, &tab, "back"), json!(links));
        run(&tab, "location.href = 'http://other.example.com/moved'");
        arrives(&session, &tab, "https://other.example.com/moved");
        assert_eq!(go(&session, &tab, "back"), json!(links));
        run(&tab, "document.querySelector('#get button').click()");
        arrives(&session, &tab, "https://good.example.com/searched?q=x");
        assert_eq!(go(&session, &tab, "back"), json!(links));
        run(&tab, "document.querySelector('#post button').click()");
        arrives(&session, &tab, "http://good.example.com/posted");
        network.saw("POST http://good.example.com/posted");

        let (tab, _) = open(&session, "http://other.example.com/before");
        navigate(&session, &tab, links);
        run(&tab, "location.replace('http://good.example.com/replaced')");
        arrives(&session, &tab, "https://good.example.com/replaced");
        assert_eq!(go(&session, &tab, "back"), json!("https://other.example.com/before"), "replace keeps one entry");
        assert_eq!(navigate(&session, &tab, "http://refused.example.com/hop"), json!("https://good.example.com/hopped"));
        assert_eq!(go(&session, &tab, "back"), json!("https://other.example.com/before"));

        network.take("");
        let own = json!({ "tab": tab, "url": "http://good.example.com/own", "headers": { "X-Synthetic": "1" } });
        assert_eq!(session.ok("navigate", own)["url"], json!("http://good.example.com/own"));
        assert_eq!(network.take("good.example.com/own"), ["GET http://good.example.com/own"]);
    }

    #[test]
    fn posted_forms_keep_their_address() {
        let network = Network::start();
        let session = network.launch();
        let (tab, _) = open(&session, "http://shop.test/tagged-form");
        eval(&session, &tab, "setTimeout(() => document.querySelector('button').click(), 50); 0");
        arrives(&session, &tab, "http://shop.test/posted?utm_source=x");
        assert_eq!(network.take("/posted"), ["POST http://shop.test/posted?utm_source=x"]);
    }

    #[test]
    fn the_test_network_does_not_change_which_addresses_are_upgraded() {
        let network = Network::start();
        let session = network.launch();
        for host in ["shop.test", "intranet", "printer.local", "db.internal", "192.0.2.7"] {
            let url = format!("http://{host}/page");
            assert_eq!(open(&session, &url).1, json!(url));
            assert_eq!(network.take(host), [format!("GET {url}")]);
        }
        let url = "http://good.example.com:8080/page";
        assert_eq!(open(&session, url).1, json!(url));
        assert_eq!(network.take("good.example.com"), [format!("GET {url}")]);
    }
}

#[cfg(not(target_os = "macos"))]
mod dangerous_sites {
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::browse::{Session, eventually};
    use super::https_upgrade::{Network, arrives, go, navigate};
    use super::{eval, eval_page, set, state};

    const SETTING: &str = "privacy.safe_browsing";
    const LISTS: [(&str, &str); 2] = [
        ("urlhaus-malware", "! synthetic\n||danger.test^\n"),
        ("phishing", "phish.test\nother.example.com\n||shared.test/bad/page^$all\n"),
    ];

    fn seed(data: &Path) {
        let filters = data.join("filters");
        std::fs::create_dir_all(&filters).expect("filters folder");
        for (name, list) in LISTS.into_iter().chain([("easylist", "/ad-asset.js\n"), ("easyprivacy", "||tracker.invalid^\n")]) {
            std::fs::write(filters.join(format!("{name}.txt")), list).expect("list");
        }
    }

    fn list(session: &Session, name: &str) -> Value {
        let status = session.ok("shields.status", json!({}));
        let lists = status["lists"].as_array().cloned().unwrap_or_default();
        lists.into_iter().find(|list| list["name"] == json!(name)).unwrap_or_default()
    }

    fn loaded(session: &Session) {
        eventually("the lists of dangerous sites", || (list(session, "phishing")["rules"] == json!(3)).then_some(()));
    }

    fn launch(network: &Network) -> Session {
        let (name, value) = network.plan();
        let session = Session::launch_with(&[(name, &value)], seed);
        loaded(&session);
        session
    }

    fn denied(error: &Value) {
        assert_eq!(error["code"], json!("denied_by_policy"), "{error}");
    }

    fn refused(session: &Session, tab: &str, url: &str) {
        denied(&session.fails("navigate", json!({ "tab": tab, "url": url })));
    }

    fn warns(session: &Session, tab: &str, host: &str) {
        eventually("the warning", || {
            let shown = "[document.readyState, document.getElementById('host')?.textContent].join(' ')";
            let found = session.call("evaluate", json!({ "tab": tab, "js": shown, "world": "page" })).ok()?;
            (found["value"] == json!(format!("complete {host}"))).then_some(())
        });
    }

    fn choose(session: &Session, tab: &str, button: &str) {
        eval_page(session, tab, &format!("setTimeout(() => document.getElementById('{button}').click(), 0); return true;"));
    }

    fn pages(network: &Network, host: &str) -> Vec<String> {
        network.take(host).into_iter().filter(|line| line.starts_with("GET")).collect()
    }

    #[test]
    fn listed_sites_show_a_warning_instead_of_loading() {
        let network = Network::start();
        let session = launch(&network);
        assert_eq!(state(&session, SETTING), json!("on"));
        let tab = session.open("http://safe.test/start");
        for (url, host) in [
            ("http://danger.test/page", "danger.test"),
            ("http://login.phish.test/page", "login.phish.test"),
            ("http://shared.test/bad/page", "shared.test"),
            ("http://other.example.com/upgraded", "other.example.com"),
        ] {
            refused(&session, &tab, url);
            warns(&session, &tab, host);
            assert_eq!(network.take(host), Vec::<String>::new(), "{url} is never requested");
            choose(&session, &tab, "back");
            arrives(&session, &tab, "http://safe.test/start");
        }
        assert_eq!(navigate(&session, &tab, "http://shared.test/good"), json!("http://shared.test/good"));
        assert_eq!(go(&session, &tab, "back"), json!("http://safe.test/start"));

        eval(&session, &tab, "setTimeout(() => { location.href = 'http://danger.test/scripted'; }, 50); 0");
        warns(&session, &tab, "danger.test");
        assert_eq!(network.take("danger.test"), Vec::<String>::new());
        assert_eq!(navigate(&session, &tab, "http://safe.test/elsewhere"), json!("http://safe.test/elsewhere"));
        assert_eq!(go(&session, &tab, "back"), json!("http://safe.test/start"));
        let visits = session.ok("history.search", json!({ "query": "danger" })).to_string();
        assert!(!visits.contains("danger.test"), "{visits}");
    }

    #[test]
    fn a_redirect_to_a_listed_site_shows_the_warning() {
        let network = Network::start();
        let session = launch(&network);
        let tab = session.open("http://safe.test/start");
        refused(&session, &tab, "http://safe.test/danger");
        warns(&session, &tab, "danger.test");
        assert_eq!(pages(&network, "danger.test"), Vec::<String>::new());
        choose(&session, &tab, "back");
        arrives(&session, &tab, "http://safe.test/start");
    }

    #[test]
    fn a_person_can_open_a_listed_site_anyway() {
        let network = Network::start();
        let session = launch(&network);
        let tab = session.open("http://safe.test/start");
        refused(&session, &tab, "http://danger.test/page");
        warns(&session, &tab, "danger.test");
        choose(&session, &tab, "open");
        arrives(&session, &tab, "http://danger.test/page");
        assert_eq!(navigate(&session, &tab, "http://danger.test/second"), json!("http://danger.test/second"));
        refused(&session, &tab, "http://sub.danger.test/page");
        warns(&session, &tab, "sub.danger.test");
        choose(&session, &tab, "back");
        arrives(&session, &tab, "http://danger.test/second");
        assert_eq!(go(&session, &tab, "back"), json!("http://danger.test/page"));
        assert_eq!(go(&session, &tab, "back"), json!("http://safe.test/start"));

        session.ok("space.create", json!({ "name": "Other" }));
        let opened = session.ok("tab.open", json!({ "url": "http://safe.test/other", "space": "Other", "background": false }));
        let other = opened["tab"].as_str().expect("tab id").to_owned();
        refused(&session, &other, "http://danger.test/page");
    }

    #[test]
    fn agents_cannot_pass_the_warning() {
        let network = Network::start();
        let session = launch(&network);
        let opened = session.agent("tab.open", json!({ "url": "http://safe.test/start" })).expect("an agent tab");
        let tab = opened["tab"].as_str().expect("tab id").to_owned();
        let refuse = |id: &str, args: Value| match session.agent(id, args) {
            Ok(value) => panic!("{id} should be refused but returned {value}"),
            Err(error) => denied(&error),
        };
        refuse("navigate", json!({ "tab": tab, "url": "http://danger.test/page" }));
        let click = "setTimeout(() => document.getElementById('open').click(), 0)";
        refuse("evaluate", json!({ "tab": tab, "js": click }));
        refuse("evaluate", json!({ "tab": tab, "js": click, "world": "page" }));
        refuse("click", json!({ "tab": tab, "target": "#open" }));
        refuse("press", json!({ "tab": tab, "keys": "Enter" }));
        refuse("snapshot", json!({ "tab": tab }));
        refuse("history.nav", json!({ "tab": tab, "action": "reload" }));
        refuse("settings.set", json!({ "key": SETTING, "value": false }));
        refuse("tab.open", json!({ "url": "http://danger.test/new" }));
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(network.take("danger.test"), Vec::<String>::new());
        let away = session.agent("navigate", json!({ "tab": tab, "url": "http://safe.test/away" })).expect("an agent can leave");
        assert_eq!(away["url"], json!("http://safe.test/away"));
    }

    struct ListServer {
        address: String,
        asked: Arc<AtomicUsize>,
    }

    impl ListServer {
        fn start() -> ListServer {
            let listener = TcpListener::bind("127.0.0.1:0").expect("the list server");
            let address = format!("https://{}", listener.local_addr().expect("address"));
            let asked: Arc<AtomicUsize> = Arc::default();
            let count = Arc::clone(&asked);
            std::thread::spawn(move || {
                for client in listener.incoming().flatten() {
                    count.fetch_add(1, Ordering::SeqCst);
                    drop(client);
                }
            });
            ListServer { address, asked }
        }

        fn launch(&self, network: &Network, seed: impl FnOnce(&Path)) -> Session {
            let (name, value) = network.plan();
            let lists = [("ORBWEAVE_TEST_DANGEROUS_LISTS", self.address.as_str()), ("ORBWEAVE_FILTER_DOWNLOADS", "on")];
            Session::launch_with(&[(name, value.as_str()), lists[0], lists[1]], seed)
        }
    }

    #[test]
    fn nothing_is_downloaded_or_checked_with_the_setting_off() {
        let (network, server) = (Network::start(), ListServer::start());
        let session = server.launch(&network, |data| {
            seed(data);
            for (name, _) in LISTS {
                std::fs::remove_file(data.join(format!("filters/{name}.txt"))).expect("remove");
            }
            std::fs::write(data.join("settings.json"), json!({ "privacy": { "safe_browsing": false } }).to_string()).expect("settings");
        });
        assert_eq!(state(&session, SETTING), json!("off"));
        let tab = session.open("http://danger.test/page");
        arrives(&session, &tab, "http://danger.test/page");
        assert_eq!(list(&session, "urlhaus-malware"), Value::Null);
        assert_eq!(server.asked.load(Ordering::SeqCst), 0);

        set(&session, SETTING, true);
        assert_eq!(state(&session, SETTING), json!("on"));
        eventually("a download", || (server.asked.load(Ordering::SeqCst) > 0).then_some(()));
        set(&session, SETTING, false);
        assert_eq!(state(&session, SETTING), json!("off"));
    }

    #[test]
    fn a_fresh_list_is_not_downloaded_again() {
        let (network, server) = (Network::start(), ListServer::start());
        let session = server.launch(&network, seed);
        loaded(&session);
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(server.asked.load(Ordering::SeqCst), 0);
        assert_eq!(list(&session, "phishing")["error"], Value::Null);
    }

    #[test]
    fn a_failed_download_is_reported_and_keeps_the_last_list() {
        let (network, server) = (Network::start(), ListServer::start());
        let session = server.launch(&network, |data| {
            seed(data);
            std::fs::remove_file(data.join("filters/phishing.txt")).expect("remove");
            let old = std::time::SystemTime::now() - Duration::from_secs(12 * 3600);
            let file = std::fs::File::options().write(true).open(data.join("filters/urlhaus-malware.txt")).expect("list");
            file.set_modified(old).expect("an old list");
        });
        let failed = |name: &str| {
            eventually("a failed download", || {
                let list = list(&session, name);
                list["error"].as_str().is_some_and(|error| error != "not downloaded yet").then_some(list)
            })
        };
        assert_eq!(failed("phishing")["rules"], json!(0));
        assert_eq!(failed("urlhaus-malware")["rules"], json!(1));
        let tab = session.open("http://safe.test/start");
        refused(&session, &tab, "http://danger.test/page");
        assert_eq!(navigate(&session, &tab, "http://shared.test/bad/page"), json!("http://shared.test/bad/page"));
    }
}
