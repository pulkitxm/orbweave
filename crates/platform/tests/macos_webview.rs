#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    scenario::start();
}

#[cfg(target_os = "macos")]
mod scenario {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSAlertFirstButtonReturn, NSApplication, NSBitmapImageRep};
    use objc2_foundation::MainThreadMarker;
    use orbweave_platform::slices::browse::BrowseEvent;
    use orbweave_platform::{
        App, Content, Cookie, Corners, Event, HostId, Key, Modifiers, Parent, Rect, Store, UserScript, WebViewId, WebViewOptions, WindowId,
        WindowOptions, World, run, set_chrome_resolver,
    };

    const HOST_SIZE: (f64, f64) = (800.0, 600.0);
    const WATCHDOG: Duration = Duration::from_secs(120);
    const WAIT_LIMIT: Duration = Duration::from_secs(20);
    const POLL: Duration = Duration::from_millis(50);
    const WAIT_FOR_NOTHING: Duration = Duration::from_millis(400);
    const ALL_CORNERS: usize = 15;
    const COOKIE_STORE: Store = Store::Persistent(*b"orbweave-test-01");

    const CHROME_HTML: &str = r#"<!doctype html><html><head><title>Chrome</title></head><body>
<script>
window.orbweave = { receive(message) { window.lastMessage = message; } };
window.webkit.messageHandlers.chrome.postMessage(JSON.stringify({ type: "ready" }));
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

    const LINK_BODY: &str = "<!doctype html><a href=\"/one\" style=\"position:fixed;left:0;top:0;width:200px;height:100px\">one</a>";
    const DARK_BODY: &str =
        "<!doctype html><meta name=\"color-scheme\" content=\"dark\"><body style=\"background:rgb(32,48,64)\">dark</body>";
    const DARK_COLOR: [u8; 3] = [32, 48, 64];
    const SLOW_ANSWER: Duration = Duration::from_millis(3000);
    static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    #[derive(Default)]
    struct State {
        window: Option<WindowId>,
        host: Option<HostId>,
        chrome: Option<WebViewId>,
        page: Option<WebViewId>,
        restored: Option<WebViewId>,
        fresh: Option<WebViewId>,
        extra: Option<WebViewId>,
        file_dir: Option<PathBuf>,
        server_port: u16,
        downloads_started: Vec<(u32, String)>,
        downloads_finished: Vec<(u32, Option<PathBuf>, Option<String>)>,
        loads: HashMap<WebViewId, usize>,
        chrome_messages: Vec<String>,
        agent_messages: Vec<String>,
        focused: Vec<WebViewId>,
        behind: Vec<(String, bool)>,
        left: Option<WebViewId>,
        token: String,
        session: Vec<u8>,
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

    fn window_corners() -> Vec<(f64, usize)> {
        let Some(mtm) = MainThreadMarker::new() else { fail("not on the main thread") };
        let windows = NSApplication::sharedApplication(mtm).windows();
        let views = windows.iter().filter_map(|window| window.contentView()).map(|view| view.subviews()).find(|views| views.len() == 2);
        let corners = |view: &AnyObject| -> (f64, usize) {
            let layer: *mut AnyObject = unsafe { msg_send![view, layer] };
            match unsafe { layer.as_ref() } {
                Some(layer) => unsafe { (msg_send![layer, cornerRadius], msg_send![layer, maskedCorners]) },
                None => (0.0, ALL_CORNERS),
            }
        };
        views.unwrap_or_else(|| fail("no window with two views")).iter().map(|view| corners(&view)).collect()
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
        poll(app, label, Instant::now(), condition);
    }

    fn poll(app: &mut App, label: &'static str, started: Instant, condition: impl Fn(&App) -> bool + 'static) {
        if condition(app) {
            next(app);
        } else if started.elapsed() > WAIT_LIMIT {
            fail(&format!("timed out waiting for {label}"));
        } else {
            later(app, POLL, move |app| poll(app, label, started, condition));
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

    fn png_size(png: &[u8]) -> Option<(u32, u32)> {
        if png.len() < 24 || &png[1..4] != b"PNG" || &png[12..16] != b"IHDR" {
            return None;
        }
        let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
        Some((width, height))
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
            Event::LoadFailed { url, error, .. } => fail(&format!("load failed for {url}: {error}")),
            Event::ChromeMessage { json, .. } => with_state(|state| state.chrome_messages.push(json)),
            Event::AgentMessage { json, .. } => with_state(|state| state.agent_messages.push(json)),
            Event::DownloadStarted { id, suggested_name, .. } => with_state(|state| state.downloads_started.push((id, suggested_name))),
            Event::DownloadFinished { id, path, error } => with_state(|state| state.downloads_finished.push((id, path, error))),
            Event::Dialog { webview, reply, .. } if !app.show_dialog_in_page(webview) => reply(None),
            Event::NewWindowRequested { url, behind, .. } => with_state(|state| state.behind.push((url, behind))),
            Event::Browse(BrowseEvent::PageFocused(page)) => with_state(|state| state.focused.push(page)),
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
            wait_until(app, "chrome ready", move |_| {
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
                    check(scale >= 1.0 && scale.fract() == 0.0, &format!("integral backing scale {scale}"));
                    check(image.height as f64 == HOST_SIZE.1 * scale, &format!("snapshot {}x{}", image.width, image.height));
                    next(app);
                }),
            );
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
        step("a search selects its match", |app| {
            app.find(
                page(),
                "find me",
                false,
                Box::new(|app, result| {
                    check(result == Ok(true), "find match again");
                    eventually(app, page(), "return getSelection().toString();", "find me", "selected match");
                }),
            );
        });
        step("ending the search leaves nothing selected", |app| {
            app.eval(
                page(),
                World::Page,
                "document.activeElement?.blur(); return \"left\";",
                Box::new(|app, _| {
                    app.end_find(page());
                    eventually(app, page(), "return getSelection().toString();", "", "selection after the search");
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
            let mut options = page_options(Parent::Host(host), Content::Url(format!("file://{}", file.display())));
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
        step("a page that gets the keyboard is reported, the interface is not", |app| {
            app.focus_webview(id(|state| state.chrome));
            app.focus_webview(page());
            wait_until(app, "the page with the keyboard", |_| STATE.with_borrow(|state| state.focused.last() == state.page.as_ref()));
        });
        step("input for a page is not a choice of the person", |app| {
            app.focus_webview(id(|state| state.chrome));
            later(app, POLL, |app| {
                with_state(|state| state.focused.clear());
                app.native_key(page(), Key::Named("Backspace"), Modifiers::default());
                later(app, WAIT_FOR_NOTHING, |app| {
                    check(STATE.with_borrow(|state| state.focused.is_empty()), "typing into a page does not report it");
                    next(app);
                });
            });
        });
        step("raising changes the order and keeps the corners", |app| {
            let chrome = id(|state| state.chrome);
            app.set_corner_radius(page(), 10.0, Corners::All);
            app.raise(page());
            check(window_corners() == [(0.0, 15), (10.0, 15)], &format!("page above the chrome {:?}", window_corners()));
            app.raise(chrome);
            check(window_corners() == [(10.0, 15), (0.0, 15)], &format!("chrome above the page {:?}", window_corners()));
            app.set_corner_radius(page(), 6.0, Corners::Bottom);
            check(window_corners()[0] == (6.0, 12), "only the bottom corners are round");
            app.set_corner_radius(page(), 0.0, Corners::All);
            next(app);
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
        step("a view created with session state restores it instead of loading", |app| {
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            let mut options = page_options(Parent::Host(host), Content::Url(data_url(PAGE_B)));
            options.user_scripts.clear();
            options.session = Some(STATE.with_borrow(|state| state.session.clone()));
            let fresh = app.create_webview(options);
            with_state(|s| s.fresh = Some(fresh));
            wait_until(app, "fresh view restored", move |app| {
                loads(fresh) > 0 && app.can_go_back(fresh) && app.url(fresh).is_some_and(|url| url.contains("Page%20B"))
            });
        });
        step("the restored view goes back to page A and no further", |app| {
            let fresh = id(|state| state.fresh);
            app.go_back(fresh);
            wait_until(app, "page A with nothing before it", move |app| {
                app.url(fresh).is_some_and(|url| url.contains("Page%20A")) && !app.can_go_back(fresh)
            });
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
                "window.open(\"/one\"); return \"opened\";",
                Box::new(|app, result| {
                    check(result.as_deref() == Ok("opened"), &format!("window of the page {result:?}"));
                    wait_until(app, "the window of the page", |_| opened("/one").len() > 1);
                }),
            );
        });
        step("a waiting page shows the color it was given", |app| {
            check(opened("/one") == [true, false], &format!("links opened behind {:?}", opened("/one")));
            app.destroy_webview(id(|state| state.left));
            let window = STATE.with_borrow(|state| state.window).unwrap_or_else(|| fail("window missing"));
            let waiting = app.create_webview(page_options(Parent::Window(window), Content::Url(served("/dark"))));
            app.set_waiting_color(waiting, DARK_COLOR);
            app.raise(waiting);
            with_state(|state| state.left = Some(waiting));
            later(app, SLOW_ANSWER / 2, move |app| {
                check(loads(waiting) == 0, "the page has not arrived");
                let color = waiting_color().unwrap_or_else(|| fail("nothing covers the waiting page"));
                let near = color.iter().zip(DARK_COLOR).all(|(seen, wanted)| seen.abs_diff(wanted) < 12);
                check(near, &format!("waiting color {color:?}"));
                next(app);
            });
        });
        step("the drawn page is uncovered", |app| {
            let waiting = id(|state| state.left);
            wait_until(app, "the page without its cover", move |_| loads(waiting) > 0 && waiting_color().is_none());
        });
        step("a question of a page is asked over it", |app| {
            let asking = id(|state| state.left);
            answer_sheet(app, Instant::now());
            expect_eval(app, asking, World::Page, "return confirm(\"sure?\");", "true", "answer to the page");
        });
        step("destroy web views", |app| {
            app.destroy_webview(id(|state| state.left));
            let restored = id(|state| state.restored);
            app.destroy_webview(restored);
            app.destroy_webview(id(|state| state.fresh));
            check(app.url(restored).is_none(), "destroyed view is gone");
            next(app);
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

    fn answer_sheet(app: &mut App, started: Instant) {
        let Some(mtm) = MainThreadMarker::new() else { fail("not on the main thread") };
        let windows = NSApplication::sharedApplication(mtm).windows();
        let shown = windows.iter().find_map(|window| Some((window.clone(), window.attachedSheet()?)));
        match shown {
            Some((window, sheet)) => window.endSheet_returnCode(&sheet, NSAlertFirstButtonReturn),
            None if started.elapsed() > WAIT_LIMIT => fail("no question over the page"),
            None => later(app, POLL, move |app| answer_sheet(app, started)),
        }
    }

    fn waiting_color() -> Option<[u8; 3]> {
        let Some(mtm) = MainThreadMarker::new() else { fail("not on the main thread") };
        let windows = NSApplication::sharedApplication(mtm).windows();
        let pages = windows.iter().filter_map(|window| window.contentView()).flat_map(|view| view.subviews());
        let cover = pages.flat_map(|page| page.subviews()).find(|view| view.class().name() == c"OrbweaveWaitingView")?;
        let bounds = cover.bounds();
        let bitmap = cover.bitmapImageRepForCachingDisplayInRect(bounds)?;
        cover.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
        let standard: Option<Retained<NSBitmapImageRep>> = unsafe {
            let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
            msg_send![&*bitmap, bitmapImageRepByConvertingToColorSpace: space, renderingIntent: 0isize]
        };
        let mut pixel = [0usize; 5];
        let _: () = unsafe { msg_send![&*standard?, getPixel: pixel.as_mut_ptr(), atX: 20isize, y: 20isize] };
        Some([pixel[0], pixel[1], pixel[2]].map(|part| u8::try_from(part).unwrap_or(u8::MAX)))
    }

    fn serve_attachment() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|error| fail(&format!("bind: {error}")));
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
        if let Some(body) = served {
            if path == "/dark" {
                std::thread::sleep(SLOW_ANSWER);
            }
            if let Ok(mut asked) = ASKED.lock() {
                asked.push(path);
            }
            let page = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(page.as_bytes());
            return;
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"orbweave-download-check.txt\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ATTACHMENT_BODY}",
            ATTACHMENT_BODY.len()
        );
        let _ = stream.write_all(response.as_bytes());
    }

    pub fn start() {
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        let port = serve_attachment();
        with_state(|state| state.server_port = port);
        set_chrome_resolver(Box::new(|path| match path {
            "index.html" => Some(("text/html".to_string(), CHROME_HTML.as_bytes().to_vec())),
            _ => None,
        }));
        run(handle);
    }
}
