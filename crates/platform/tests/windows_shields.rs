#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    scenario::start();
}

#[cfg(target_os = "windows")]
mod scenario {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use orbweave_platform::{
        App, Content, Event, Parent, Protections, Rect, Store, UserScript, WebViewId, WebViewOptions, World, protections, run, set_hidden,
        set_link_cleaning, set_protections,
    };

    const WATCHDOG: Duration = Duration::from_secs(180);
    const WAIT_LIMIT: Duration = Duration::from_secs(30);
    const COLD_START_LIMIT: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(50);

    const NETWORK_RULES: &str = r#"[
{"trigger":{"url-filter":"/ads/"},"action":{"type":"block"}},
{"trigger":{"url-filter":"^[^:]+://+([^:/]+\\.)?frames\\.localhost","load-type":["third-party"]},"action":{"type":"block"}},
{"trigger":{"url-filter":"/popup/","resource-type":["popup"]},"action":{"type":"block"}},
{"trigger":{"url-filter":"/forbidden","resource-type":["document"]},"action":{"type":"block"}},
{"trigger":{"url-filter":"/ads/allowed"},"action":{"type":"ignore-previous-rules"}}
]"#;

    const COSMETIC_RULES: &str = r#"[
{"trigger":{"url-filter":".*"},"action":{"type":"css-display-none","selector":".ad, .sponsor"}},
{"trigger":{"url-filter":".*","if-domain":["*page.localhost"]},"action":{"type":"css-display-none","selector":".promo"}}
]"#;

    #[derive(Clone, Debug)]
    struct Hit {
        path: String,
        headers: HashMap<String, String>,
    }

    static HITS: Mutex<Vec<Hit>> = Mutex::new(Vec::new());

    #[derive(Default)]
    struct State {
        page: Option<WebViewId>,
        port: u16,
        loads: usize,
        failures: Vec<String>,
        new_windows: Vec<String>,
        passed: usize,
    }

    type Step = Box<dyn FnOnce(&mut App)>;

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
        static STEPS: RefCell<VecDeque<(&'static str, Step)>> = const { RefCell::new(VecDeque::new()) };
        static TIMERS: RefCell<HashMap<u64, Step>> = RefCell::new(HashMap::new());
        static NEXT_TIMER: RefCell<u64> = const { RefCell::new(0) };
    }

    fn fail(message: &str) -> ! {
        eprintln!("FAIL: {message}");
        std::process::exit(1);
    }

    fn check(condition: bool, message: &str) {
        if !condition {
            fail(message);
        }
        STATE.with_borrow_mut(|state| state.passed += 1);
        println!("ok: {message}");
    }

    fn page() -> WebViewId {
        STATE.with_borrow(|state| state.page).unwrap_or_else(|| fail("web view missing"))
    }

    fn address(host: &str, path: &str) -> String {
        format!("http://{host}.localhost:{}{path}", STATE.with_borrow(|state| state.port))
    }

    fn step(label: &'static str, job: impl FnOnce(&mut App) + 'static) {
        STEPS.with_borrow_mut(|steps| steps.push_back((label, Box::new(job))));
    }

    fn next(app: &mut App) {
        match STEPS.with_borrow_mut(VecDeque::pop_front) {
            Some((label, job)) => {
                println!("step: {label}");
                job(app);
            }
            None => {
                println!("all {} checks passed", STATE.with_borrow(|state| state.passed));
                app.quit();
            }
        }
    }

    fn later(app: &mut App, delay: Duration, job: impl FnOnce(&mut App) + 'static) {
        let key = NEXT_TIMER.with_borrow_mut(|counter| {
            *counter += 1;
            *counter
        });
        TIMERS.with_borrow_mut(|timers| timers.insert(key, Box::new(job)));
        let proxy = app.proxy();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            proxy.send(Box::new(move |app| {
                if let Some(job) = TIMERS.with_borrow_mut(|timers| timers.remove(&key)) {
                    job(app);
                }
            }));
        });
    }

    fn poll(app: &mut App, label: &'static str, deadline: Instant, condition: impl Fn() -> bool + 'static) {
        if condition() {
            next(app);
        } else if Instant::now() > deadline {
            fail(&format!("timed out waiting for {label}; load failures: {:?}", STATE.with_borrow(|state| state.failures.clone())));
        } else {
            later(app, POLL, move |app| poll(app, label, deadline, condition));
        }
    }

    fn load(app: &mut App, url: String, limit: Duration) {
        HITS.lock().unwrap_or_else(|_| fail("server state")).clear();
        let before = STATE.with_borrow(|state| state.loads);
        app.load_url(page(), &url);
        poll(app, "a page load", Instant::now() + limit, move || STATE.with_borrow(|state| state.loads > before));
    }

    fn hits(path: &str) -> Vec<Hit> {
        let hits = HITS.lock().unwrap_or_else(|_| fail("server state"));
        hits.iter().filter(|hit| hit.path.starts_with(path)).cloned().collect()
    }

    fn expect_eval(app: &mut App, world: World, js: &str, expected: &'static str, label: &'static str) {
        app.eval(
            page(),
            world,
            js,
            Box::new(move |app, result| {
                match result {
                    Ok(value) => check(value == expected, &format!("{label}: got {value}")),
                    Err(error) => fail(&format!("{label}: {error}")),
                }
                next(app);
            }),
        );
    }

    fn lists() -> Vec<(String, String)> {
        vec![("shields-net".into(), String::new()), ("shields-css".into(), String::new())]
    }

    fn apply(app: &mut App, webview: WebViewId, lists: Vec<(String, String)>, expected: Result<(), &'static str>) {
        app.env_apply_rules(
            webview,
            lists,
            Box::new(move |app, result| {
                let matches = match (&result, expected) {
                    (Ok(()), Ok(())) => true,
                    (Err(error), Err(part)) => error.contains(part),
                    _ => false,
                };
                check(matches, &format!("rules applied as expected: {result:?}"));
                next(app);
            }),
        );
    }

    fn body(path: &str, port: u16) -> String {
        if !path.starts_with("/page") && !path.starts_with("/ads/article") {
            return "<!doctype html><title>Other</title>other".into();
        }
        format!(
            r#"<!doctype html><html><head><title>Shields</title></head><body>
<p class="ad" id="ad">ad</p><p class="promo" id="promo">promo</p><p id="text">text</p>
<img src="/ads/banner.gif"><img src="http://other.localhost:{port}/pixel.gif" referrerpolicy="unsafe-url">
<iframe src="http://frames.localhost:{port}/frame"></iframe><iframe src="/inner"></iframe>
<script>
window.early = getComputedStyle(document.getElementById("ad")).display;
window.statuses = Promise.all(["/ads/data", "/ads/allowed", "/plain"].map((path) => fetch(path).then((response) => response.status)));
</script></body></html>"#
        )
    }

    fn answer(stream: TcpStream, port: u16) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
            }
        }
        if path.is_empty() {
            return Ok(());
        }
        let body = body(&path, port);
        if let Ok(mut hits) = HITS.lock() {
            hits.push(Hit { path, headers });
        }
        write!(
            reader.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn serve() -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap_or_else(|error| fail(&format!("server: {error}")));
        let port = listener.local_addr().map(|address| address.port()).unwrap_or_default();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || answer(stream, port));
            }
        });
        port
    }

    fn handle(app: &mut App, event: Event) {
        match event {
            Event::Ready => setup(app),
            Event::LoadFinished { url, .. } if url.starts_with("http://") => STATE.with_borrow_mut(|state| state.loads += 1),
            Event::LoadFailed { url, error, .. } => STATE.with_borrow_mut(|state| state.failures.push(format!("{url}: {error}"))),
            Event::NewWindowRequested { url, .. } => STATE.with_borrow_mut(|state| state.new_windows.push(url)),
            _ => {}
        }
    }

    fn page_script(value: &str) -> UserScript {
        UserScript { source: format!("window.injected = (window.injected || \"\") + \"{value}\";"), world: World::Page, all_frames: false }
    }

    fn agent_script(value: &str) -> UserScript {
        UserScript {
            source: format!("globalThis.injected = (globalThis.injected || \"\") + \"{value}\";"),
            world: World::Agent,
            all_frames: false,
        }
    }

    fn setup(app: &mut App) {
        let host = app.create_host(800.0, 600.0);
        let webview = app.create_webview(WebViewOptions {
            parent: Parent::Host(host),
            frame: Rect::new(0.0, 0.0, 800.0, 600.0),
            store: Store::Ephemeral(1),
            content: Content::Url("about:blank".into()),
            user_scripts: vec![page_script("first"), agent_script("first")],
            transparent: false,
            agent: true,
            user_agent: None,
            session: None,
            https_upgrade: false,
        });
        STATE.with_borrow_mut(|state| {
            state.page = Some(webview);
            state.port = serve();
        });
        queue_steps();
        next(app);
    }

    fn queue_steps() {
        step("a broken list is refused", |app| {
            app.env_prepare_rules(
                vec![("broken".into(), r#"[{"trigger":{"url-filter":"(a|b)"},"action":{"type":"block"}}]"#.into())],
                Box::new(|app, result| {
                    check(result.is_err_and(|error| error.contains("url-filter")), "a broken list names its pattern");
                    next(app);
                }),
            );
        });
        step("lists are prepared", |app| {
            app.env_prepare_rules(
                vec![("shields-net".into(), NETWORK_RULES.into()), ("shields-css".into(), COSMETIC_RULES.into())],
                Box::new(|app, result| {
                    check(result.is_ok(), &format!("lists prepared: {result:?}"));
                    next(app);
                }),
            );
        });
        step("an unprepared list is refused", |app| {
            apply(app, page(), vec![("missing".into(), String::new())], Err("not prepared"));
        });
        step("an unknown web view is refused", |app| apply(app, WebViewId(9_999), Vec::new(), Err("unknown web view")));
        step("prepared lists are applied", |app| apply(app, page(), lists(), Ok(())));
        step("a page loads with Shields up", |app| load(app, address("page", "/page?id=7&utm_source=mail"), COLD_START_LIMIT));
        step("blocked requests get 403 and exceptions pass", |app| {
            expect_eval(app, World::Page, "return await window.statuses;", "[403,200,200]", "fetch statuses");
        });
        step("hidden elements never show", |app| {
            let js = "return [window.early, ...[\"ad\", \"promo\", \"text\"].map((id) => getComputedStyle(document.getElementById(id)).display)];";
            expect_eval(app, World::Page, js, "[\"none\",\"none\",\"none\",\"block\"]", "display values");
        });
        step("the server saw only allowed requests", |app| {
            check(hits("/ads/banner").is_empty() && hits("/ads/data").is_empty(), "blocked requests never reach the server");
            check(hits("/frame").is_empty(), "a blocked frame never reaches the server");
            check(!hits("/inner").is_empty() && !hits("/ads/allowed").is_empty(), "allowed requests reach the server");
            check(hits("/page").iter().all(|hit| hit.path == "/page?id=7"), "opened addresses lose tracking parameters");
            let signal = |path: &str| hits(path).iter().all(|hit| hit.headers.get("sec-gpc").is_some_and(|value| value == "1"));
            check(signal("/page") && signal("/plain") && signal("/pixel"), "requests carry the Global Privacy Control header");
            let expected = address("page", "/");
            let pixel = hits("/pixel");
            check(
                !pixel.is_empty() && pixel.iter().all(|hit| hit.headers.get("referer") == Some(&expected)),
                "other sites see only the origin",
            );
            next(app);
        });
        step("user scripts run in their worlds", |app| {
            expect_eval(app, World::Page, "return window.injected;", "first", "page script");
        });
        step("scripts are replaced", |app| {
            app.env_replace_scripts(page(), vec![page_script("second"), agent_script("second")]);
            load(app, address("elsewhere", "/page"), WAIT_LIMIT);
        });
        step("the new page script ran alone", |app| {
            expect_eval(app, World::Page, "return window.injected;", "second", "replaced page script");
        });
        step("the new agent script ran alone", |app| {
            expect_eval(app, World::Agent, "return globalThis.injected;", "second", "replaced agent script");
        });
        step("site rules stay on their site", |app| {
            let js = "return [\"ad\", \"promo\"].map((id) => getComputedStyle(document.getElementById(id)).display);";
            expect_eval(app, World::Page, js, "[\"none\",\"block\"]", "display values on another site");
        });
        step("popups named by a rule are dropped", |app| {
            expect_eval(app, World::Page, "window.open(\"/popup/one\"); return true;", "true", "named popup opened");
        });
        step("other windows are reported", |app| {
            expect_eval(app, World::Page, "window.open(\"/window/two\"); return true;", "true", "plain window opened");
        });
        step("only the allowed window is reported", |app| {
            poll(app, "a new window", Instant::now() + WAIT_LIMIT, || STATE.with_borrow(|state| !state.new_windows.is_empty()));
        });
        step("the blocked window is absent", |app| {
            let opened = STATE.with_borrow(|state| state.new_windows.clone());
            check(opened.len() == 1 && opened[0].ends_with("/window/two"), &format!("new windows: {opened:?}"));
            next(app);
        });
        step("a broad rule does not block the page itself", |app| load(app, address("page", "/ads/article"), WAIT_LIMIT));
        step("the page itself arrived", |app| {
            expect_eval(app, World::Page, "return document.title;", "Shields", "title of a page that matches a rule");
        });
        step("a rule that names documents blocks the page", |app| {
            HITS.lock().unwrap_or_else(|_| fail("server state")).clear();
            app.load_url(page(), &address("page", "/forbidden"));
            later(app, Duration::from_secs(2), |app| {
                check(hits("/forbidden").is_empty(), "a blocked document never reaches the server");
                next(app);
            });
        });
        step("protections can be switched at any time", |app| {
            let off =
                Protections { block_third_party_cookies: false, trim_referrer: false, global_privacy_control: false, ..protections() };
            set_protections(off);
            app.env_protect(page());
            app.env_protect(WebViewId(9_999));
            apply(app, page(), Vec::new(), Ok(()));
        });
        step("a page loads with Shields down", |app| load(app, address("page", "/page"), WAIT_LIMIT));
        step("nothing is blocked or hidden", |app| {
            let js = "return [...await window.statuses, window.early];";
            expect_eval(app, World::Page, js, "[200,200,200,\"block\"]", "statuses and display with Shields down");
        });
        step("the privacy header is gone", |app| {
            check(hits("/page").iter().all(|hit| !hit.headers.contains_key("sec-gpc")), "no Global Privacy Control header");
            next(app);
        });
    }

    pub fn start() {
        set_hidden(true);
        set_link_cleaning(true);
        let data = std::env::temp_dir().join(format!("orbweave-shields-{}", std::process::id()));
        unsafe { std::env::set_var("ORBWEAVE_DATA_DIR", &data) };
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            fail("the scenario took too long");
        });
        run(handle)
    }
}
