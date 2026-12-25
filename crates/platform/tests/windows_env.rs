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
    use std::time::{Duration, Instant};

    use orbweave_platform::slices::data::SiteData;
    use orbweave_platform::slices::env::{CookieKey, NativeEmulation};
    use orbweave_platform::{
        App, Content, Cookie, Event, HostId, Parent, Rect, Store, WebViewId, WebViewOptions, World, run, set_chrome_resolver, set_hidden,
    };

    const WATCHDOG: Duration = Duration::from_secs(180);
    const WAIT_LIMIT: Duration = Duration::from_secs(20);
    const COLD_START_LIMIT: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(50);
    const WORK: Store = Store::Persistent(*b"orbweave-env-001");
    const HOME: Store = Store::Persistent(*b"orbweave-env-002");
    const SITE_HOST: &str = "127.0.0.1";
    const TEST_AGENT: &str = "ExampleBrowser/1.0";
    const ATTACHMENT_BODY: &str = "orbweave attachment body";
    const SLOW_LENGTH: usize = 50_000_000;
    const SITE_PAGE: &str = r#"<!doctype html><html><head><title>plain</title></head><body>site<script>
document.title = "scripted";
if (location.search === "?seed") {
  localStorage.setItem("seed", "kept");
  sessionStorage.setItem("seed", "kept");
  document.cookie = "seed=synthetic; max-age=3600; path=/";
  const request = indexedDB.open("notes", 1);
  request.onupgradeneeded = () => request.result.createObjectStore("notes");
  request.onsuccess = () => {
    const change = request.result.transaction("notes", "readwrite");
    change.objectStore("notes").put("x".repeat(100000), "note");
    change.oncomplete = () => { request.result.close(); document.title = "seeded"; };
  };
}
</script></body></html>"#;

    const STORED: &str = "return [localStorage.getItem(\"seed\"), sessionStorage.getItem(\"seed\"), document.cookie];";
    const CONDITIONS: &str = "return [matchMedia(\"(prefers-color-scheme: dark)\").matches, matchMedia(\"(prefers-reduced-motion: reduce)\").matches, matchMedia(\"print\").matches, devicePixelRatio === 3];";
    const IDENTITY: &str = "return [document.title, navigator.userAgent === \"ExampleBrowser/1.0\"];";

    type Step = Box<dyn FnOnce(&mut App)>;

    #[derive(Default)]
    struct State {
        host: Option<HostId>,
        work: Option<WebViewId>,
        home: Option<WebViewId>,
        port: u16,
        loads: HashMap<WebViewId, usize>,
        started: Vec<u32>,
        finished: Vec<(u32, Option<PathBuf>, Option<String>)>,
        passed: usize,
    }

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

    fn with_state<R>(act: impl FnOnce(&mut State) -> R) -> R {
        STATE.with_borrow_mut(act)
    }

    fn check(condition: bool, message: &str) {
        if !condition {
            fail(message);
        }
        with_state(|state| state.passed += 1);
        println!("ok: {message}");
    }

    fn work() -> WebViewId {
        with_state(|state| state.work).unwrap_or_else(|| fail("work web view missing"))
    }

    fn home() -> WebViewId {
        with_state(|state| state.home).unwrap_or_else(|| fail("home web view missing"))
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
                println!("all {} checks passed", with_state(|state| state.passed));
                app.quit();
            }
        }
    }

    fn later(app: &mut App, job: impl FnOnce(&mut App) + 'static) {
        let key = NEXT_TIMER.with_borrow_mut(|counter| {
            *counter += 1;
            *counter
        });
        TIMERS.with_borrow_mut(|timers| timers.insert(key, Box::new(job)));
        let proxy = app.proxy();
        std::thread::spawn(move || {
            std::thread::sleep(POLL);
            proxy.send(Box::new(move |app| {
                let job = TIMERS.with_borrow_mut(|timers| timers.remove(&key));
                if let Some(job) = job {
                    job(app);
                }
            }));
        });
    }

    fn poll(app: &mut App, label: &'static str, deadline: Instant, condition: impl Fn() -> bool + 'static) {
        if condition() {
            next(app);
        } else if Instant::now() > deadline {
            fail(&format!("timed out waiting for {label}"));
        } else {
            later(app, move |app| poll(app, label, deadline, condition));
        }
    }

    fn wait_until(app: &mut App, label: &'static str, condition: impl Fn() -> bool + 'static) {
        poll(app, label, Instant::now() + WAIT_LIMIT, condition);
    }

    fn eventually(app: &mut App, webview: WebViewId, js: &'static str, expected: &'static str, label: &'static str) {
        retry(app, webview, js, expected, label, Instant::now());
    }

    fn retry(app: &mut App, webview: WebViewId, js: &'static str, expected: &'static str, label: &'static str, started: Instant) {
        app.eval(
            webview,
            World::Agent,
            js,
            Box::new(move |app, result| match result {
                Ok(value) if value == expected => {
                    check(true, label);
                    next(app);
                }
                Ok(value) if started.elapsed() > WAIT_LIMIT => fail(&format!("{label}: got {value}")),
                Err(error) => fail(&format!("{label}: {error}")),
                Ok(_) => later(app, move |app| retry(app, webview, js, expected, label, started)),
            }),
        );
    }

    fn loads(webview: WebViewId) -> usize {
        with_state(|state| state.loads.get(&webview).copied().unwrap_or(0))
    }

    fn site_url(path: &str) -> String {
        format!("http://{SITE_HOST}:{}{path}", with_state(|state| state.port))
    }

    fn visit(app: &mut App, webview: WebViewId, path: &str) {
        let before = loads(webview);
        app.load_url(webview, &site_url(path));
        wait_until(app, "a page load", move || loads(webview) > before);
    }

    fn open(app: &mut App, store: Store, path: &str) -> WebViewId {
        let host = with_state(|state| state.host).unwrap_or_else(|| fail("host missing"));
        app.create_webview(WebViewOptions {
            parent: Parent::Host(host),
            frame: Rect::new(0.0, 0.0, 800.0, 600.0),
            store,
            content: Content::Url(site_url(path)),
            user_scripts: Vec::new(),
            transparent: false,
            agent: true,
            user_agent: None,
            session: None,
            https_upgrade: false,
        })
    }

    fn handle(app: &mut App, event: Event) {
        match event {
            Event::Ready => {
                let host = app.create_host(800.0, 600.0);
                with_state(|state| state.host = Some(host));
                queue_emulation_steps();
                queue_data_steps();
                queue_download_steps();
                queue_file_steps();
                next(app);
            }
            Event::LoadFinished { webview, .. } => with_state(|state| *state.loads.entry(webview).or_default() += 1),
            Event::LoadFailed { url, error, .. } => fail(&format!("load failed for {url}: {error}")),
            Event::DownloadStarted { id, .. } => with_state(|state| state.started.push(id)),
            Event::DownloadFinished { id, path, error } => with_state(|state| {
                if !state.started.contains(&id) {
                    fail("a download finished before it started");
                }
                state.finished.push((id, path, error));
            }),
            Event::WebProcessTerminated { .. } => fail("web content process terminated"),
            _ => {}
        }
    }

    fn reset() -> NativeEmulation {
        NativeEmulation {
            reset_appearance: true,
            user_agent: Some(String::new()),
            print: Some(false),
            javascript: Some(true),
            ..NativeEmulation::default()
        }
    }

    fn queue_emulation_steps() {
        step("emulation set before the engine is ready covers the first load", |app| {
            let work = open(app, WORK, "/site");
            with_state(|state| state.work = Some(work));
            let emulation = NativeEmulation { user_agent: Some(TEST_AGENT.into()), javascript: Some(false), ..NativeEmulation::default() };
            check(app.env_emulate(work, &emulation).is_empty(), "every setting is supported");
            check(app.env_emulate(WebViewId(u32::MAX), &emulation) == ["tab"], "an unknown web view is reported");
            poll(app, "the first load", Instant::now() + COLD_START_LIMIT, move || loads(work) > 0);
        });
        step("scripts are off and the user agent is replaced", |app| {
            eventually(app, work(), IDENTITY, "[\"plain\",true]", "first load is emulated");
        });
        step("page conditions change in place", |app| {
            let emulation = NativeEmulation {
                dark: Some(true),
                reduced_motion: Some(true),
                print: Some(true),
                device_scale: Some(3.0),
                ..NativeEmulation::default()
            };
            check(app.env_emulate(work(), &emulation).is_empty(), "page conditions are supported");
            eventually(app, work(), CONDITIONS, "[true,true,true,true]", "page conditions are emulated");
        });
        step("emulation survives a navigation", |app| visit(app, work(), "/site?again"));
        step("the next page is emulated too", |app| {
            eventually(app, work(), CONDITIONS, "[true,true,true,true]", "page conditions after a navigation");
        });
        step("emulation resets", |app| {
            check(app.env_emulate(work(), &reset()).is_empty(), "a reset is supported");
            visit(app, work(), "/site");
        });
        step("scripts and the user agent are back", |app| {
            eventually(app, work(), IDENTITY, "[\"scripted\",false]", "identity after a reset");
        });
        step("print and device scale are back", |app| {
            let js = "return [matchMedia(\"print\").matches, devicePixelRatio === 3];";
            eventually(app, work(), js, "[false,false]", "page conditions after a reset");
        });
    }

    fn plain_cookie(name: &str, path: &str) -> Cookie {
        Cookie {
            name: name.into(),
            value: "synthetic".into(),
            domain: ".example.com".into(),
            path: path.into(),
            expires: None,
            secure: false,
            http_only: false,
            same_site: None,
        }
    }

    fn expect_cookies(app: &mut App, store: Store, expected: &'static [(&'static str, &'static str)], label: &'static str) {
        app.cookies(
            store,
            Box::new(move |app, result| {
                let cookies = result.unwrap_or_else(|error| fail(&format!("cookies: {error}")));
                let mut keys: Vec<(&str, &str)> = cookies.iter().map(|cookie| (cookie.name.as_str(), cookie.path.as_str())).collect();
                keys.sort_unstable();
                check(keys == expected, &format!("{label}: {keys:?}"));
                next(app);
            }),
        );
    }

    fn expect_deleted(app: &mut App, name: &str, domain: &str, path: &str, expected: usize) {
        app.env_delete_cookies(
            WORK,
            vec![CookieKey { name: name.into(), domain: domain.into(), path: path.into() }],
            Box::new(move |app, result| {
                check(result == Ok(expected), &format!("deleted cookies {result:?}"));
                next(app);
            }),
        );
    }

    fn expect_cleared(app: &mut App, sites: &[&str], kinds: &[SiteData], expected: &'static [&'static str]) {
        app.clear_site_data(
            WORK,
            sites.iter().map(|site| (*site).to_string()).collect(),
            kinds.to_vec(),
            Box::new(move |app, result| {
                let names = result.unwrap_or_else(|error| fail(&format!("clear site data: {error}")));
                check(names == expected, &format!("cleared sites {names:?}"));
                next(app);
            }),
        );
    }

    fn wait_for_sites(app: &mut App, started: Instant) {
        app.site_data_sites(
            WORK,
            Box::new(move |app, result| {
                let sites = result.unwrap_or_else(|error| fail(&format!("site data: {error}")));
                if sites == [SITE_HOST, "example.com"] {
                    check(true, "sites with data are listed");
                    next(app);
                } else if started.elapsed() > WAIT_LIMIT {
                    fail(&format!("sites with data {sites:?}"));
                } else {
                    later(app, move |app| wait_for_sites(app, started));
                }
            }),
        );
    }

    fn queue_data_steps() {
        for store in [WORK, HOME] {
            step("cookies are set in each Space", move |app| {
                app.set_cookies(
                    store,
                    vec![plain_cookie("sid", "/"), plain_cookie("sid", "/app"), plain_cookie("theme", "/")],
                    Box::new(|app, result| {
                        check(result.is_ok(), &format!("set cookies {result:?}"));
                        next(app);
                    }),
                );
            });
        }
        step("a cookie is not deleted by a different domain", |app| expect_deleted(app, "sid", "www.example.com", "/", 0));
        step("one cookie is deleted by its exact key", |app| expect_deleted(app, "sid", ".example.com", "/", 1));
        step("a missing cookie deletes nothing", |app| expect_deleted(app, "sid", ".example.com", "/", 0));
        step("cookies with another path or name stay", |app| {
            expect_cookies(app, WORK, &[("sid", "/app"), ("theme", "/")], "cookies after deleting one");
        });
        step("the other Space keeps its cookies", |app| {
            expect_cookies(app, HOME, &[("sid", "/"), ("sid", "/app"), ("theme", "/")], "cookies in the other Space");
        });
        step("both Spaces open the site", |app| {
            let home = open(app, HOME, "/site?seed");
            with_state(|state| state.home = Some(home));
            wait_until(app, "the other Space's page", move || loads(home) > 0);
        });
        step("the first Space stores data", |app| visit(app, work(), "/site?seed"));
        for pick in [work, home] {
            step("the page finished storing", move |app| {
                eventually(app, pick(), "return document.title;", "seeded", "the page stored data")
            });
        }
        step("sites with data are listed", |app| wait_for_sites(app, Instant::now()));
        step("clearing without a kind is refused", |app| {
            app.clear_site_data(
                WORK,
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
        step("storage stays without its cookies", |app| {
            eventually(app, work(), STORED, "[\"kept\",\"kept\",\"\"]", "only the cookies are gone");
        });
        step("other sites keep their cookies", |app| {
            expect_cookies(app, WORK, &[("sid", "/app"), ("theme", "/")], "cookies after clearing one site");
        });
        step("clearing one site's storage", |app| expect_cleared(app, &[SITE_HOST], &[SiteData::Storage], &[SITE_HOST]));
        step("the site opens again", |app| visit(app, work(), "/site"));
        step("storage is gone", |app| eventually(app, work(), STORED, "[null,null,\"\"]", "the storage is gone"));
        step("clearing every site's cookies", |app| expect_cleared(app, &[], &[SiteData::Cookies], &["example.com"]));
        step("no cookies are left", |app| expect_cookies(app, WORK, &[], "cookies after clearing the Space"));
        step("the other Space keeps its site data", |app| {
            eventually(app, home(), STORED, "[\"kept\",\"kept\",\"seed=synthetic\"]", "the other Space is untouched");
        });
    }

    fn scratch_dir() -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-env-files-{}", std::process::id()))
    }

    fn queue_download_steps() {
        step("a web view downloads into its own folder", |app| {
            app.env_set_download_directory(work(), Some(scratch_dir()));
            app.load_url(work(), &site_url("/report.txt"));
            wait_until(app, "a finished download", || with_state(|state| !state.finished.is_empty()));
        });
        step("the folder holds the file", |app| {
            let path = with_state(|state| state.finished.last().and_then(|(_, path, _)| path.clone()));
            let path = path.unwrap_or_else(|| fail("the download has no path"));
            check(path.starts_with(scratch_dir()), &format!("download path {}", path.display()));
            check(std::fs::read_to_string(&path).ok().as_deref() == Some(ATTACHMENT_BODY), "download body");
            next(app);
        });
        step("a slow download starts", |app| {
            app.load_url(work(), &site_url("/slow"));
            wait_until(app, "a slow download", || with_state(|state| state.started.len() > 1));
        });
        step("a running download is cancelled", |app| {
            let id = with_state(|state| state.started.last().copied()).unwrap_or_default();
            check(!app.env_cancel_download(u32::MAX), "an unknown download is not cancelled");
            check(app.env_cancel_download(id), "the download is cancelled");
            wait_until(app, "the cancelled download", || with_state(|state| state.finished.len() > 1));
        });
        step("a cancelled download is reported as cancelled", |app| {
            let (id, path, error) = with_state(|state| state.finished.last().cloned()).unwrap_or_else(|| fail("no finished download"));
            check(path.is_none() && error.as_deref() == Some("canceled"), &format!("cancelled download {path:?} {error:?}"));
            check(!app.env_cancel_download(id), "a finished download cannot be cancelled");
            next(app);
        });
    }

    fn queue_file_steps() {
        step("a file is marked as downloaded", |app| {
            let path = scratch_dir().join("synthetic.exe");
            check(std::fs::write(&path, "synthetic").is_ok(), "a synthetic file is written");
            check(app.env_quarantine(&path), "the file is marked");
            check(app.env_quarantine(&path), "marking twice is fine");
            let stream = std::fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap_or_default();
            check(stream.contains("ZoneId=3"), &format!("zone stream {stream:?}"));
            check(std::fs::read_to_string(&path).ok().as_deref() == Some("synthetic"), "the file itself is unchanged");
            let missing = scratch_dir().join("missing.exe");
            check(!app.env_quarantine(&missing) && !missing.exists(), "a missing file is neither marked nor created");
            next(app);
        });
        step("hidden mode shows no notification", |app| {
            check(!app.env_notify("Watcher w1", "done"), "no notification in hidden mode");
            let _ = std::fs::remove_dir_all(scratch_dir());
            next(app);
        });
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
        let attachment = "Content-Type: text/plain\r\nContent-Disposition: attachment; filename=\"orbweave-env-check.txt\"";
        if request.starts_with(b"GET /site") {
            let _ = stream.write_all(response("Content-Type: text/html", SITE_PAGE.len(), SITE_PAGE).as_bytes());
        } else if request.starts_with(b"GET /report.txt ") {
            let _ = stream.write_all(response(attachment, ATTACHMENT_BODY.len(), ATTACHMENT_BODY).as_bytes());
        } else if request.starts_with(b"GET /slow ") {
            let _ = stream.write_all(response(attachment, SLOW_LENGTH, &"slow ".repeat(20_000)).as_bytes());
            std::thread::sleep(WATCHDOG);
        } else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }

    fn serve() -> u16 {
        let listener = TcpListener::bind((SITE_HOST, 0)).unwrap_or_else(|error| fail(&format!("bind: {error}")));
        let port = listener.local_addr().map(|address| address.port()).unwrap_or_else(|error| fail(&format!("port: {error}")));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || answer(stream));
            }
        });
        port
    }

    pub fn start() {
        let data = std::env::temp_dir().join(format!("orbweave-env-check-{}", std::process::id()));
        unsafe { std::env::set_var("ORBWEAVE_DATA_DIR", &data) };
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        set_hidden(true);
        let port = serve();
        with_state(|state| state.port = port);
        set_chrome_resolver(Box::new(|_| None));
        run(handle);
    }
}
