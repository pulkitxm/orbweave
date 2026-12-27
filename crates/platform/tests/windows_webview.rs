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
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use orbweave_platform::{
        App, Content, Cookie, Corners, DialogKind, Event, HostId, Key, Modifiers, Parent, Rect, Store, UserScript, WebViewId,
        WebViewOptions, WindowId, WindowOptions, World, run, set_chrome_resolver,
    };

    const HOST_SIZE: (f64, f64) = (800.0, 600.0);
    const WATCHDOG: Duration = Duration::from_secs(180);
    const WAIT_LIMIT: Duration = Duration::from_secs(20);
    const COLD_START_LIMIT: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(50);
    const COOKIE_STORE: Store = Store::Persistent(*b"orbweave-test-01");
    const PROBE_STORE: Store = Store::Persistent(*b"orbweave-probe-1");

    const CHROME_HTML: &str = r#"<!doctype html><html><head><title>Chrome</title></head><body>
<script>
window.orbweave = { receive(message) { window.lastMessage = message; } };
window.chrome.webview.postMessage(JSON.stringify({ type: "ready" }));
</script></body></html>"#;

    const PAGE_A: &str = r#"<!doctype html><html><head><title>Page A</title>
<style>html,body{margin:0}#hit{position:absolute;left:0;top:0;width:200px;height:200px;background:#c33}#field{position:absolute;left:0;top:260px}</style>
</head><body><div id="hit"></div><input id="field"><p style="position:absolute;top:320px">Hello orbweave find me</p>
<div style="height:5000px"></div>
<script>
window.clicks = [];
document.getElementById("hit").addEventListener("click", (event) => window.clicks.push(event.isTrusted));
</script></body></html>"#;

    const PAGE_B: &str = "<!doctype html><html><head><title>Page B</title></head><body>second page</body></html>";

    const FILE_PAGE: &str =
        "<!doctype html><html><head><title>File Page</title><script src=\"sibling.js\"></script></head><body>from disk</body></html>";

    const FILE_SCRIPT: &str = "window.siblingLoaded = \"sibling\";";

    const ATTACHMENT_BODY: &str = "orbweave attachment body";

    const SERVED_PAGE: &str = "<!doctype html><html><head><title>Served</title></head><body>served page</body></html>";

    const FAILURE_PAGE: &str = "return [document.querySelector(\"h1\")?.textContent, document.getElementById(\"happened\")?.textContent, document.activeElement?.id].join(\" \");";

    const FAILURE_WORDS: &str = "This page did not open The site refused the connection. retry";

    const LINK_BODY: &str = "<!doctype html><a href=\"/one\" style=\"position:fixed;left:0;top:0;width:200px;height:100px\">one</a>";
    const DARK_BODY: &str =
        "<!doctype html><meta name=\"color-scheme\" content=\"dark\"><body style=\"background:rgb(32,48,64)\">dark</body>";
    const DARK_COLOR: [u8; 3] = [32, 48, 64];
    const SLOW_ANSWER: Duration = Duration::from_millis(1500);
    const LAST_LOOK: Duration = Duration::from_millis(500);
    static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    const CLIPBOARD_TEXT: &str = "orbweave clipboard check \u{e9}";

    #[derive(Default)]
    struct State {
        window: Option<WindowId>,
        host: Option<HostId>,
        chrome: Option<WebViewId>,
        page: Option<WebViewId>,
        restored: Option<WebViewId>,
        extra: Option<WebViewId>,
        file_dir: Option<PathBuf>,
        server_port: u16,
        downloads_started: Vec<(u32, String)>,
        downloads_finished: Vec<(u32, Option<PathBuf>, Option<String>)>,
        loads: HashMap<WebViewId, usize>,
        chrome_messages: Vec<String>,
        agent_messages: Vec<String>,
        token: String,
        session: Vec<u8>,
        probe: Option<WebViewId>,
        probe_failures: Vec<String>,
        closed_url: String,
        closed_port: u16,
        crash_expected: bool,
        upload: Option<PathBuf>,
        choosers: Vec<bool>,
        terminated: Vec<WebViewId>,
        survivor: Option<WebViewId>,
        dialogs: Vec<(DialogKind, String, Option<String>)>,
        new_windows: Vec<(String, bool)>,
        behind: Vec<(String, bool)>,
        left: Option<WebViewId>,
        waiting: Option<WebViewId>,
        pixels: Vec<[u8; 3]>,
        permissions: Vec<(String, String)>,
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
        if condition {
            STATE.with_borrow_mut(|state| state.passed += 1);
            println!("ok: {message}");
        } else {
            fail(message);
        }
    }

    fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
        STATE.with_borrow_mut(f)
    }

    fn id(pick: impl FnOnce(&State) -> Option<WebViewId>) -> WebViewId {
        STATE.with_borrow(pick).unwrap_or_else(|| fail("web view missing"))
    }

    fn page() -> WebViewId {
        id(|state| state.page)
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

    fn wait_until(app: &mut App, label: &'static str, condition: impl Fn(&App) -> bool + 'static) {
        poll(app, label, Instant::now() + WAIT_LIMIT, condition);
    }

    fn poll(app: &mut App, label: &'static str, deadline: Instant, condition: impl Fn(&App) -> bool + 'static) {
        if condition(app) {
            next(app);
        } else if Instant::now() > deadline {
            fail(&format!("timed out waiting for {label}"));
        } else {
            later(app, POLL, move |app| poll(app, label, deadline, condition));
        }
    }

    fn expect_eval(app: &mut App, webview: WebViewId, world: World, js: &str, expected: impl Into<String>, label: &'static str) {
        let expected = expected.into();
        app.eval(
            webview,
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

    fn eventually(app: &mut App, webview: WebViewId, js: &'static str, expected: &'static str, label: &'static str) {
        retry_eval(app, webview, js, expected, label, Instant::now());
    }

    fn retry_eval(app: &mut App, webview: WebViewId, js: &'static str, expected: &'static str, label: &'static str, started: Instant) {
        app.eval(
            webview,
            World::Page,
            js,
            Box::new(move |app, result| match result {
                Ok(value) if value == expected => {
                    check(true, &format!("{label}: got {value}"));
                    next(app);
                }
                Ok(value) if started.elapsed() > WAIT_LIMIT => fail(&format!("{label}: got {value}")),
                Err(error) => fail(&format!("{label}: {error}")),
                Ok(_) => later(app, POLL, move |app| retry_eval(app, webview, js, expected, label, started)),
            }),
        );
    }

    fn loads(webview: WebViewId) -> usize {
        STATE.with_borrow(|state| state.loads.get(&webview).copied().unwrap_or(0))
    }

    fn data_url(html: &str) -> String {
        let mut url = String::from("data:text/html;charset=utf-8,");
        for byte in html.bytes() {
            if byte.is_ascii_alphanumeric() || b".-_~".contains(&byte) {
                url.push(char::from(byte));
            } else {
                url.push_str(&format!("%{byte:02X}"));
            }
        }
        url
    }

    fn file_url(path: &std::path::Path) -> String {
        format!("file:///{}", path.display().to_string().replace('\\', "/"))
    }

    fn png_size(png: &[u8]) -> Option<(u32, u32)> {
        if png.len() < 24 || &png[1..4] != b"PNG" || &png[12..16] != b"IHDR" {
            return None;
        }
        let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
        Some((width, height))
    }

    const EARLY_CLOSES: [u64; 12] = [0, 5, 10, 20, 40, 60, 80, 120, 160, 240, 400, 800];

    fn close_while_opening(app: &mut App, mut delays: Vec<u64>) {
        let Some(delay) = delays.pop() else {
            return later(app, Duration::from_secs(3), next);
        };
        let window = app.create_window(WindowOptions { title: "early".into(), frame: None, min_size: (400.0, 300.0) });
        let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
        let opening = [Parent::Window(window), Parent::Host(host)].map(|parent| {
            let mut options = page_options(parent, Content::Url(data_url(PAGE_A)));
            options.store = PROBE_STORE;
            app.create_webview(options)
        });
        later(app, Duration::from_millis(delay), move |app| {
            app.close_window(window);
            app.destroy_webview(opening[1]);
            close_while_opening(app, delays);
        });
    }

    fn page_options(parent: Parent, content: Content) -> WebViewOptions {
        WebViewOptions {
            parent,
            frame: Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1),
            store: Store::Ephemeral(2),
            content,
            user_scripts: vec![
                UserScript {
                    source: "window.agentValue = \"agent-only\"; window.webkit.messageHandlers.agent.postMessage(JSON.stringify({ hello: \"from agent\" }));".into(),
                    world: World::Agent,
                    all_frames: false,
                },
                UserScript { source: "window.pageValue = \"page-only\";".into(), world: World::Page, all_frames: false },
            ],
            transparent: false,
            agent: true,
            user_agent: None,
            session: None,
            https_upgrade: false,
        }
    }

    fn handle(app: &mut App, event: Event) {
        match event {
            Event::Ready => setup(app),
            Event::LoadFinished { webview, .. } => with_state(|state| *state.loads.entry(webview).or_default() += 1),
            Event::LoadFailed { webview, url, error } if STATE.with_borrow(|state| state.probe == Some(webview)) => {
                with_state(|state| state.probe_failures.push(format!("{url}: {error}")));
            }
            Event::LoadFailed { url, error, .. } => fail(&format!("load failed for {url}: {error}")),
            Event::Dialog { webview, .. } if STATE.with_borrow(|state| state.waiting == Some(webview)) => {
                check(app.show_dialog_in_page(webview), "question over the page");
            }
            Event::Dialog { kind, message, default, reply, .. } => {
                with_state(|state| state.dialogs.push((kind, message, default)));
                reply(match kind {
                    DialogKind::Prompt => Some("Ada".to_string()),
                    DialogKind::Confirm => Some(String::new()),
                    DialogKind::Alert | DialogKind::BeforeUnload => None,
                });
            }
            Event::NewWindowRequested { url, user_gesture, behind, .. } => with_state(|state| {
                state.behind.push((url.clone(), behind));
                state.new_windows.push((url, user_gesture));
            }),
            Event::FileChooser { multiple, reply, .. } => {
                let upload = with_state(|state| {
                    state.choosers.push(multiple);
                    state.upload.clone()
                });
                reply(upload.into_iter().collect());
            }
            Event::PermissionRequested { origin, kind, reply, .. } => {
                with_state(|state| state.permissions.push((origin, kind)));
                reply(false);
            }
            Event::ChromeMessage { json, .. } => with_state(|state| state.chrome_messages.push(json)),
            Event::AgentMessage { json, .. } => with_state(|state| state.agent_messages.push(json)),
            Event::DownloadStarted { id, suggested_name, .. } => with_state(|state| state.downloads_started.push((id, suggested_name))),
            Event::DownloadFinished { id, path, error } => with_state(|state| state.downloads_finished.push((id, path, error))),
            Event::WebProcessTerminated { webview } if STATE.with_borrow(|state| state.crash_expected) => {
                with_state(|state| state.terminated.push(webview));
            }
            Event::WebProcessTerminated { .. } => fail("web content process terminated"),
            _ => {}
        }
    }

    fn setup(app: &mut App) {
        let window = app.create_window(WindowOptions { title: "orbweave test".into(), frame: None, min_size: (400.0, 300.0) });
        let host = app.create_host(HOST_SIZE.0, HOST_SIZE.1);
        let (width, height) = app.window_size(window);
        let chrome = app.create_webview(WebViewOptions {
            parent: Parent::Window(window),
            frame: Rect::new(0.0, 0.0, width, height),
            store: Store::Ephemeral(1),
            content: Content::Chrome { path: "index.html".into() },
            user_scripts: Vec::new(),
            transparent: true,
            agent: false,
            user_agent: None,
            session: None,
            https_upgrade: false,
        });
        let page = app.create_webview(page_options(Parent::Host(host), Content::Url(data_url(PAGE_A))));
        with_state(|state| {
            state.window = Some(window);
            state.host = Some(host);
            state.chrome = Some(chrome);
            state.page = Some(page);
        });
        queue_steps();
        next(app);
    }

    fn queue_steps() {
        step("chrome loads from orbweave:// and posts ready", |app| {
            let chrome = id(|state| state.chrome);
            poll(app, "chrome ready", Instant::now() + COLD_START_LIMIT, move |_| {
                loads(chrome) > 0 && STATE.with_borrow(|state| state.chrome_messages.iter().any(|json| json.contains("\"ready\"")))
            });
        });
        step("post_to_chrome reaches window.orbweave.receive", |app| {
            let chrome = id(|state| state.chrome);
            app.post_to_chrome(chrome, "{\"type\":\"toast\",\"message\":\"Copied URL\"}");
            expect_eval(app, chrome, World::Page, "return window.lastMessage.message;", "Copied URL", "chrome received toast");
        });
        step("page loads in the host", |app| {
            let page = page();
            wait_until(app, "page load", move |_| loads(page) > 0);
        });
        step("page world cannot see agent globals", |app| {
            expect_eval(
                app,
                page(),
                World::Page,
                "return [typeof window.agentValue, window.pageValue];",
                "[\"undefined\",\"page-only\"]",
                "page world isolation",
            );
        });
        step("agent world cannot see page globals", |app| {
            expect_eval(
                app,
                page(),
                World::Agent,
                "return [window.agentValue, typeof window.pageValue];",
                "[\"agent-only\",\"undefined\"]",
                "agent world isolation",
            );
        });
        step("agent eval awaits promises", |app| {
            expect_eval(app, page(), World::Agent, "await new Promise((r) => setTimeout(r, 20)); return 41 + 1;", "42", "awaited result");
        });
        step("agent world message arrives", |app| {
            wait_until(app, "agent message", |_| {
                STATE.with_borrow(|state| state.agent_messages.iter().any(|json| json.contains("from agent")))
            });
        });
        step("agent messages that JSON cannot encode arrive as null", |app| {
            expect_eval(
                app,
                page(),
                World::Agent,
                "window.webkit.messageHandlers.agent.postMessage([NaN, new Date(0)]); return \"sent\";",
                "sent",
                "unencodable agent message posted",
            );
        });
        step("unencodable agent message is delivered", |app| {
            wait_until(app, "null agent message", |_| STATE.with_borrow(|state| state.agent_messages.iter().any(|json| json == "null")));
        });
        step("background host page is visible", |app| {
            expect_eval(app, page(), World::Page, "return document.visibilityState;", "visible", "visibility in host");
        });
        step("requestAnimationFrame runs in the host", |app| {
            let js = "return await new Promise((resolve) => { let quick = 0; let all = 0; let last = performance.now(); const tick = () => { const now = performance.now(); if (now - last < 100) quick += 1; last = now; all += 1; if (quick === 10 || all === 40) resolve(quick === 10); else requestAnimationFrame(tick); }; requestAnimationFrame(tick); });";
            expect_eval(app, page(), World::Page, js, "true", "ten quick rAF frames among forty");
        });
        step("snapshot PNG matches the view size", |app| {
            app.snapshot(
                page(),
                None,
                Box::new(|app, result| {
                    let image = result.unwrap_or_else(|error| fail(&format!("snapshot: {error}")));
                    let header = png_size(&image.png);
                    check(header == Some((image.width, image.height)), &format!("PNG header {header:?}"));
                    let scale = image.width as f64 / HOST_SIZE.0;
                    check(scale >= 1.0, &format!("backing scale {scale}"));
                    check((image.height as f64 - HOST_SIZE.1 * scale).abs() <= 1.0, &format!("snapshot {}x{}", image.width, image.height));
                    next(app);
                }),
            );
        });
        step("script dialogs are answered by the app", |app| {
            let page = page();
            app.eval(
                page,
                World::Page,
                "alert(\"note\"); return [confirm(\"sure?\"), prompt(\"name?\", \"guest\")];",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("[true,\"Ada\"]"), &format!("dialog answers {result:?}"));
                    let dialogs = STATE.with_borrow(|state| state.dialogs.clone());
                    let kinds: Vec<DialogKind> = dialogs.iter().map(|(kind, _, _)| *kind).collect();
                    check(kinds == [DialogKind::Alert, DialogKind::Confirm, DialogKind::Prompt], &format!("dialog kinds {kinds:?}"));
                    check(dialogs[2].1 == "name?" && dialogs[2].2.as_deref() == Some("guest"), &format!("prompt text {:?}", dialogs[2]));
                    next(app);
                }),
            );
        });
        step("window.open asks the app for a new window", |app| {
            let page = page();
            app.eval(
                page,
                World::Page,
                "return String(window.open(\"https://example.com/popup\"));",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("null"), &format!("window.open result {result:?}"));
                    wait_until(app, "new window request", |_| {
                        STATE.with_borrow(|state| state.new_windows.iter().any(|(url, _)| url == "https://example.com/popup"))
                    });
                }),
            );
        });
        step("page zoom changes the CSS viewport", |app| {
            app.set_zoom(page(), 2.0);
            eventually(app, page(), "return window.innerWidth;", "400", "zoomed viewport");
        });
        step("page zoom resets", |app| {
            app.set_zoom(page(), 1.0);
            eventually(app, page(), "return window.innerWidth;", "800", "reset viewport");
        });
        step("set_frame resizes the page", |app| {
            app.set_frame(page(), Rect::new(0.0, 0.0, 640.0, 480.0));
            eventually(app, page(), "return [window.innerWidth, window.innerHeight].join(\"x\");", "640x480", "resized viewport");
        });
        step("set_frame restores the size", |app| {
            app.set_frame(page(), Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1));
            eventually(app, page(), "return [window.innerWidth, window.innerHeight].join(\"x\");", "800x600", "restored viewport");
        });
        step("the clipboard round-trips text", |app| {
            app.clipboard_set(CLIPBOARD_TEXT);
            let read = app.clipboard_get();
            check(read.as_deref() == Some(CLIPBOARD_TEXT), &format!("clipboard {read:?}"));
            next(app);
        });
        step("native click is trusted", |app| {
            app.native_click(page(), 50.0, 50.0, 0, 1);
            eventually(app, page(), "return window.clicks;", "[true]", "trusted click");
        });
        step("native text and keys edit an input", |app| {
            let page = page();
            app.eval(
                page,
                World::Page,
                "document.getElementById(\"field\").focus(); return document.activeElement.id;",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("field"), "input focused");
                    app.native_text(page, "hé!");
                    app.native_key(page, Key::Named("Backspace"), Modifiers::default());
                    eventually(app, page, "return document.getElementById(\"field\").value;", "hé", "typed value");
                }),
            );
        });
        step("find in page", |app| {
            app.find(
                page(),
                "find me",
                false,
                Box::new(|app, result| {
                    check(result == Ok(true), "find match");
                    app.find(
                        page(),
                        "zz-not-present-zz",
                        false,
                        Box::new(|app, result| {
                            check(result == Ok(false), "find miss");
                            next(app);
                        }),
                    );
                }),
            );
        });
        step("native scroll moves the page", |app| {
            app.eval(
                page(),
                World::Page,
                "window.scrollTo(0, 0); return window.scrollY;",
                Box::new(|app, _| {
                    app.native_scroll(page(), 300.0, 300.0, 0.0, 400.0);
                    eventually(app, page(), "return window.scrollY > 0;", "true", "scrolled");
                }),
            );
        });
        step("file URLs load from disk", |app| {
            let dir = std::env::temp_dir().join(format!("orbweave-file-check-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap_or_else(|error| fail(&format!("temp dir: {error}")));
            let file = dir.join("index.html");
            std::fs::write(&file, FILE_PAGE).unwrap_or_else(|error| fail(&format!("temp file: {error}")));
            std::fs::write(dir.join("sibling.js"), FILE_SCRIPT).unwrap_or_else(|error| fail(&format!("temp script: {error}")));
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            let mut options = page_options(Parent::Host(host), Content::Url(file_url(&file)));
            options.user_scripts.clear();
            let extra = app.create_webview(options);
            with_state(|state| {
                state.extra = Some(extra);
                state.file_dir = Some(dir);
            });
            wait_until(app, "file page load", move |_| loads(extra) > 0);
        });
        step("file page content is readable", |app| {
            let extra = id(|state| state.extra);
            expect_eval(
                app,
                extra,
                World::Page,
                "return [document.title, window.siblingLoaded ?? null];",
                "[\"File Page\",\"sibling\"]",
                "file page and sibling script",
            );
        });
        step("attachment responses download into the Downloads folder", |app| {
            let extra = id(|state| state.extra);
            let port = STATE.with_borrow(|state| state.server_port);
            app.load_url(extra, &format!("http://127.0.0.1:{port}/report.txt"));
            wait_until(app, "attachment download", |_| STATE.with_borrow(|state| !state.downloads_finished.is_empty()));
        });
        step("downloaded attachment has the served bytes", |app| {
            let (started, finished) = STATE.with_borrow(|state| (state.downloads_started.clone(), state.downloads_finished.clone()));
            let (download, path, error) = finished.first().cloned().unwrap_or_else(|| fail("no finished download"));
            check(error.is_none(), &format!("download error {error:?}"));
            check(started.iter().any(|(started_id, _)| *started_id == download), &format!("download started {started:?}"));
            let path = path.unwrap_or_else(|| fail("download has no path"));
            let body = std::fs::read_to_string(&path).unwrap_or_else(|error| fail(&format!("read download: {error}")));
            let _ = std::fs::remove_file(&path);
            check(body == ATTACHMENT_BODY, &format!("download body {body:?}"));
            check(path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("orbweave-download-check")), "download name");
            let extra = id(|state| state.extra);
            app.destroy_webview(extra);
            if let Some(dir) = STATE.with_borrow(|state| state.file_dir.clone()) {
                let _ = std::fs::remove_dir_all(dir);
            }
            next(app);
        });
        step("a served page loads in a probe view", |app| {
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            let port = STATE.with_borrow(|state| state.server_port);
            let mut options = page_options(Parent::Host(host), Content::Url(format!("http://127.0.0.1:{port}/page")));
            options.user_scripts.clear();
            options.store = PROBE_STORE;
            let probe = app.create_webview(options);
            with_state(|state| state.probe = Some(probe));
            wait_until(app, "served page", move |_| loads(probe) > 0);
        });
        step("permission requests reach the app with the page origin", |app| {
            let probe = id(|state| state.probe);
            let port = STATE.with_borrow(|state| state.server_port);
            app.eval(
                probe,
                World::Page,
                "return await Notification.requestPermission();",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("denied"), &format!("permission answer {result:?}"));
                    let permissions = STATE.with_borrow(|state| state.permissions.clone());
                    let origin = format!("http://127.0.0.1:{port}");
                    check(
                        permissions.iter().any(|(seen, kind)| *seen == origin && kind == "notifications"),
                        &format!("permission request {permissions:?}"),
                    );
                    next(app);
                }),
            );
        });
        step("file inputs ask the app for files", |app| {
            let probe = id(|state| state.probe);
            let upload = std::env::temp_dir().join(format!("orbweave-upload-check-{}.txt", std::process::id()));
            std::fs::write(&upload, "upload body").unwrap_or_else(|error| fail(&format!("upload file: {error}")));
            with_state(|state| state.upload = Some(upload));
            app.eval(
                probe,
                World::Page,
                "const input = document.createElement(\"input\"); input.type = \"file\"; input.id = \"upload\"; input.style = \"position:fixed;left:0;top:0;width:200px;height:100px\"; document.body.append(input); return \"added\";",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("added"), &format!("file input {result:?}"));
                    app.native_click(probe, 40.0, 10.0, 0, 1);
                    eventually(app, probe, "return document.getElementById(\"upload\").files.length;", "1", "chosen file count");
                }),
            );
        });
        step("the chosen file reaches the page", |app| {
            let probe = id(|state| state.probe);
            let choosers = STATE.with_borrow(|state| state.choosers.clone());
            check(choosers == [false], &format!("file chooser requests {choosers:?}"));
            app.eval(
                probe,
                World::Page,
                "return await document.getElementById(\"upload\").files[0].text();",
                Box::new(|app, result| {
                    check(result.as_deref() == Ok("upload body"), &format!("uploaded body {result:?}"));
                    if let Some(upload) = with_state(|state| state.upload.take()) {
                        let _ = std::fs::remove_file(upload);
                    }
                    next(app);
                }),
            );
        });
        step("a link download without a navigation finishes", |app| {
            let probe = id(|state| state.probe);
            let before = STATE.with_borrow(|state| state.downloads_finished.len());
            app.eval(
                probe,
                World::Page,
                "const link = document.createElement(\"a\"); link.href = URL.createObjectURL(new Blob([\"blob body\"])); link.download = \"orbweave-blob-check.txt\"; document.body.append(link); link.click(); return \"clicked\";",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("clicked"), &format!("blob link {result:?}"));
                    wait_until(app, "blob download", move |_| STATE.with_borrow(|state| state.downloads_finished.len() > before));
                }),
            );
        });
        step("a later failed load is still reported", |app| {
            let finished = STATE.with_borrow(|state| state.downloads_finished.last().cloned());
            if let Some((_, Some(path), _)) = finished {
                let _ = std::fs::remove_file(path);
            }
            let probe = id(|state| state.probe);
            let closed = TcpListener::bind("127.0.0.1:0")
                .and_then(|listener| listener.local_addr())
                .map(|address| address.port())
                .unwrap_or_else(|error| fail(&format!("closed port: {error}")));
            let url = format!("http://127.0.0.1:{closed}/page");
            with_state(|state| {
                state.closed_url = url.clone();
                state.closed_port = closed;
            });
            app.load_url(probe, &url);
            wait_until(app, "load failure", |_| STATE.with_borrow(|state| !state.probe_failures.is_empty()));
        });
        step("a failed load shows the page of the browser", |app| {
            eventually(app, id(|state| state.probe), FAILURE_PAGE, FAILURE_WORDS, "failure page");
        });
        step("the failed address stays and back is open", |app| {
            let probe = id(|state| state.probe);
            let url = STATE.with_borrow(|state| state.closed_url.clone());
            check(app.url(probe).as_deref() == Some(url.as_str()), &format!("failed address {:?}", app.url(probe)));
            check(app.can_go_back(probe) && !app.can_go_forward(probe), "back is open and forward is not");
            let before = loads(probe);
            app.go_back(probe);
            wait_until(app, "the page before the failed one", move |app| loads(probe) > before && app.can_go_forward(probe));
        });
        step("forward returns to the failed address", |app| {
            let probe = id(|state| state.probe);
            let before = STATE.with_borrow(|state| state.probe_failures.len());
            app.go_forward(probe);
            wait_until(app, "second load failure", move |_| STATE.with_borrow(|state| state.probe_failures.len() > before));
        });
        step("the failure page is back", |app| {
            eventually(app, id(|state| state.probe), FAILURE_PAGE, FAILURE_WORDS, "failure page after forward");
        });
        step("try again loads the wanted address", |app| {
            let probe = id(|state| state.probe);
            let before = loads(probe);
            serve_pages(STATE.with_borrow(|state| state.closed_port));
            app.eval(
                probe,
                World::Page,
                "document.getElementById(\"retry\").click(); return \"clicked\";",
                Box::new(move |app, _| {
                    wait_until(app, "the page after trying again", move |app| {
                        let url = STATE.with_borrow(|state| state.closed_url.clone());
                        loads(probe) > before && app.url(probe) == Some(url) && app.title(probe).as_deref() == Some("Served")
                    });
                }),
            );
        });
        step("trying again adds nothing to the history", |app| {
            let probe = id(|state| state.probe);
            check(app.can_go_back(probe) && !app.can_go_forward(probe), "the page took the place of the failure");
            next(app);
        });
        step("views and windows can close while a view still opens", |app| close_while_opening(app, EARLY_CLOSES.to_vec()));
        step("probe view goes away", |app| {
            let (failures, url) = STATE.with_borrow(|state| (state.probe_failures.clone(), state.closed_url.clone()));
            check(failures.iter().any(|failure| failure.starts_with(&url)), &format!("failure {failures:?}"));
            let probe = id(|state| state.probe);
            app.destroy_webview(probe);
            next(app);
        });
        step("reparent into the window keeps JS state", |app| {
            app.eval(
                page(),
                World::Page,
                "window.token = Math.random().toString(36).slice(2); return window.token;",
                Box::new(|app, result| {
                    let token = result.unwrap_or_else(|error| fail(&format!("token: {error}")));
                    with_state(|state| state.token = token);
                    let window = STATE.with_borrow(|state| state.window).unwrap_or_else(|| fail("window missing"));
                    app.reparent(page(), Parent::Window(window));
                    app.raise(page());
                    next(app);
                }),
            );
        });
        step("token survives the move to the window", |app| {
            let token = STATE.with_borrow(|state| state.token.clone());
            expect_eval(app, page(), World::Page, "return window.token;", token, "token after reparent");
        });
        step("reparent back into the host keeps JS state", |app| {
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            app.reparent(page(), Parent::Host(host));
            let token = STATE.with_borrow(|state| state.token.clone());
            expect_eval(app, page(), World::Page, "return window.token;", token, "token after returning to host");
        });
        step("PDF export", |app| {
            app.print_pdf(
                page(),
                Box::new(|app, result| {
                    let pdf = result.unwrap_or_else(|error| fail(&format!("pdf: {error}")));
                    check(pdf.starts_with(b"%PDF"), "PDF magic");
                    next(app);
                }),
            );
        });
        step("a background page can sleep and wake with its state", |app| {
            app.suspend(
                page(),
                Box::new(|app, result| {
                    check(result.is_ok(), &format!("suspend {result:?}"));
                    let token = STATE.with_borrow(|state| state.token.clone());
                    expect_eval(app, page(), World::Page, "return window.token;", token, "token after waking");
                }),
            );
        });
        step("woken page keeps running timers", |app| {
            app.resume(page());
            expect_eval(
                app,
                page(),
                World::Page,
                "await new Promise((r) => setTimeout(r, 20)); return \"awake\";",
                "awake",
                "timers after waking",
            );
        });
        step("cookies keep domain dots and attributes", |app| {
            let expires = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) + 3600.0;
            let cookies = vec![
                Cookie {
                    name: "sid".into(),
                    value: "abc".into(),
                    domain: ".example.com".into(),
                    path: "/".into(),
                    expires: Some(expires.floor()),
                    secure: true,
                    http_only: true,
                    same_site: Some("Lax".into()),
                },
                Cookie {
                    name: "host".into(),
                    value: "only".into(),
                    domain: "www.example.com".into(),
                    path: "/app".into(),
                    expires: None,
                    secure: false,
                    http_only: false,
                    same_site: Some("Strict".into()),
                },
            ];
            app.set_cookies(
                COOKIE_STORE,
                cookies,
                Box::new(move |app, result| {
                    check(result.is_ok(), &format!("set cookies {result:?}"));
                    app.cookies(
                        COOKIE_STORE,
                        Box::new(move |app, result| {
                            let cookies = result.unwrap_or_else(|error| fail(&format!("read cookies: {error}")));
                            let sid = cookies.iter().find(|c| c.name == "sid").unwrap_or_else(|| fail("sid missing"));
                            check(sid.domain == ".example.com", &format!("domain dot kept: {}", sid.domain));
                            check(sid.http_only && sid.secure, "HttpOnly and Secure kept");
                            check(sid.same_site.as_deref() == Some("Lax"), &format!("SameSite {:?}", sid.same_site));
                            check(sid.expires.is_some_and(|e| (e - expires.floor()).abs() < 1.0), &format!("expiry {:?}", sid.expires));
                            let host = cookies.iter().find(|c| c.name == "host").unwrap_or_else(|| fail("host cookie missing"));
                            check(host.domain == "www.example.com" && host.path == "/app", "host-only cookie kept");
                            check(host.expires.is_none() && host.same_site.as_deref() == Some("Strict"), "session cookie kept");
                            next(app);
                        }),
                    );
                }),
            );
        });
        step("clearing a store removes its cookies", |app| {
            app.clear_store(
                COOKIE_STORE,
                Box::new(|app, result| {
                    check(result.is_ok(), "store cleared");
                    app.cookies(
                        COOKIE_STORE,
                        Box::new(|app, result| {
                            check(result.map(|c| c.is_empty()) == Ok(true), "no cookies after clear");
                            next(app);
                        }),
                    );
                }),
            );
        });
        step("second navigation builds history", |app| {
            let page = page();
            app.load_url(page, &data_url(PAGE_B));
            wait_until(app, "page B", move |app| loads(page) >= 2 && app.can_go_back(page));
        });
        step("back returns to page A", |app| {
            let page = page();
            let before = loads(page);
            app.go_back(page);
            wait_until(app, "page A again", move |app| {
                loads(page) > before && app.title(page).as_deref() == Some("Page A") && app.can_go_forward(page)
            });
        });
        step("forward returns to page B", |app| {
            let page = page();
            let before = loads(page);
            app.go_forward(page);
            wait_until(app, "page B again", move |app| {
                loads(page) > before && app.title(page).as_deref() == Some("Page B") && app.can_go_back(page)
            });
        });
        step("session state restores into a fresh web view", |app| {
            let state = app.session_state(page()).unwrap_or_else(|| fail("no session state"));
            check(!state.is_empty(), &format!("session state has {} bytes", state.len()));
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            let mut options = page_options(Parent::Host(host), Content::Url("about:blank".into()));
            options.user_scripts.clear();
            let restored = app.create_webview(options);
            with_state(|s| {
                s.restored = Some(restored);
                s.session = state;
            });
            wait_until(app, "about:blank in restored view", move |_| loads(restored) > 0);
        });
        step("restore keeps back history", |app| {
            let restored = id(|state| state.restored);
            let bytes = STATE.with_borrow(|state| state.session.clone());
            let before = loads(restored);
            check(app.restore_session_state(restored, &bytes), "restore accepted");
            wait_until(app, "restored history", move |app| {
                loads(restored) > before && app.can_go_back(restored) && app.url(restored).is_some_and(|url| url.contains("Page%20B"))
            });
        });
        step("restored view shows page B", |app| {
            let restored = id(|state| state.restored);
            expect_eval(app, restored, World::Page, "return document.title;", "Page B", "restored document");
        });
        step("a page with one address behind it is open", |app| open_in_host(app, "/old", None));
        step("its history can be saved", |app| {
            let old = id(|state| state.left);
            wait_until(app, "a saved history", move |app| loads(old) > 0 && app.session_state(old).is_some());
        });
        step("a view wakes with the saved history", |app| {
            let old = id(|state| state.left);
            let session = app.session_state(old);
            app.destroy_webview(old);
            asked_paths();
            open_in_host(app, "/old", session);
        });
        step("a view that is left while it wakes keeps the way back", |app| {
            let left = id(|state| state.left);
            let new = served("/new");
            app.load_url(left, &new);
            wait_until(app, "the new page", move |app| {
                loads(left) > 0 && app.url(left).as_deref() == Some(new.as_str()) && app.can_go_back(left)
            });
        });
        step("only the new page was asked for, and back leads to the old one", |app| {
            let asked = asked_paths();
            check(asked == ["/new"], &format!("pages asked for {asked:?}"));
            let left = id(|state| state.left);
            let old = served("/old");
            app.go_back(left);
            wait_until(app, "the old page", move |app| {
                app.url(left).as_deref() == Some(old.as_str()) && app.can_go_forward(left) && !app.can_go_back(left)
            });
        });
        step("forward leads to the new page again", |app| {
            let left = id(|state| state.left);
            let new = served("/new");
            app.go_forward(left);
            wait_until(app, "the new page again", move |app| {
                app.url(left).as_deref() == Some(new.as_str()) && app.can_go_back(left) && !app.can_go_forward(left)
            });
        });
        step("a page with a link is open", |app| {
            app.destroy_webview(id(|state| state.left));
            open_in_host(app, "/links", None);
        });
        step("the link can be clicked", |app| {
            let links = id(|state| state.left);
            wait_until(app, "the page with the link", move |_| loads(links) > 0);
        });
        step("a middle click on a link opens behind", |app| {
            app.native_click(id(|state| state.left), 50.0, 50.0, 1, 1);
            wait_until(app, "the link behind", |_| opened("/one") == [true]);
        });
        step("a page cannot open behind by itself", |app| {
            app.eval(
                id(|state| state.left),
                World::Page,
                "for (const kind of [\"mousedown\", \"auxclick\"]) document.querySelector(\"a\").dispatchEvent(new MouseEvent(kind, { button: 1, bubbles: true })); window.open(\"/one\"); return \"opened\";",
                Box::new(|app, result| {
                    check(result.as_deref() == Ok("opened"), &format!("page click {result:?}"));
                    wait_until(app, "the window of the page", |_| opened("/one").len() > 1);
                }),
            );
        });
        step("a waiting page shows the color it was given", |app| {
            check(opened("/one") == [true, false], &format!("links opened behind {:?}", opened("/one")));
            app.destroy_webview(id(|state| state.left));
            keep_on_top();
            let window = STATE.with_borrow(|state| state.window).unwrap_or_else(|| fail("window missing"));
            let waiting = app.create_webview(page_options(Parent::Window(window), Content::Url(served("/dark"))));
            app.set_waiting_color(waiting, DARK_COLOR);
            app.raise(waiting);
            with_state(|state| state.waiting = Some(waiting));
            later(app, POLL * 4, move |app| watch_colors(app, waiting, None));
        });
        step("no other color was seen while the page waited", |app| {
            let pixels = STATE.with_borrow(|state| state.pixels.clone());
            check(pixels.len() > 10, &format!("{} looks at the page", pixels.len()));
            let near = |pixel: &[u8; 3]| pixel.iter().zip(DARK_COLOR).all(|(seen, wanted)| seen.abs_diff(wanted) <= 4);
            let others: Vec<_> = pixels.iter().filter(|pixel| !near(pixel)).collect();
            check(others.is_empty(), &format!("other colors {others:?}"));
            next(app);
        });
        step("a question of a page is asked over it", |app| {
            answer_question(None);
            expect_eval(app, id(|state| state.waiting), World::Page, "return confirm(\"sure?\");", "true", "answer to the page");
        });
        step("a page gets the text typed over it", |app| {
            answer_question(Some("Grace"));
            expect_eval(app, id(|state| state.waiting), World::Page, "return prompt(\"name?\", \"Ada\");", "Grace", "text for the page");
        });
        step("corners are rounded and square again", |app| {
            let waiting = id(|state| state.waiting);
            app.set_corner_radius(waiting, 12.0, Corners::All);
            check(top_view_is_cut(), "rounded corners");
            app.set_corner_radius(waiting, 0.0, Corners::All);
            check(!top_view_is_cut(), "square corners");
            app.destroy_webview(waiting);
            next(app);
        });
        step("destroy web views", |app| {
            let restored = id(|state| state.restored);
            app.destroy_webview(restored);
            check(app.url(restored).is_none(), "destroyed view is gone");
            next(app);
        });
        step("a dead browser process is reported", |app| {
            with_state(|state| state.crash_expected = true);
            let proxy = app.proxy();
            let data = data_dir();
            std::thread::spawn(move || {
                let killed = kill_browser_process(&data);
                proxy.send(Box::new(move |app| match killed {
                    Ok(()) => {
                        let page = page();
                        wait_until(app, "browser exit", move |_| STATE.with_borrow(|state| state.terminated.contains(&page)));
                    }
                    Err(error) => fail(&error),
                }));
            });
        });
        step("a dead web view refuses calls", |app| {
            app.eval(
                page(),
                World::Page,
                "return 1;",
                Box::new(|app, result| {
                    check(result.is_err(), &format!("eval on a dead web view {result:?}"));
                    next(app);
                }),
            );
        });
        step("a new web view loads after the browser restarts", |app| {
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            let mut options = page_options(Parent::Host(host), Content::Url(data_url(PAGE_B)));
            options.user_scripts.clear();
            let survivor = app.create_webview(options);
            with_state(|state| state.survivor = Some(survivor));
            wait_until(app, "load after restart", move |_| loads(survivor) > 0);
        });
        step("the new web view runs scripts", |app| {
            let survivor = id(|state| state.survivor);
            expect_eval(app, survivor, World::Page, "return document.title;", "Page B", "title after restart");
        });
    }

    fn served(path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", STATE.with_borrow(|state| state.server_port))
    }

    fn asked_paths() -> Vec<String> {
        ASKED.lock().map(|mut asked| std::mem::take(&mut *asked)).unwrap_or_default()
    }

    fn opened(path: &str) -> Vec<bool> {
        let url = served(path);
        STATE.with_borrow(|state| state.behind.iter().filter(|(opened, _)| *opened == url).map(|(_, behind)| *behind).collect())
    }

    fn open_in_host(app: &mut App, path: &str, session: Option<Vec<u8>>) {
        let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
        let mut options = page_options(Parent::Host(host), Content::Url(served(path)));
        options.user_scripts.clear();
        options.session = session;
        let view = app.create_webview(options);
        with_state(|state| state.left = Some(view));
        next(app);
    }

    fn test_window() -> windows::Win32::Foundation::HWND {
        use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
        use windows::core::{PCWSTR, w};
        unsafe { FindWindowW(PCWSTR::null(), w!("orbweave test")) }.unwrap_or_else(|error| fail(&format!("test window: {error}")))
    }

    fn answer_question(text: Option<&'static str>) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IDOK, PostMessageW, SetDlgItemTextW, WM_COMMAND};
        use windows::core::{HSTRING, w};
        const FIELD: i32 = 101;
        let title = HSTRING::from(format!("127.0.0.1:{} says", STATE.with_borrow(|state| state.server_port)));
        std::thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < WAIT_LIMIT {
                std::thread::sleep(POLL);
                if let Ok(dialog) = unsafe { FindWindowW(w!("#32770"), &title) } {
                    std::thread::sleep(POLL);
                    unsafe {
                        if let Some(text) = text {
                            let _ = SetDlgItemTextW(dialog, FIELD, &HSTRING::from(text));
                        }
                        let _ = PostMessageW(Some(dialog), WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
                    }
                    return;
                }
            }
            fail("no question over the page");
        });
    }

    fn keep_on_top() {
        use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
        let kept = unsafe { SetWindowPos(test_window(), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        check(kept.is_ok(), "window above the others");
    }

    fn top_view_is_cut() -> bool {
        use windows::Win32::Graphics::Gdi::{COMPLEXREGION, CreateRectRgn, DeleteObject, GetWindowRgn, HGDIOBJ};
        use windows::Win32::UI::WindowsAndMessaging::GetTopWindow;
        unsafe {
            let view = GetTopWindow(Some(test_window())).unwrap_or_else(|error| fail(&format!("top view: {error}")));
            let region = CreateRectRgn(0, 0, 0, 0);
            let kind = GetWindowRgn(view, region);
            let _ = DeleteObject(HGDIOBJ(region.0));
            kind == COMPLEXREGION
        }
    }

    fn shown_color() -> [u8; 3] {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC};
        let mut point = POINT { x: 300, y: 200 };
        let color = unsafe {
            let _ = ClientToScreen(test_window(), &mut point);
            let screen = GetDC(None);
            let color = GetPixel(screen, point.x, point.y);
            ReleaseDC(None, screen);
            color
        };
        let [red, green, blue, _] = color.0.to_le_bytes();
        [red, green, blue]
    }

    fn watch_colors(app: &mut App, view: WebViewId, loaded: Option<Instant>) {
        let color = shown_color();
        with_state(|state| state.pixels.push(color));
        let loaded = loaded.or_else(|| (loads(view) > 0).then(Instant::now));
        if loaded.is_some_and(|loaded| loaded.elapsed() > LAST_LOOK) {
            next(app);
        } else {
            later(app, POLL, move |app| watch_colors(app, view, loaded));
        }
    }

    fn kill_browser_process(data: &std::path::Path) -> Result<(), String> {
        let script = format!(
            "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Where-Object {{ $_.CommandLine -like '*{}*' -and $_.CommandLine -notlike '*--type=*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force; $_.ProcessId }}",
            data.display()
        );
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|error| format!("powershell: {error}"))?;
        let killed = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if killed.is_empty() { Err(format!("no browser process found: {}", String::from_utf8_lossy(&output.stderr))) } else { Ok(()) }
    }

    fn serve_pages(port: u16) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap_or_else(|error| fail(&format!("bind: {error}")));
        let port = listener.local_addr().map(|address| address.port()).unwrap_or_else(|error| fail(&format!("port: {error}")));
        std::thread::spawn(move || {
            listener.incoming().filter_map(Result::ok).for_each(|stream| drop(std::thread::spawn(|| answer(stream))));
        });
        port
    }

    fn answer(mut stream: TcpStream) {
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        let path = String::from_utf8_lossy(&request).split(' ').nth(1).unwrap_or_default().to_string();
        let served = match path.as_str() {
            "/old" => Some("old"),
            "/new" => Some("new"),
            "/links" => Some(LINK_BODY),
            "/dark" => Some(DARK_BODY),
            _ => None,
        };
        let response = if let Some(body) = served {
            if path == "/dark" {
                std::thread::sleep(SLOW_ANSWER);
            }
            if let Ok(mut asked) = ASKED.lock() {
                asked.push(path);
            }
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        } else if request.starts_with(b"GET /page ") {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{SERVED_PAGE}",
                SERVED_PAGE.len()
            )
        } else if !request.starts_with(b"GET /report.txt ") {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
        } else {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"orbweave-download-check.txt\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ATTACHMENT_BODY}",
                ATTACHMENT_BODY.len()
            )
        };
        let _ = stream.write_all(response.as_bytes());
    }

    unsafe extern "system" fn report_fault(info: *mut windows::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
        use windows::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, HMODULE};
        use windows::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
        };
        let record = unsafe { &*(*info).ExceptionRecord };
        if record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION {
            return 0;
        }
        let address = record.ExceptionAddress;
        let mut module = HMODULE::default();
        let mut name = [0u16; 260];
        let found = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                windows::core::PCWSTR(address as *const u16),
                &mut module,
            )
        };
        let length = if found.is_ok() { unsafe { GetModuleFileNameW(Some(module), &mut name) } } else { 0 };
        eprintln!(
            "access violation at {address:?} in {} offset {:#x}, reading {:#x} on thread {:?}",
            String::from_utf16_lossy(&name[..length as usize]),
            (address as usize).wrapping_sub(module.0 as usize),
            record.ExceptionInformation[1],
            std::thread::current().id(),
        );
        eprintln!("{}", std::backtrace::Backtrace::force_capture());
        0
    }

    fn data_dir() -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-webview-check-{}", std::process::id()))
    }

    pub fn start() {
        unsafe { windows::Win32::System::Diagnostics::Debug::AddVectoredExceptionHandler(1, Some(report_fault)) };
        let data = data_dir();
        unsafe { std::env::set_var("ORBWEAVE_DATA_DIR", &data) };
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        let port = serve_pages(0);
        with_state(|state| state.server_port = port);
        set_chrome_resolver(Box::new(|path| match path {
            "index.html" => Some(("text/html".to_string(), CHROME_HTML.as_bytes().to_vec())),
            _ => None,
        }));
        run(handle);
    }
}
