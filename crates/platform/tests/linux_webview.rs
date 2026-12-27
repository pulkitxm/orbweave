#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    scenario::start();
}

#[cfg(target_os = "linux")]
mod gtk_log;

#[cfg(target_os = "linux")]
mod scenario {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use super::gtk;
    use orbweave_platform::slices::PageEvent;
    use orbweave_platform::slices::data::SiteData;
    use orbweave_platform::slices::env::{CookieKey, DocumentResponse, EnvEvent, NativeEmulation, Overlay, RecorderOptions, VideoFormat};
    use orbweave_platform::slices::page::{AuthAnswer, AuthChallenge, ImageFormat, PrintOptions, Rgba};
    use orbweave_platform::{
        App, Content, Cookie, Corners, DialogKind, Event, HostId, Key, Menu, MenuEntry, MenuItem, Modifiers, Parent, Pick, Rect,
        StandardItem, Store, UserScript, WebViewId, WebViewOptions, WindowId, WindowOptions, World, run, set_chrome_resolver,
    };

    const HOST_SIZE: (f64, f64) = (800.0, 600.0);
    const WATCHDOG: Duration = Duration::from_secs(240);
    const WAIT_LIMIT: Duration = Duration::from_secs(30);
    const POLL: Duration = Duration::from_millis(50);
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
    const SLOW_LENGTH: usize = 1 << 20;
    const SLOW_HOLD: Duration = Duration::from_secs(60);

    const SITE_HOST: &str = "127.0.0.1";
    const SITE_PAGE: &str = r#"<!doctype html><html><head><title>plain</title></head><body>
<script>
document.title = "scripted";
if (location.search === "?seed") {
  document.cookie = "visit=synthetic; path=/; max-age=3600";
  localStorage.setItem("seed", "kept");
}
</script></body></html>"#;
    const BALLAST_SEEN: u64 = 80 * 1024 * 1024;
    const BUSY_CPU_MS: u64 = 200;
    const FRAMED_PAGE: &str = "<!doctype html><title>Framed</title><iframe src=\"/site\"></iframe>";
    const TEST_AGENT: &str = "orbweave-test-agent/1.0";

    const STAFF_TOKEN: &str = "YWRhOmNvcnJlY3Q=";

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
        responses: Vec<(WebViewId, DocumentResponse)>,
        chrome_messages: Vec<String>,
        agent_messages: Vec<String>,
        dialogs: Vec<(DialogKind, String)>,
        menu_commands: Vec<u32>,
        challenges: Vec<AuthChallenge>,
        answers: VecDeque<AuthAnswer>,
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

    fn page() -> WebViewId {
        id(|state| state.page)
    }

    fn host() -> HostId {
        STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"))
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

    type Expected = std::rc::Rc<dyn Fn(&App) -> String>;

    fn eventually_value(app: &mut App, webview: WebViewId, js: &'static str, expected: Expected, label: &'static str, started: Instant) {
        app.eval(
            webview,
            World::Page,
            js,
            Box::new(move |app, result| {
                let wanted = expected(app);
                match result {
                    Ok(value) if value == wanted => {
                        check(true, &format!("{label}: got {value}"));
                        next(app);
                    }
                    Ok(value) if started.elapsed() > WAIT_LIMIT => fail(&format!("{label}: got {value}, wanted {wanted}")),
                    Err(error) => fail(&format!("{label}: {error}")),
                    Ok(_) => later(app, POLL, move |app| eventually_value(app, webview, js, expected, label, started)),
                }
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
            Event::Page(PageEvent::HttpAuth(challenge)) => {
                let answer = with_state(|state| state.answers.pop_front()).unwrap_or_else(|| fail("an unexpected sign-in challenge"));
                let id = challenge.id;
                with_state(|state| state.challenges.push(challenge));
                app.answer_http_auth(id, answer);
            }
            Event::Env(EnvEvent::DocumentResponse { webview, response }) => with_state(|state| state.responses.push((webview, response))),
            Event::MenuCommand(id) => with_state(|state| state.menu_commands.push(id)),
            Event::DownloadStarted { id, suggested_name, .. } => with_state(|state| state.downloads_started.push((id, suggested_name))),
            Event::DownloadFinished { id, path, error } => with_state(|state| state.downloads_finished.push((id, path, error))),
            Event::Dialog { kind, message, default, reply, .. } => {
                with_state(|state| state.dialogs.push((kind, message.clone())));
                let answer = match kind {
                    DialogKind::Alert => None,
                    DialogKind::Confirm | DialogKind::BeforeUnload => Some(String::new()),
                    DialogKind::Prompt => Some(format!("{message}|{}", default.unwrap_or_default())),
                };
                reply(answer);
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

    const RADIUS: f64 = 10.0;
    const SQUARE: (Vec<String>, bool) = (Vec::new(), false);
    const CORNER_FRAME: (f64, f64) = (400.0, 300.0);
    const PAGE_RED: [u8; 4] = [204, 51, 51, 255];
    const PAGE_WHITE: [u8; 4] = [255, 255, 255, 255];

    fn rounded(radius: u32) -> (Vec<String>, bool) {
        (vec![format!("orbweave-corners-{radius}")], true)
    }

    fn page_view() -> gtk::View {
        gtk::view_titled("Page A").unwrap_or_else(|| fail("the page has no widget"))
    }

    fn page_corners() -> (Vec<String>, bool) {
        let view = page_view();
        (view.corner_classes(), view.clips())
    }

    fn corner_pixels(image: &Rgba) -> [[u8; 4]; 4] {
        let (right, bottom) = (image.width - 1, image.height - 1);
        [image.pixel(0, 0), image.pixel(right, 0), image.pixel(0, bottom), image.pixel(right, bottom)]
    }

    fn drawn_corners(app: &App) -> Option<[[u8; 4]; 4]> {
        let png = page_view().draw()?;
        let image = app.decode_image(&png, None).unwrap_or_else(|error| fail(&error));
        (image.pixel(image.width / 4, image.height / 4) == PAGE_RED).then(|| corner_pixels(&image))
    }

    fn wait_for_corners(app: &mut App, label: &'static str, expected: impl Fn([[u8; 4]; 4]) -> bool + 'static) {
        wait_until(app, label, move |app| drawn_corners(app).is_some_and(&expected));
    }

    fn check_square(app: &App, bytes: &[u8], tolerance: u8, label: &str) {
        let image = app.decode_image(bytes, None).unwrap_or_else(|error| fail(&format!("{label}: {error}")));
        let found = corner_pixels(&image);
        let expected = [PAGE_RED, PAGE_WHITE, PAGE_WHITE, PAGE_WHITE];
        let near = found.iter().flatten().zip(expected.iter().flatten()).all(|(found, expected)| found.abs_diff(*expected) <= tolerance);
        check(near, &format!("{label} has square, solid corners: {found:?}"));
    }

    fn record_page(app: &mut App, format: VideoFormat, name: &str, done: impl FnOnce(&mut App, PathBuf, PathBuf) + 'static) {
        let (path, poster) = (scratch(name), scratch(&format!("{name}.jpg")));
        let options = RecorderOptions { path: path.clone(), format, width: CORNER_FRAME.0 as u32, height: CORNER_FRAME.1 as u32, fps: 10 };
        let recording = app.env_record_start(options).unwrap_or_else(|error| fail(&format!("record start: {error}")));
        let overlay = Overlay { viewport: CORNER_FRAME, ..Overlay::default() };
        app.env_record_frame(
            recording,
            page(),
            overlay,
            0,
            false,
            Box::new(move |app, result| {
                check(result == Ok(true), &format!("recorded frame {result:?}"));
                app.env_record_finish(
                    recording,
                    Some(poster.clone()),
                    Box::new(move |app, result| {
                        let summary = result.unwrap_or_else(|error| fail(&format!("record finish: {error}")));
                        check(summary.frames == 1 && summary.poster.as_ref() == Some(&poster), &format!("recording {summary:?}"));
                        done(app, path, poster);
                    }),
                );
            }),
        );
    }

    fn read_scratch(path: &PathBuf) -> Vec<u8> {
        let bytes = std::fs::read(path).unwrap_or_else(|error| fail(&format!("read {}: {error}", path.display())));
        let _ = std::fs::remove_file(path);
        bytes
    }

    fn queue_corner_steps() {
        step("a page starts with square corners", |app| {
            check(page_corners() == SQUARE, "no radius class and no clip");
            app.eval(page(), World::Page, "window.scrollTo(0, 0); return window.scrollY;", Box::new(|app, _| next(app)));
        });
        step("square corners are drawn", |app| {
            wait_for_corners(app, "solid corners", |corners| corners.iter().all(|pixel| pixel[3] == 255));
        });
        step("a radius is set once", |app| {
            let changes = page_view().count_class_changes();
            app.set_corner_radius(page(), RADIUS, Corners::All);
            check(page_corners() == rounded(10), &format!("rounded state {:?}", page_corners()));
            check(changes.get() == 1, &format!("{} class changes for one radius", changes.get()));
            app.set_corner_radius(page(), RADIUS, Corners::All);
            check(page_corners() == rounded(10) && changes.get() == 1, "the same radius again changes nothing");
            next(app);
        });
        step("round corners are drawn", |app| {
            wait_for_corners(app, "clear corners", |corners| corners.iter().all(|pixel| pixel[3] == 0));
        });
        step("a screenshot of a rounded page stays square", |app| {
            app.snapshot(
                page(),
                None,
                Box::new(|app, result| {
                    let image = result.unwrap_or_else(|error| fail(&format!("snapshot: {error}")));
                    check_square(app, &image.png, 0, "the screenshot");
                    next(app);
                }),
            );
        });
        step("a compressed screenshot of a rounded page stays square", |app| {
            app.env_jpeg(
                page(),
                CORNER_FRAME.0 as u32,
                1.0,
                Box::new(|app, result| {
                    let bytes = result.unwrap_or_else(|error| fail(&format!("jpeg: {error}")));
                    check_square(app, &bytes, 12, "the compressed screenshot");
                    next(app);
                }),
            );
        });
        step("a recording of a rounded page stays square", |app| {
            record_page(app, VideoFormat::Gif, "corners.gif", |app, path, poster| {
                check_square(app, &read_scratch(&path), 40, "the recorded frame");
                check_square(app, &read_scratch(&poster), 12, "the recording's poster");
                next(app);
            });
        });
        step("a rounded page enters fullscreen", |app| {
            app.eval(
                page(),
                World::Page,
                "document.documentElement.requestFullscreen().catch(() => {}); return true;",
                Box::new(|app, _| wait_until(app, "square corners in fullscreen", |_| page_corners() == SQUARE)),
            );
        });
        step("a rounded page leaves fullscreen", |app| {
            app.eval(
                page(),
                World::Page,
                "document.exitFullscreen().catch(() => {}); return true;",
                Box::new(|app, _| wait_until(app, "round corners after fullscreen", |_| page_corners() == rounded(10))),
            );
        });
        step("a new radius replaces the old one", |app| {
            app.set_corner_radius(page(), 6.0, Corners::All);
            check(page_corners() == rounded(6), &format!("replaced state {:?}", page_corners()));
            next(app);
        });
        step("radius zero makes the corners square", |app| {
            app.set_corner_radius(page(), 0.0, Corners::All);
            check(page_corners() == SQUARE, &format!("cleared state {:?}", page_corners()));
            wait_for_corners(app, "solid corners again", |corners| corners.iter().all(|pixel| pixel[3] == 255));
        });
        step("the page keeps a radius until it is parked", |app| {
            app.set_corner_radius(page(), RADIUS, Corners::All);
            check(page_corners() == rounded(10), "rounded before parking");
            next(app);
        });
    }

    fn context_menu() -> Menu {
        let item = |id, title: &str, enabled| MenuEntry::Item(MenuItem { id, title: title.into(), shortcut: None, enabled });
        let standard = MenuEntry::Standard;
        Menu {
            title: String::new(),
            items: vec![
                item(41, "Open snake_case", true),
                item(42, "Unavailable", false),
                MenuEntry::Separator,
                standard(StandardItem::Undo),
                standard(StandardItem::Cut),
                standard(StandardItem::Copy),
                standard(StandardItem::Paste),
                standard(StandardItem::SelectAll),
                MenuEntry::Separator,
                MenuEntry::Submenu(Menu { title: "More".into(), items: vec![item(43, "Nested", true)] }),
            ],
        }
    }

    fn pick(app: &mut App, title: &'static str) {
        check(app.popup_menu(page(), context_menu(), None), &format!("menu opens for {title}"));
        wait_then(
            app,
            "menu item",
            move || gtk::menu_items().iter().any(|item| item.title == title),
            move |app| {
                gtk::menu_items().iter().filter(|item| item.title == title).for_each(gtk::MenuItem::activate);
                wait_then(app, "menu to close", || gtk::menu_items().is_empty(), next);
            },
        );
    }

    fn pick_in_open_submenu(app: &mut App) {
        let find = |title: &'static str| gtk::menu_items().into_iter().find(move |item| item.title == title && item.mapped());
        check(app.popup_menu(page(), context_menu(), None), "menu opens before its submenu");
        wait_then(
            app,
            "the submenu entry",
            move || find("More").is_some(),
            move |app| {
                find("More").iter().for_each(gtk::MenuItem::activate);
                wait_then(
                    app,
                    "the submenu to open",
                    move || find("Nested").is_some(),
                    move |app| {
                        find("Nested").iter().for_each(gtk::MenuItem::activate);
                        wait_then(
                            app,
                            "both menus to close",
                            || gtk::menu_items().is_empty(),
                            |app| {
                                wait_until(app, "open submenu command", |_| STATE.with_borrow(|state| state.menu_commands == [41, 43, 43]))
                            },
                        );
                    },
                );
            },
        );
    }

    fn wait_then(app: &mut App, label: &'static str, ready: impl Fn() -> bool + 'static, then: impl FnOnce(&mut App) + 'static) {
        fn attempt(
            app: &mut App,
            label: &'static str,
            started: Instant,
            ready: impl Fn() -> bool + 'static,
            then: impl FnOnce(&mut App) + 'static,
        ) {
            if ready() {
                then(app);
            } else if started.elapsed() > WAIT_LIMIT {
                fail(&format!("timed out waiting for {label}"));
            } else {
                later(app, POLL, move |app| attempt(app, label, started, ready, then));
            }
        }
        attempt(app, label, Instant::now(), ready, then);
    }

    const FIELD_VALUE: &str = "return document.getElementById(\"field\").value;";

    fn queue_menu_steps() {
        step("the pointer rests in the corner of the screen", |app| {
            gtk::rest_pointer_in_corner();
            next(app);
        });
        step("the context menu shows literal titles and disabled items", |app| {
            check(app.popup_menu(page(), context_menu(), None), "menu opens over a page in a window");
            wait_then(
                app,
                "menu items",
                || !gtk::menu_items().is_empty(),
                |app| {
                    let shown: Vec<(String, bool)> = gtk::menu_items().iter().map(|item| (item.title.clone(), item.sensitive())).collect();
                    let expected = [
                        ("Open snake_case", true),
                        ("Unavailable", false),
                        ("Undo", true),
                        ("Cut", true),
                        ("Copy", true),
                        ("Paste", true),
                        ("Select all", true),
                        ("More", true),
                    ];
                    for (title, enabled) in expected {
                        check(shown.contains(&(title.to_string(), enabled)), &format!("{title} enabled {enabled} in {shown:?}"));
                    }
                    next(app);
                },
            );
        });
        step("hiding the page closes its menu", |app| {
            app.set_visible(page(), false);
            check(gtk::menu_items().is_empty(), "no menu after hiding");
            check(!app.popup_menu(page(), context_menu(), None), "a hidden page opens no menu");
            app.set_visible(page(), true);
            next(app);
        });
        step("choosing an item closes the menu", |app| pick(app, "Open snake_case"));
        step("choosing an item emits its menu command once", |app| {
            wait_until(app, "menu command", |_| STATE.with_borrow(|state| state.menu_commands == [41]));
        });
        step("choosing a submenu item", |app| pick(app, "Nested"));
        step("submenu items emit their own command", |app| {
            wait_until(app, "submenu command", |_| STATE.with_borrow(|state| state.menu_commands == [41, 43]));
        });
        step("choosing an item of an open submenu emits its command once", |app| {
            if gtk::has_seat() {
                pick_in_open_submenu(app);
            } else {
                println!("skipped: this display has no pointer and no keyboard, so no menu can open on it");
                next(app);
            }
        });
        step("a field is ready to edit", |app| {
            app.focus_webview(page());
            expect_eval(
                app,
                page(),
                World::Page,
                "const field = document.getElementById(\"field\"); field.value = \"orb weaver\"; field.focus(); field.setSelectionRange(0, 0); return document.activeElement.id;",
                "field",
                "field focused",
            );
        });
        step("select all from the menu", |app| pick(app, "Select all"));
        step("the whole field is selected", |app| {
            let js = "const field = document.getElementById(\"field\"); return [field.selectionStart, field.selectionEnd];";
            eventually(app, page(), js, "[0,10]", "field selection");
        });
        step("cut from the menu", |app| pick(app, "Cut"));
        step("cut empties the field", |app| eventually(app, page(), FIELD_VALUE, "", "field after cut"));
        step("cut fills the clipboard", |app| {
            wait_until(app, "clipboard", |app| app.clipboard_get().as_deref() == Some("orb weaver"));
        });
        step("paste from the menu", |app| pick(app, "Paste"));
        step("paste fills the field", |app| eventually(app, page(), FIELD_VALUE, "orb weaver", "field after paste"));
        step("undo from the menu", |app| pick(app, "Undo"));
        step("undo empties the field", |app| eventually(app, page(), FIELD_VALUE, "", "field after undo"));
        step("copy keeps the page selection", |app| {
            app.clipboard_set("stale");
            expect_eval(
                app,
                page(),
                World::Page,
                "const field = document.getElementById(\"field\"); field.value = \"copied\"; field.focus(); field.select(); return document.hasFocus();",
                "true",
                "the page has focus again after the menu",
            );
        });
        step("copy from the menu", |app| pick(app, "Copy"));
        step("copy fills the clipboard", |app| {
            wait_until(app, "copied text", |app| app.clipboard_get().as_deref() == Some("copied"));
        });
    }

    fn server_url(path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", STATE.with_borrow(|state| state.server_port))
    }

    fn extra() -> WebViewId {
        id(|state| state.extra)
    }

    fn load_in_extra(app: &mut App, load: impl FnOnce(&mut App, WebViewId)) {
        let extra = extra();
        let before = loads(extra);
        load(app, extra);
        wait_until(app, "the page load", move |_| loads(extra) > before);
    }

    fn sign_in(app: &mut App, answers: Vec<AuthAnswer>) {
        with_state(|state| {
            state.challenges.clear();
            state.answers = answers.into();
        });
        load_in_extra(app, |app, extra| app.load_url(extra, &server_url("/staff")));
    }

    fn credential(password: &str) -> AuthAnswer {
        AuthAnswer::Credential { user: "ada".into(), password: password.into() }
    }

    fn check_failures(expected: &[u32]) {
        let challenges = STATE.with_borrow(|state| state.challenges.clone());
        let failures: Vec<u32> = challenges.iter().map(|challenge| challenge.failures).collect();
        check(failures == expected, &format!("failures {failures:?}"));
    }

    fn sample_image() -> Rgba {
        let mut image = Rgba::new(40, 20);
        for y in 0..20 {
            for x in 0..40 {
                image.set_pixel(x, y, if x < 20 { [200, 30, 40, 255] } else { [x as u8, y as u8, 220, 255] });
            }
        }
        image
    }

    fn paper(background: bool) -> PrintOptions {
        PrintOptions { paper_width: 842.0, paper_height: 595.0, landscape: true, margins: [0.0; 4], background }
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-page-check-{}-{name}", std::process::id()))
    }

    fn queue_image_steps() {
        step("PNG images round trip pixel for pixel", |app| {
            let image = sample_image();
            let png = app.encode_image(&image, ImageFormat::Png, 1.0).unwrap_or_else(|error| fail(&error));
            check(png_size(&png) == Some((40, 20)), "encoded PNG header");
            check(app.decode_image(&png, None).as_ref() == Ok(&image), "decoded PNG pixels");
            let half = app.decode_image(&png, Some(20)).unwrap_or_else(|error| fail(&error));
            check((half.width, half.height) == (20, 10), "decoding scales down");
            check(half.pixel(3, 5) == [200, 30, 40, 255], &format!("scaled pixel {:?}", half.pixel(3, 5)));
            let large = app.decode_image(&png, Some(400)).unwrap_or_else(|error| fail(&error));
            check((large.width, large.height) == (40, 20), "decoding never scales up");
            next(app);
        });
        step("JPEG quality changes the size", |app| {
            let image = sample_image();
            let low = app.encode_image(&image, ImageFormat::Jpeg, 0.1).unwrap_or_else(|error| fail(&error));
            let high = app.encode_image(&image, ImageFormat::Jpeg, 1.0).unwrap_or_else(|error| fail(&error));
            check(low.starts_with(&[0xFF, 0xD8]) && low.len() < high.len(), &format!("JPEG {} then {} bytes", low.len(), high.len()));
            let decoded = app.decode_image(&high, None).unwrap_or_else(|error| fail(&error));
            let red = decoded.pixel(5, 10);
            check(red[0].abs_diff(200) < 8 && red[2].abs_diff(40) < 8, &format!("JPEG pixel {red:?}"));
            next(app);
        });
        step("bad images are refused with a reason", |app| {
            check(app.decode_image(b"not an image", None) == Err("the image could not be decoded".into()), "garbage is refused");
            let short = Rgba { width: 4, height: 4, pixels: vec![0; 8] };
            let refused = app.encode_image(&short, ImageFormat::Png, 1.0);
            check(refused == Err("the pixel buffer holds 8 bytes, expected 64".into()), &format!("{refused:?}"));
            next(app);
        });
    }

    fn queue_headless_steps() {
        step("nothing opens a window in headless mode", |app| {
            let before = gtk::toplevel_count();
            let window = STATE.with_borrow(|state| state.window);
            let chosen = std::rc::Rc::new(RefCell::new(None));
            let answer = std::rc::Rc::clone(&chosen);
            let files = Pick::Files { multiple: true, types: Vec::new() };
            app.pick(window, files, Box::new(move |_, paths| *answer.borrow_mut() = Some(paths)));
            check(app.show_inspector(page(), false) == Err("the inspector needs a visible window".into()), "inspector refused");
            check(!app.open_path(&std::env::temp_dir()), "no other app is started");
            app.print(
                page(),
                window,
                Box::new(move |app, result| {
                    check(chosen.take() == Some(Err("choosing files needs a visible window".into())), "no files are chosen");
                    check(result == Err("printing needs a visible window".into()), &format!("print {result:?}"));
                    check(gtk::toplevel_count() == before, "no window was opened");
                    next(app);
                }),
            );
        });
    }

    fn queue_page_steps() {
        queue_image_steps();
        queue_headless_steps();
        step("request headers reach the server", |app| {
            let mut options = page_options(Parent::Host(host()), Content::Url("about:blank".into()));
            options.user_scripts.clear();
            let extra = app.create_webview(options);
            with_state(|state| state.extra = Some(extra));
            let headers = [("X-Trace".to_string(), "t-42".to_string()), ("Referer".to_string(), "http://ref.test/start".to_string())];
            wait_then(
                app,
                "about:blank",
                move || loads(extra) > 0,
                move |app| {
                    check(!app.load_with_headers(extra, "no scheme", &headers), "an address without a scheme is refused");
                    load_in_extra(app, |app, extra| {
                        check(app.load_with_headers(extra, &server_url("/echo"), &headers), "load accepted");
                    });
                },
            );
        });
        step("the server saw both headers", |app| {
            let js = "const text = document.body.innerText; return [text.includes('x-trace: t-42'), text.includes('referer: http://ref.test/')];";
            expect_eval(app, extra(), World::Page, js, "[true,true]", "echoed headers");
        });
        step("a hard reload skips the cache", |app| load_in_extra(app, |app, extra| app.hard_reload(extra)));
        step("the hard reload asked for a fresh copy", |app| {
            let js = "return document.body.innerText.includes('cache-control: no-cache');";
            expect_eval(app, extra(), World::Page, js, "true", "no-cache header");
        });
        step("a script added to a live page waits for the next document", |app| {
            let script = UserScript { source: "window.late = 'added';".into(), world: World::Page, all_frames: false };
            check(app.add_user_script(extra(), &script), "script added");
            check(!app.add_user_script(WebViewId(9999), &script), "unknown pages take no script");
            expect_eval(app, extra(), World::Page, "return typeof window.late;", "undefined", "before the reload");
        });
        step("reload with the added script", |app| load_in_extra(app, |app, extra| app.reload(extra)));
        step("the added script runs", |app| {
            expect_eval(app, extra(), World::Page, "return window.late;", "added", "after the reload");
        });
        step("a refused sign-in shows the server's page", |app| sign_in(app, vec![AuthAnswer::Default]));
        step("the challenge names the site", |app| {
            let port = STATE.with_borrow(|state| state.server_port);
            let challenge = STATE.with_borrow(|state| state.challenges.first().cloned()).unwrap_or_else(|| fail("no challenge"));
            check(challenge.webview == extra(), "challenge web view");
            check(challenge.origin() == format!("http://127.0.0.1:{port}"), &format!("challenge origin {}", challenge.origin()));
            check(challenge.realm == "Staff" && challenge.method == "basic", &format!("{challenge:?}"));
            check_failures(&[0]);
            expect_eval(app, extra(), World::Page, "return document.title;", "Locked", "page without a credential");
        });
        step("a wrong password is reported and can be cancelled", |app| sign_in(app, vec![credential("wrong"), AuthAnswer::Cancel]));
        step("cancelling keeps the server's page", |app| {
            check_failures(&[0, 1]);
            expect_eval(app, extra(), World::Page, "return document.title;", "Locked", "page after cancelling");
        });
        step("the right password signs in", |app| sign_in(app, vec![credential("correct")]));
        step("the signed-in page is shown", |app| {
            check_failures(&[0]);
            expect_eval(app, extra(), World::Page, "return document.title;", "Staff", "page after signing in");
        });
        step("a web archive holds the page as MHTML", |app| {
            app.web_archive(
                page(),
                Box::new(|app, result| {
                    let bytes = result.unwrap_or_else(|error| fail(&format!("web archive: {error}")));
                    let text = String::from_utf8_lossy(&bytes);
                    check(text.contains("Content-Type: multipart/related"), "MHTML header");
                    check(text.contains("Hello orbweave find me"), "MHTML body");
                    next(app);
                }),
            );
        });
        step("printing to PDF follows the paper size", |app| {
            let path = scratch("paper.pdf");
            app.print_to_pdf(
                page(),
                paper(true),
                &path.clone(),
                Box::new(move |app, result| {
                    check(result.is_ok(), &format!("print to PDF {result:?}"));
                    let bytes = std::fs::read(&path).unwrap_or_else(|error| fail(&format!("read PDF: {error}")));
                    let _ = std::fs::remove_file(&path);
                    check(bytes.starts_with(b"%PDF"), "PDF magic");
                    check(String::from_utf8_lossy(&bytes).contains("/MediaBox [0 0 842 595]"), "PDF paper size");
                    next(app);
                }),
            );
        });
        step("printing to PDF reports a folder it cannot write to", |app| {
            app.print_to_pdf(
                page(),
                paper(false),
                &scratch("missing").join("paper.pdf"),
                Box::new(|app, result| {
                    check(result.is_err(), &format!("print to a missing folder {result:?}"));
                    next(app);
                }),
            );
        });
        step("a download starts from its address", |app| {
            with_state(|state| state.downloads_finished.clear());
            check(!app.start_download(extra(), "no scheme"), "an address without a scheme is refused");
            check(app.start_download(extra(), &server_url("/report.txt")), "download accepted");
            wait_until(app, "the started download", |_| STATE.with_borrow(|state| !state.downloads_finished.is_empty()));
        });
        step("the started download has the served bytes", |app| {
            let finished = STATE.with_borrow(|state| state.downloads_finished.first().cloned());
            let (_, path, error) = finished.unwrap_or_else(|| fail("no finished download"));
            let path = path.unwrap_or_else(|| fail(&format!("the download failed: {error:?}")));
            let body = std::fs::read_to_string(&path).unwrap_or_else(|error| fail(&format!("read download: {error}")));
            let _ = std::fs::remove_file(&path);
            check(body == ATTACHMENT_BODY, &format!("download body {body:?}"));
            app.destroy_webview(extra());
            next(app);
        });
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
            eventually(
                app,
                chrome,
                "return window.lastMessage ? window.lastMessage.message : \"\";",
                "Copied URL",
                "chrome received toast",
            );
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
        step("script errors come back as errors", |app| {
            app.eval(
                page(),
                World::Agent,
                "throw new Error(\"boom from agent\");",
                Box::new(|app, result| {
                    check(result.as_ref().is_err_and(|error| error.contains("boom from agent")), &format!("script error {result:?}"));
                    next(app);
                }),
            );
        });
        step("agent world message arrives", |app| {
            wait_until(app, "agent message", |_| {
                STATE.with_borrow(|state| state.agent_messages.iter().any(|json| json.contains("from agent")))
            });
        });
        step("agent messages that are not strings arrive JSON encoded", |app| {
            expect_eval(
                app,
                page(),
                World::Agent,
                "const answer = await window.webkit.messageHandlers.agent.postMessage([NaN, new Date(0)]); return String(answer);",
                "null",
                "agent message reply",
            );
        });
        step("encoded agent message is delivered", |app| {
            wait_until(app, "encoded agent message", |_| {
                STATE.with_borrow(|state| state.agent_messages.iter().any(|json| json == "[null,\"1970-01-01T00:00:00.000Z\"]"))
            });
        });
        step("background host page is visible", |app| {
            expect_eval(app, page(), World::Page, "return document.visibilityState;", "visible", "visibility in host");
        });
        step("host page lays out at the host size", |app| {
            expect_eval(app, page(), World::Page, "return [innerWidth, innerHeight];", "[800,600]", "host viewport");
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
        step("snapshot of a rectangle is cropped", |app| {
            app.snapshot(
                page(),
                Some(Rect::new(10.0, 20.0, 100.0, 50.0)),
                Box::new(|app, result| {
                    let image = result.unwrap_or_else(|error| fail(&format!("cropped snapshot: {error}")));
                    let scale = image.width as f64 / 100.0;
                    check(png_size(&image.png) == Some((image.width, image.height)), "cropped PNG header");
                    check(scale >= 1.0 && image.height as f64 == 50.0 * scale, &format!("cropped {}x{}", image.width, image.height));
                    next(app);
                }),
            );
        });
        step("native click reaches the page", |app| {
            app.native_click(page(), 50.0, 50.0, 0, 1);
            eventually(app, page(), "return window.clicks;", "[false]", "synthetic click");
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
                    check(result == Ok(true), &format!("find match {result:?}"));
                    app.find(
                        page(),
                        "zz-not-present-zz",
                        false,
                        Box::new(|app, result| {
                            check(result == Ok(false), &format!("find miss {result:?}"));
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
        step("script dialogs are answered through events", |app| {
            expect_eval(
                app,
                page(),
                World::Page,
                "alert(\"hello\"); return [confirm(\"sure?\"), prompt(\"name?\", \"ada\")];",
                "[true,\"name?|ada\"]",
                "dialog answers",
            );
        });
        step("dialog events carry kinds and messages", |app| {
            let dialogs = STATE.with_borrow(|state| state.dialogs.clone());
            let expected = vec![
                (DialogKind::Alert, "hello".to_string()),
                (DialogKind::Confirm, "sure?".to_string()),
                (DialogKind::Prompt, "name?".to_string()),
            ];
            check(dialogs == expected, &format!("dialogs {dialogs:?}"));
            next(app);
        });
        step("file URLs load from disk", |app| {
            let dir = std::env::temp_dir().join(format!("orbweave-file-check-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap_or_else(|error| fail(&format!("temp dir: {error}")));
            let file = dir.join("index.html");
            std::fs::write(&file, FILE_PAGE).unwrap_or_else(|error| fail(&format!("temp file: {error}")));
            std::fs::write(dir.join("sibling.js"), FILE_SCRIPT).unwrap_or_else(|error| fail(&format!("temp script: {error}")));
            let mut options = page_options(Parent::Host(host()), Content::Url(format!("file://{}", file.display())));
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
        step("element fullscreen fills the window", |app| {
            app.set_frame(page(), Rect::new(120.0, 40.0, 400.0, 300.0));
            let window = STATE.with_borrow(|state| state.window).unwrap_or_else(|| fail("window missing"));
            app.eval(
                page(),
                World::Page,
                "document.documentElement.requestFullscreen().catch(() => {}); return \"requested\";",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("requested"), &format!("fullscreen requested {result:?}"));
                    let expected: Expected = std::rc::Rc::new(move |app: &App| {
                        let (width, height) = app.window_size(window);
                        format!("[{width},{height}]")
                    });
                    eventually_value(
                        app,
                        page(),
                        "return [innerWidth, innerHeight];",
                        expected,
                        "fullscreen fills the window",
                        Instant::now(),
                    );
                }),
            );
        });
        step("leaving fullscreen restores the tab frame", |app| {
            app.eval(
                page(),
                World::Page,
                "document.exitFullscreen().catch(() => {}); return \"exited\";",
                Box::new(|app, result| {
                    check(result.as_deref() == Ok("exited"), &format!("fullscreen exit {result:?}"));
                    let expected: Expected = std::rc::Rc::new(|_: &App| "[400,300]".to_string());
                    eventually_value(app, page(), "return [innerWidth, innerHeight];", expected, "frame after fullscreen", Instant::now());
                }),
            );
        });
        queue_corner_steps();
        queue_menu_steps();
        step("reparent back into the host keeps JS state", |app| {
            check(app.popup_menu(page(), context_menu(), None), "menu open before the move");
            app.set_frame(page(), Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1));
            app.reparent(page(), Parent::Host(host()));
            check(gtk::menu_items().is_empty(), "moving the page closes its menu");
            check(!app.popup_menu(page(), context_menu(), None), "background pages open no menu");
            check(page_corners() == SQUARE, "a parked page has square corners");
            app.set_corner_radius(page(), 10.0, Corners::All);
            check(page_corners() == SQUARE, "a parked page takes no radius");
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
        queue_page_steps();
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
        queue_data_steps();
        queue_emulation_steps();
        queue_usage_steps();
        queue_response_steps();
        queue_download_steps();
        step("notifications reach the desktop service without markup", |app| {
            if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
                println!("skipped: no session bus");
                return next(app);
            }
            let mut monitor = Command::new("dbus-monitor")
                .args(["--session", "interface='org.freedesktop.Notifications',member='Notify'"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap_or_else(|error| fail(&format!("dbus-monitor: {error}")));
            let output = monitor.stdout.take().unwrap_or_else(|| fail("dbus-monitor has no output"));
            let seen = Arc::new(Mutex::new(Vec::<String>::new()));
            let sink = Arc::clone(&seen);
            std::thread::spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    sink.lock().unwrap_or_else(|error| error.into_inner()).push(line.trim().to_string());
                }
            });
            notify_until_seen(app, monitor, seen, Instant::now());
        });
        step("second navigation builds history", |app| {
            let page = page();
            let before = loads(page);
            app.load_url(page, &data_url(PAGE_B));
            wait_until(app, "page B", move |app| {
                loads(page) > before && app.can_go_back(page) && app.title(page).as_deref() == Some("Page B")
            });
        });
        step("title and url follow the page", |app| {
            let page = page();
            check(app.url(page).is_some_and(|url| url.starts_with("data:text/html")), "url is the data URL");
            wait_until(app, "the title of page B", move |app| app.title(page).as_deref() == Some("Page B"));
        });
        step("session state restores into a fresh web view", |app| {
            let state = app.session_state(page()).unwrap_or_else(|| fail("no session state"));
            check(!state.is_empty(), &format!("session state has {} bytes", state.len()));
            let mut options = page_options(Parent::Host(host()), Content::Url("about:blank".into()));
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
        step("replaced scripts run on the next load", |app| {
            let restored = id(|state| state.restored);
            let before = loads(restored);
            let source = "window.swapped = \"new\";".into();
            app.env_replace_scripts(restored, vec![UserScript { source, world: World::Page, all_frames: false }]);
            app.reload(restored);
            wait_until(app, "reload with new scripts", move |_| loads(restored) > before);
        });
        step("the replaced script is live", |app| {
            let restored = id(|state| state.restored);
            expect_eval(app, restored, World::Page, "return window.swapped;", "new", "replaced script");
        });
        step("clipboard round trip", |app| {
            app.clipboard_set("orbweave clipboard check");
            check(app.clipboard_get().as_deref() == Some("orbweave clipboard check"), "clipboard text");
            next(app);
        });
        step("destroy web views", |app| {
            let restored = id(|state| state.restored);
            app.destroy_webview(restored);
            check(app.url(restored).is_none(), "destroyed view is gone");
            check(app.page_usage(restored).is_none(), "a destroyed view has no process");
            next(app);
        });
    }

    fn site_url(path: &str) -> String {
        format!("http://{SITE_HOST}:{}{path}", STATE.with_borrow(|state| state.server_port))
    }

    fn visit(app: &mut App, path: &str) {
        let extra = extra();
        let before = loads(extra);
        app.load_url(extra, &site_url(path));
        wait_until(app, "the site page", move |_| loads(extra) > before);
    }

    fn plain_cookie(name: &str, domain: &str) -> Cookie {
        Cookie {
            name: name.into(),
            value: "synthetic".into(),
            domain: domain.into(),
            path: "/".into(),
            expires: SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|now| now.as_secs_f64().floor() + 3600.0),
            secure: false,
            http_only: false,
            same_site: None,
        }
    }

    fn expect_cookies(app: &mut App, expected: &'static [&'static str], label: &'static str) {
        app.cookies(
            COOKIE_STORE,
            Box::new(move |app, result| {
                let mut names: Vec<String> =
                    result.unwrap_or_else(|error| fail(&format!("read cookies: {error}"))).into_iter().map(|cookie| cookie.name).collect();
                names.sort();
                check(names == expected, &format!("{label}: {names:?}"));
                next(app);
            }),
        );
    }

    fn expect_deleted(app: &mut App, name: &str, expected: usize) {
        let key = CookieKey { name: name.into(), domain: ".example.com".into(), path: "/".into() };
        app.env_delete_cookies(
            COOKIE_STORE,
            vec![key],
            Box::new(move |app, result| {
                check(result == Ok(expected), &format!("deleted cookies: {result:?}"));
                next(app);
            }),
        );
    }

    fn expect_cleared(app: &mut App, sites: &[&str], kinds: &[SiteData], expected: &'static [&'static str]) {
        app.clear_site_data(
            COOKIE_STORE,
            sites.iter().map(|site| (*site).to_string()).collect(),
            kinds.to_vec(),
            Box::new(move |app, result| {
                let names = result.unwrap_or_else(|error| fail(&format!("clear site data: {error}")));
                check(names == expected, &format!("cleared sites: {names:?}"));
                next(app);
            }),
        );
    }

    fn wait_for_site(app: &mut App, started: Instant) {
        app.site_data_sites(
            COOKIE_STORE,
            Box::new(move |app, result| {
                let sites = result.unwrap_or_else(|error| fail(&format!("site data: {error}")));
                if [SITE_HOST, "example.com"].iter().all(|site| sites.iter().any(|name| name == site)) {
                    check(true, &format!("sites with data: {sites:?}"));
                    next(app);
                } else if started.elapsed() > WAIT_LIMIT {
                    fail(&format!("sites with data: {sites:?}"));
                } else {
                    later(app, POLL, move |app| wait_for_site(app, started));
                }
            }),
        );
    }

    fn queue_data_steps() {
        step("cookies for deleting", |app| {
            app.set_cookies(
                COOKIE_STORE,
                vec![plain_cookie("sid", ".example.com"), plain_cookie("theme", ".example.com")],
                Box::new(|app, result| {
                    check(result.is_ok(), &format!("set cookies {result:?}"));
                    next(app);
                }),
            );
        });
        step("one cookie is deleted by its key", |app| expect_deleted(app, "sid", 1));
        step("a missing cookie deletes nothing", |app| expect_deleted(app, "sid", 0));
        step("the other cookie stays", |app| expect_cookies(app, &["theme"], "cookies after deleting one"));
        step("a site page stores data", |app| {
            let mut options = page_options(Parent::Host(host()), Content::Url(site_url("/site?seed")));
            options.user_scripts.clear();
            options.store = COOKIE_STORE;
            let extra = app.create_webview(options);
            with_state(|state| state.extra = Some(extra));
            wait_until(app, "the site page", move |_| loads(extra) > 0);
        });
        step("sites with data are listed", |app| wait_for_site(app, Instant::now()));
        step("clearing without a kind is refused", |app| {
            app.clear_site_data(
                COOKIE_STORE,
                Vec::new(),
                Vec::new(),
                Box::new(|app, result| {
                    check(result.is_err(), "no kinds is an error");
                    next(app);
                }),
            );
        });
        step("clearing an unknown site removes nothing", |app| expect_cleared(app, &["missing.test"], &SiteData::ALL, &[]));
        step("clearing one site's cookies", |app| expect_cleared(app, &[SITE_HOST], &[SiteData::Cookies], &[SITE_HOST]));
        step("other sites keep their cookies", |app| expect_cookies(app, &["theme"], "cookies after clearing one site"));
        step("clearing cookies keeps local storage", |app| {
            expect_eval(app, extra(), World::Page, "return localStorage.getItem(\"seed\");", "kept", "local storage");
        });
        step("clearing one site's storage", |app| expect_cleared(app, &[SITE_HOST], &[SiteData::Storage], &[SITE_HOST]));
        step("the site opens again", |app| visit(app, "/site"));
        step("local storage is gone", |app| {
            expect_eval(app, extra(), World::Page, "return String(localStorage.getItem(\"seed\"));", "null", "cleared storage");
        });
        step("clearing every site", |app| expect_cleared(app, &[], &[SiteData::Cookies], &["example.com"]));
        step("no site keeps cookies", |app| expect_cookies(app, &[], "cookies after clearing every site"));
    }

    fn queue_emulation_steps() {
        step("the engine reports what it cannot emulate", |app| {
            let emulation = NativeEmulation {
                dark: Some(true),
                user_agent: Some(TEST_AGENT.into()),
                print: Some(true),
                device_scale: Some(2.0),
                javascript: Some(false),
                ..NativeEmulation::default()
            };
            let unsupported = app.env_emulate(extra(), &emulation);
            check(unsupported == ["colorScheme", "media", "dpr"], &format!("unsupported {unsupported:?}"));
            check(app.env_emulate(WebViewId(u32::MAX), &emulation) == ["tab"], "unknown web view");
            next(app);
        });
        step("the emulated page loads", |app| visit(app, "/site"));
        step("page scripts are off and the user agent is replaced", |app| {
            let expected = format!("[\"plain\",\"{TEST_AGENT}\"]");
            expect_eval(app, extra(), World::Agent, "return [document.title, navigator.userAgent];", expected, "emulated page");
        });
        step("emulation resets", |app| {
            let emulation = NativeEmulation {
                reset_appearance: true,
                user_agent: Some(String::new()),
                print: Some(false),
                javascript: Some(true),
                ..NativeEmulation::default()
            };
            check(app.env_emulate(extra(), &emulation).is_empty(), "reset is supported");
            visit(app, "/site");
        });
        step("page scripts and the user agent are back", |app| {
            let js = "return [document.title, navigator.userAgent.startsWith(\"Mozilla/5.0\")];";
            expect_eval(app, extra(), World::Agent, js, "[\"scripted\",true]", "page after reset");
        });
    }

    fn take_responses(webview: WebViewId) -> Vec<DocumentResponse> {
        with_state(|state| std::mem::take(&mut state.responses))
            .into_iter()
            .filter(|(id, _)| *id == webview)
            .map(|(_, response)| response)
            .collect()
    }

    fn header_values<'a>(response: &'a DocumentResponse, wanted: &str) -> Vec<&'a str> {
        response.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.as_str()).collect()
    }

    fn queue_response_steps() {
        step("a redirect to a page with a frame loads", |app| {
            take_responses(extra());
            visit(app, "/moved");
        });
        step("only the final document is reported", |app| {
            let responses = take_responses(extra());
            check(responses.len() == 1, &format!("document responses {responses:?}"));
            let response = &responses[0];
            check(response.url == site_url("/framed"), "the address after the redirect");
            check(response.status == 404 && response.mime == "text/html", "status and type");
            check(response.length == Some(FRAMED_PAGE.len() as i64), "length");
            check(header_values(response, "x-check").join(", ") == "one, two", "every header value");
            next(app);
        });
        step("a page without HTTP loads", |app| {
            let before = loads(extra());
            app.load_url(extra(), &data_url(PAGE_B));
            wait_until(app, "the data page", move |_| loads(extra()) > before);
        });
        step("a page without HTTP has no headers", |app| {
            let responses = take_responses(extra());
            check(
                responses.len() == 1 && responses[0].mime == "text/html" && responses[0].headers.is_empty(),
                &format!("data page {responses:?}"),
            );
            next(app);
        });
    }

    fn download_dir() -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-download-folder-{}", std::process::id()))
    }

    fn memory(app: &App, webview: WebViewId) -> u64 {
        app.page_usage(webview).map_or(0, |usage| usage.memory_bytes)
    }

    fn expect_own_memory(app: &mut App) {
        let before = (memory(app, extra()), memory(app, page()));
        app.eval(
            extra(),
            World::Page,
            "window.ballast = new Uint8Array(100 * 1024 * 1024).fill(7); return ballast.length;",
            Box::new(move |app, result| {
                check(result.is_ok(), &format!("ballast {result:?}"));
                let after = (memory(app, extra()), memory(app, page()));
                check(after.0 > before.0 + BALLAST_SEEN, &format!("the page that allocates grows: {before:?} {after:?}"));
                check(after.1 < before.1 + BALLAST_SEEN / 2, &format!("the other page does not: {before:?} {after:?}"));
                next(app);
            }),
        );
    }

    fn cpu(app: &App) -> u64 {
        app.page_usage(extra()).map_or(0, |usage| usage.cpu_ms)
    }

    fn burn_until_counted(app: &mut App, before: u64, started: Instant) {
        app.eval(
            extra(),
            World::Page,
            "const end = performance.now() + 100; while (performance.now() < end); return true;",
            Box::new(move |app, result| {
                let after = cpu(app);
                check(result.is_ok(), &format!("busy page {result:?}"));
                if after >= before + BUSY_CPU_MS {
                    return next(app);
                }
                check(started.elapsed() < WAIT_LIMIT, &format!("cpu {before} ms, then {after} ms"));
                burn_until_counted(app, before, started);
            }),
        );
    }

    fn queue_usage_steps() {
        step("every loaded page reports its process", |app| {
            check(app.page_usage(WebViewId(9999)).is_none(), "unknown pages have no process");
            wait_until(app, "page usage", |app| [page(), extra()].iter().all(|webview| memory(app, *webview) > 1_000_000));
        });
        step("memory belongs to the page that allocates it", expect_own_memory);
        step("another site can move the page to another process", |app| {
            let before = loads(extra());
            app.load_url(extra(), &site_url("/site").replace(SITE_HOST, "localhost"));
            wait_until(app, "page usage on another site", move |app| loads(extra()) > before && app.page_usage(extra()).is_some());
        });
        step("the new process is the one measured", expect_own_memory);
        step("a busy page uses CPU time", |app| {
            let before = cpu(app);
            burn_until_counted(app, before, Instant::now());
        });
    }

    fn queue_download_steps() {
        step("a web view downloads into its own folder", |app| {
            app.env_set_download_directory(extra(), Some(download_dir()));
            let before = STATE.with_borrow(|state| state.downloads_finished.len());
            app.load_url(extra(), &site_url("/report.txt"));
            wait_until(app, "download into the folder", move |_| STATE.with_borrow(|state| state.downloads_finished.len() > before));
        });
        step("the folder holds the file", |app| {
            let path = STATE.with_borrow(|state| state.downloads_finished.last().and_then(|(_, path, _)| path.clone()));
            check(path.as_ref().is_some_and(|path| path.starts_with(download_dir())), &format!("download path {path:?}"));
            let body = path.and_then(|path| std::fs::read_to_string(path).ok());
            check(body.as_deref() == Some(ATTACHMENT_BODY), &format!("download body {body:?}"));
            let responses = take_responses(extra());
            check(
                responses.len() == 1 && responses[0].url == site_url("/report.txt") && responses[0].status == 200,
                &format!("a response that downloads is reported {responses:?}"),
            );
            next(app);
        });
        step("a slow download starts", |app| {
            let before = STATE.with_borrow(|state| state.downloads_started.len());
            app.load_url(extra(), &site_url("/slow"));
            wait_until(app, "slow download", move |_| STATE.with_borrow(|state| state.downloads_started.len() > before));
        });
        step("a running download is cancelled", |app| {
            let (download, before) = STATE
                .with_borrow(|state| (state.downloads_started.last().map_or(0, |(download, _)| *download), state.downloads_finished.len()));
            check(!app.env_cancel_download(u32::MAX), "an unknown download is not cancelled");
            check(app.env_cancel_download(download), "the download is cancelled");
            wait_until(app, "cancelled download", move |_| STATE.with_borrow(|state| state.downloads_finished.len() > before));
        });
        step("a cancelled download leaves no file", |app| {
            let (download, path, error) =
                STATE.with_borrow(|state| state.downloads_finished.last().cloned()).unwrap_or_else(|| fail("no finished download"));
            check(path.is_none() && error.is_some(), &format!("cancelled download {path:?} {error:?}"));
            check(!app.env_cancel_download(download), "a finished download cannot be cancelled");
            let files = std::fs::read_dir(download_dir()).map(|entries| entries.flatten().count()).unwrap_or(0);
            check(files == 1, &format!("{files} files in the folder"));
            let _ = std::fs::remove_dir_all(download_dir());
            app.destroy_webview(extra());
            next(app);
        });
    }

    fn notify_until_seen(app: &mut App, mut monitor: Child, seen: Arc<Mutex<Vec<String>>>, started: Instant) {
        let lines = seen.lock().map(|lines| lines.clone()).unwrap_or_default();
        let has = |text: &str| lines.iter().any(|line| line == text);
        let arrived = has("string \"Watcher w1\"") && has("string \"1 &lt; 2 &amp;&amp; done\"");
        if arrived || started.elapsed() > WAIT_LIMIT {
            let _ = monitor.kill();
            let _ = monitor.wait();
            check(arrived, &format!("the notification was on the session bus: {lines:?}"));
            return next(app);
        }
        check(app.env_notify("Watcher w1", "1 < 2 && done"), "the notification was sent");
        later(app, POLL * 4, move |app| notify_until_seen(app, monitor, seen, started));
    }

    fn response(headers: &str, length: usize, body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\n{headers}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}")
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
        let attachment = "Content-Type: text/plain\r\nContent-Disposition: attachment; filename=\"orbweave-download-check.txt\"";
        if request.starts_with(b"GET /site") {
            let _ = stream.write_all(response("Content-Type: text/html", SITE_PAGE.len(), SITE_PAGE).as_bytes());
        } else if request.starts_with(b"GET /slow") {
            let _ = stream.write_all(response(attachment, SLOW_LENGTH, &"slow ".repeat(SLOW_LENGTH / 10)).as_bytes());
            std::thread::sleep(SLOW_HOLD);
        } else {
            let _ = stream.write_all(respond(&String::from_utf8_lossy(&request)).as_bytes());
        }
    }

    fn respond(request: &str) -> String {
        let path = request.split(' ').nth(1).unwrap_or_default();
        let page = "Content-Type: text/html";
        let (status, headers, body) = match path {
            "/echo" => ("200 OK", page, format!("<title>Echo</title><pre>{}</pre>", request.to_ascii_lowercase())),
            "/moved" => ("302 Found", "Location: /framed", String::new()),
            "/framed" => {
                ("404 Not Found", "Content-Type: text/html; charset=utf-8\r\nX-Check: one\r\nX-Check: two", FRAMED_PAGE.to_string())
            }
            "/staff" if request.contains(&format!("Basic {STAFF_TOKEN}")) => ("200 OK", page, "<title>Staff</title>".to_string()),
            "/staff" => (
                "401 Unauthorized",
                "WWW-Authenticate: Basic realm=\"Staff\"\r\nContent-Type: text/html",
                "<title>Locked</title>".to_string(),
            ),
            _ => (
                "200 OK",
                "Content-Type: text/plain\r\nContent-Disposition: attachment; filename=\"orbweave-download-check.txt\"",
                ATTACHMENT_BODY.to_string(),
            ),
        };
        format!("HTTP/1.1 {status}\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn serve_attachment() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|error| fail(&format!("bind: {error}")));
        let port = listener.local_addr().map(|address| address.port()).unwrap_or_else(|error| fail(&format!("port: {error}")));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || answer(stream));
            }
        });
        port
    }

    pub fn start() {
        unsafe { std::env::set_var("ORBWEAVE_HEADLESS", "1") };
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
        super::gtk_log::fail_on_criticals();
        run(handle);
    }
}

#[cfg(target_os = "linux")]
mod gtk {
    use std::cell::Cell;
    use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};

    type Ptr = *mut c_void;

    #[cfg_attr(target_env = "gnu", link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
        fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
    }

    const RTLD_NOW: c_int = 2;
    const FAR: c_int = 30_000;

    fn symbol(name: &CStr) -> Ptr {
        let found = unsafe { dlsym(dlopen(c"libwebkitgtk-6.0.so.4".as_ptr(), RTLD_NOW), name.as_ptr()) };
        assert!(!found.is_null(), "GTK and WebKitGTK have no symbol {name:?}");
        found
    }

    fn pointer(name: &CStr, widget: Ptr) -> Ptr {
        unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr) -> Ptr>(symbol(name))(widget) }
    }

    fn flag(name: &CStr, widget: Ptr) -> bool {
        unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr) -> c_int>(symbol(name))(widget) != 0 }
    }

    fn text(name: &CStr, widget: Ptr) -> String {
        unsafe { CStr::from_ptr(pointer(name, widget).cast()) }.to_string_lossy().into_owned()
    }

    fn toplevels() -> Vec<Ptr> {
        type Count = unsafe extern "C" fn(Ptr) -> c_uint;
        type Item = unsafe extern "C" fn(Ptr, c_uint) -> Ptr;
        unsafe {
            let list = std::mem::transmute::<Ptr, unsafe extern "C" fn() -> Ptr>(symbol(c"gtk_window_get_toplevels"))();
            let count = std::mem::transmute::<Ptr, Count>(symbol(c"g_list_model_get_n_items"))(list);
            let item = std::mem::transmute::<Ptr, Item>(symbol(c"g_list_model_get_item"));
            (0..count)
                .map(|index| {
                    let window = item(list, index);
                    pointer(c"g_object_unref", window);
                    window
                })
                .collect()
        }
    }

    fn descendants(widget: Ptr, kind: &str, out: &mut Vec<Ptr>) {
        if text(c"g_type_name_from_instance", widget) == kind {
            out.push(widget);
        }
        let mut child = pointer(c"gtk_widget_get_first_child", widget);
        while !child.is_null() {
            descendants(child, kind, out);
            child = pointer(c"gtk_widget_get_next_sibling", child);
        }
    }

    pub struct View(Ptr);

    unsafe extern "C" fn on_notify(_object: Ptr, _spec: Ptr, count: Ptr) {
        let count = unsafe { &*count.cast::<Cell<u32>>() };
        count.set(count.get() + 1);
    }

    impl View {
        pub fn corner_classes(&self) -> Vec<String> {
            let list = pointer(c"gtk_widget_get_css_classes", self.0).cast::<Ptr>();
            let classes = (0..)
                .map(|index| unsafe { *list.add(index) })
                .take_while(|name| !name.is_null())
                .map(|name| unsafe { CStr::from_ptr(name.cast()) }.to_string_lossy().into_owned())
                .filter(|name| name.starts_with("orbweave-corners"))
                .collect();
            pointer(c"g_strfreev", list.cast());
            classes
        }

        pub fn clips(&self) -> bool {
            flag(c"gtk_widget_get_overflow", self.0)
        }

        pub fn count_class_changes(&self) -> &'static Cell<u32> {
            type Connect = unsafe extern "C" fn(Ptr, *const c_char, Ptr, Ptr, Ptr, c_int) -> c_ulong;
            let count: &'static Cell<u32> = Box::leak(Box::default());
            let data = std::ptr::from_ref(count).cast_mut().cast();
            unsafe {
                let connect = std::mem::transmute::<Ptr, Connect>(symbol(c"g_signal_connect_data"));
                connect(self.0, c"notify::css-classes".as_ptr(), on_notify as Ptr, data, std::ptr::null_mut(), 0);
            }
            count
        }

        pub fn draw(&self) -> Option<Vec<u8>> {
            type Snapshot = unsafe extern "C" fn(Ptr, Ptr, f64, f64);
            type Render = unsafe extern "C" fn(Ptr, Ptr, *const f32) -> Ptr;
            type Data = unsafe extern "C" fn(Ptr, *mut usize) -> *const u8;
            let size = |name| unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr) -> c_int>(symbol(name))(self.0) as f32 };
            let (width, height) = (size(c"gtk_widget_get_width"), size(c"gtk_widget_get_height"));
            unsafe {
                let paintable = pointer(c"gtk_widget_paintable_new", self.0);
                let snapshot = std::mem::transmute::<Ptr, unsafe extern "C" fn() -> Ptr>(symbol(c"gtk_snapshot_new"))();
                let paint = std::mem::transmute::<Ptr, Snapshot>(symbol(c"gdk_paintable_snapshot"));
                paint(paintable, snapshot, f64::from(width), f64::from(height));
                pointer(c"g_object_unref", paintable);
                let node = pointer(c"gtk_snapshot_free_to_node", snapshot);
                if node.is_null() {
                    return None;
                }
                let renderer = pointer(c"gtk_native_get_renderer", pointer(c"gtk_widget_get_native", self.0));
                let render = std::mem::transmute::<Ptr, Render>(symbol(c"gsk_renderer_render_texture"));
                let texture = render(renderer, node, [0.0, 0.0, width, height].as_ptr());
                pointer(c"gsk_render_node_unref", node);
                let bytes = pointer(c"gdk_texture_save_to_png_bytes", texture);
                pointer(c"g_object_unref", texture);
                let mut length = 0;
                let data = std::mem::transmute::<Ptr, Data>(symbol(c"g_bytes_get_data"))(bytes, &mut length);
                let png = std::slice::from_raw_parts(data, length).to_vec();
                pointer(c"g_bytes_unref", bytes);
                Some(png)
            }
        }
    }

    pub fn view_titled(title: &str) -> Option<View> {
        let mut views = Vec::new();
        for window in toplevels() {
            descendants(window, "WebKitWebView", &mut views);
        }
        views
            .into_iter()
            .find(|view| !pointer(c"webkit_web_view_get_title", *view).is_null() && text(c"webkit_web_view_get_title", *view) == title)
            .map(View)
    }

    pub struct MenuItem {
        button: Ptr,
        pub title: String,
    }

    impl MenuItem {
        pub fn sensitive(&self) -> bool {
            flag(c"gtk_widget_is_sensitive", self.button)
        }

        pub fn mapped(&self) -> bool {
            flag(c"gtk_widget_get_mapped", self.button)
        }

        pub fn activate(&self) {
            assert!(flag(c"gtk_widget_activate", self.button), "{} cannot be chosen", self.title);
        }
    }

    fn display() -> Ptr {
        unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn() -> Ptr>(symbol(c"gdk_display_get_default"))() }
    }

    pub fn has_seat() -> bool {
        !pointer(c"gdk_display_get_default_seat", display()).is_null()
    }

    pub fn rest_pointer_in_corner() {
        type Root = unsafe extern "C" fn(Ptr) -> c_ulong;
        type Warp = unsafe extern "C" fn(Ptr, c_ulong, c_ulong, c_int, c_int, c_uint, c_uint, c_int, c_int) -> c_int;
        let display = display();
        if text(c"g_type_name_from_instance", display) != "GdkX11Display" {
            return;
        }
        let server = pointer(c"gdk_x11_display_get_xdisplay", display);
        unsafe {
            let root = std::mem::transmute::<Ptr, Root>(symbol(c"XDefaultRootWindow"))(server);
            std::mem::transmute::<Ptr, Warp>(symbol(c"XWarpPointer"))(server, 0, root, 0, 0, 0, 0, FAR, FAR);
        }
        flag(c"XFlush", server);
    }

    pub fn toplevel_count() -> usize {
        toplevels().len()
    }

    pub fn menu_items() -> Vec<MenuItem> {
        let mut buttons = Vec::new();
        for window in toplevels() {
            descendants(window, "GtkModelButton", &mut buttons);
        }
        buttons
            .into_iter()
            .map(|button| {
                let mut labels = Vec::new();
                descendants(button, "GtkLabel", &mut labels);
                MenuItem { button, title: labels.first().map(|label| text(c"gtk_label_get_text", *label)).unwrap_or_default() }
            })
            .collect()
    }
}
