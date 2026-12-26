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
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use orbweave_platform::slices::PageEvent;
    use orbweave_platform::slices::page::{AuthAnswer, AuthChallenge, ImageFormat, PrintOptions, Rgba};
    use orbweave_platform::{
        App, Content, Event, HostId, Parent, Pick, Rect, Store, UserScript, WebViewId, WebViewOptions, World, run, set_chrome_resolver,
        set_hidden,
    };

    const HOST_SIZE: (f64, f64) = (800.0, 600.0);
    const WATCHDOG: Duration = Duration::from_secs(180);
    const WAIT_LIMIT: Duration = Duration::from_secs(20);
    const COLD_START_LIMIT: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(50);
    const ATTACHMENT_BODY: &str = "orbweave attachment body";
    const STAFF_TOKEN: &str = "YWRhOmNvcnJlY3Q=";

    #[derive(Default)]
    struct State {
        host: Option<HostId>,
        page: Option<WebViewId>,
        port: u16,
        settled: HashMap<WebViewId, usize>,
        answers: VecDeque<AuthAnswer>,
        challenges: Vec<AuthChallenge>,
        downloads: Vec<(Option<PathBuf>, Option<String>)>,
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

    fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
        STATE.with_borrow_mut(f)
    }

    fn check(condition: bool, message: &str) {
        if !condition {
            fail(message);
        }
        with_state(|state| state.passed += 1);
        println!("ok: {message}");
    }

    fn page() -> WebViewId {
        with_state(|state| state.page).unwrap_or_else(|| fail("web view missing"))
    }

    fn server_url(path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", with_state(|state| state.port))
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

    fn poll(app: &mut App, label: &'static str, deadline: Instant, condition: impl Fn(&App) -> bool + 'static) {
        if condition(app) {
            next(app);
        } else if Instant::now() > deadline {
            fail(&format!("timed out waiting for {label}"));
        } else {
            later(app, POLL, move |app| poll(app, label, deadline, condition));
        }
    }

    fn wait_until(app: &mut App, label: &'static str, condition: impl Fn(&App) -> bool + 'static) {
        poll(app, label, Instant::now() + WAIT_LIMIT, condition);
    }

    fn settled(webview: WebViewId) -> usize {
        with_state(|state| state.settled.get(&webview).copied().unwrap_or(0))
    }

    fn navigate(app: &mut App, label: &'static str, act: impl FnOnce(&mut App, WebViewId)) {
        let page = page();
        let before = settled(page);
        act(app, page);
        wait_until(app, label, move |_| settled(page) > before);
    }

    fn expect_eval(app: &mut App, world: World, js: &str, expected: &'static str, label: &'static str) {
        app.eval(
            page(),
            world,
            js,
            Box::new(move |app, result| {
                check(result.as_deref() == Ok(expected), &format!("{label}: {result:?}"));
                next(app);
            }),
        );
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-page-check-{}-{name}", std::process::id()))
    }

    fn sample_image() -> Rgba {
        let mut image = Rgba::new(40, 20);
        for y in 0..20 {
            for x in 0..40 {
                image.set_pixel(x, y, if x < 20 { [200, 30, 40, 255] } else { [10, 120, 220, 255] });
            }
        }
        image
    }

    fn credential(password: &str) -> AuthAnswer {
        AuthAnswer::Credential { user: "ada".into(), password: password.into() }
    }

    fn sign_in(app: &mut App, answers: Vec<AuthAnswer>) {
        with_state(|state| {
            state.challenges.clear();
            state.answers = answers.into();
        });
        let url = server_url("/staff");
        navigate(app, "the staff page", move |app, page| app.load_url(page, &url));
    }

    fn check_failures(expected: &[u32]) {
        let failures: Vec<u32> = with_state(|state| state.challenges.iter().map(|challenge| challenge.failures).collect());
        check(failures == expected, &format!("earlier failures {failures:?}"));
    }

    fn paper() -> PrintOptions {
        PrintOptions { paper_width: 842.0, paper_height: 595.0, landscape: true, margins: [0.0; 4], background: true }
    }

    fn media_box(pdf: &[u8]) -> Option<Vec<f64>> {
        let text = String::from_utf8_lossy(pdf);
        let (_, rest) = text.split_once("/MediaBox")?;
        let (_, rest) = rest.split_once('[')?;
        let (numbers, _) = rest.split_once(']')?;
        numbers.split_whitespace().map(|number| number.parse().ok()).collect()
    }

    fn download(app: &mut App, path: &str) {
        with_state(|state| state.downloads.clear());
        check(app.start_download(page(), &server_url(path)), "download accepted");
        wait_until(app, "the started download", |_| with_state(|state| !state.downloads.is_empty()));
    }

    fn finished_download() -> (Option<PathBuf>, Option<String>) {
        with_state(|state| state.downloads.first().cloned()).unwrap_or_else(|| fail("no finished download"))
    }

    fn downloaded_text() -> String {
        let (path, error) = finished_download();
        let path = path.unwrap_or_else(|| fail(&format!("the download failed: {error:?}")));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| fail(&format!("read download: {error}")));
        let _ = std::fs::remove_file(&path);
        text
    }

    fn handle(app: &mut App, event: Event) {
        match event {
            Event::Ready => setup(app),
            Event::LoadFinished { webview, .. } | Event::LoadFailed { webview, .. } => {
                println!("event: {event:?}");
                if matches!(event, Event::LoadFailed { .. }) {
                    fail("a page the server answered counts as a failed load");
                }
                with_state(|state| *state.settled.entry(webview).or_default() += 1);
            }
            Event::Page(PageEvent::HttpAuth(challenge)) => {
                println!("event: sign-in {}", challenge.failures);
                let answer = with_state(|state| state.answers.pop_front()).unwrap_or_else(|| fail("an unexpected sign-in challenge"));
                let id = challenge.id;
                with_state(|state| state.challenges.push(challenge));
                app.answer_http_auth(id, answer);
            }
            Event::DownloadFinished { path, error, .. } => with_state(|state| state.downloads.push((path, error))),
            Event::WebProcessTerminated { .. } => fail("web content process terminated"),
            _ => {}
        }
    }

    fn setup(app: &mut App) {
        let host = app.create_host(HOST_SIZE.0, HOST_SIZE.1);
        let page = app.create_webview(WebViewOptions {
            parent: Parent::Host(host),
            frame: Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1),
            store: Store::Ephemeral(1),
            content: Content::Url(server_url("/page")),
            user_scripts: Vec::new(),
            transparent: false,
            agent: true,
            user_agent: None,
            session: None,
            https_upgrade: false,
        });
        with_state(|state| {
            state.host = Some(host);
            state.page = Some(page);
        });
        queue_image_steps();
        queue_hidden_steps();
        queue_load_steps();
        queue_sign_in_steps();
        queue_file_steps();
        queue_download_steps();
        next(app);
    }

    fn queue_image_steps() {
        step("PNG images round trip pixel for pixel", |app| {
            let image = sample_image();
            let png = app.encode_image(&image, ImageFormat::Png, 1.0).unwrap_or_else(|error| fail(&error));
            check(png.starts_with(b"\x89PNG"), "PNG magic");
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

    fn queue_hidden_steps() {
        step("the page loads", |app| {
            let page = page();
            poll(app, "the first load", Instant::now() + COLD_START_LIMIT, move |_| settled(page) > 0);
        });
        step("nothing opens while hidden", |app| {
            let chosen = Rc::new(RefCell::new(None));
            let answer = Rc::clone(&chosen);
            let files = Pick::Files { multiple: true, types: Vec::new() };
            app.pick(None, files, Box::new(move |_, paths| *answer.borrow_mut() = Some(paths)));
            check(app.show_inspector(page(), false) == Err("the inspector needs a visible window".into()), "inspector refused");
            let note = scratch("note.txt");
            std::fs::write(&note, "note").unwrap_or_else(|error| fail(&format!("note: {error}")));
            check(!app.open_path(&note), "no other app is started");
            let _ = std::fs::remove_file(&note);
            app.print(
                page(),
                None,
                Box::new(move |app, result| {
                    check(chosen.take() == Some(Err("choosing files needs a visible window".into())), "no files are chosen");
                    check(result == Err("printing needs a visible window".into()), &format!("print {result:?}"));
                    next(app);
                }),
            );
        });
        step("missing files and programs never open", |app| {
            set_hidden(false);
            let program = scratch("tool.cmd");
            std::fs::write(&program, "exit /b 0").unwrap_or_else(|error| fail(&format!("program: {error}")));
            check(!app.open_path(&program), "a program is refused");
            check(!app.open_path(&scratch("missing.txt")), "a missing file is refused");
            check(!app.open_path(Path::new("cmd.exe")), "a bare command is refused");
            let _ = std::fs::remove_file(&program);
            set_hidden(true);
            next(app);
        });
        step("the page's process reports memory", |app| {
            check(app.page_usage(WebViewId(9999)).is_none(), "unknown pages have no process");
            wait_until(app, "page usage", |app| app.page_usage(page()).is_some_and(|usage| usage.memory_bytes > 1_000_000));
        });
    }

    fn queue_load_steps() {
        step("request headers reach the server", |app| {
            let headers = [("X-Trace".to_string(), "t-42".to_string()), ("Referer".to_string(), "http://ref.test/start".to_string())];
            check(!app.load_with_headers(page(), "no scheme", &headers), "an address without a scheme is refused");
            let url = server_url("/echo");
            navigate(app, "the echo page", move |app, page| check(app.load_with_headers(page, &url, &headers), "load accepted"));
        });
        step("the server saw both headers", |app| {
            let js = "const text = document.body.innerText; return [text.includes('x-trace: t-42'), text.includes('referer: http://ref.test/')];";
            expect_eval(app, World::Page, js, "[true,true]", "echoed headers");
        });
        step("a hard reload skips the cache", |app| navigate(app, "the hard reload", |app, page| app.hard_reload(page)));
        step("the hard reload asked for a fresh copy", |app| {
            expect_eval(app, World::Page, "return document.body.innerText.includes('cache-control: no-cache');", "true", "no-cache header");
        });
        step("scripts added to a live page wait for the next document", |app| {
            for (source, world) in [("window.late = 'page';", World::Page), ("window.lateAgent = 'agent';", World::Agent)] {
                let script = UserScript { source: source.into(), world, all_frames: false };
                check(app.add_user_script(page(), &script), "script added");
                check(!app.add_user_script(WebViewId(9999), &script), "unknown pages take no script");
            }
            expect_eval(app, World::Page, "return typeof window.late;", "undefined", "before the reload");
        });
        step("reload with the added scripts", |app| navigate(app, "the reload", |app, page| app.reload(page)));
        step("the added page script runs in the page world", |app| {
            expect_eval(app, World::Page, "return [window.late, typeof window.lateAgent];", "[\"page\",\"undefined\"]", "page world");
        });
        step("the added agent script runs in the agent world", |app| {
            expect_eval(app, World::Agent, "return [typeof window.late, window.lateAgent];", "[\"undefined\",\"agent\"]", "agent world");
        });
    }

    fn queue_sign_in_steps() {
        step("a refused sign-in shows the server's page", |app| sign_in(app, vec![AuthAnswer::Default]));
        step("the challenge names the site", |app| {
            let origin = server_url("");
            let challenge = with_state(|state| state.challenges.first().cloned()).unwrap_or_else(|| fail("no challenge"));
            check(challenge.webview == page(), "challenge web view");
            check(challenge.origin() == origin, &format!("challenge origin {}", challenge.origin()));
            check(challenge.realm == "Staff" && challenge.method == "basic", &format!("{challenge:?}"));
            check_failures(&[0]);
            expect_eval(app, World::Page, "return document.title;", "Locked", "page without a credential");
        });
        step("a wrong password is reported and can be cancelled", |app| sign_in(app, vec![credential("wrong"), AuthAnswer::Cancel]));
        step("cancelling keeps the server's page", |app| {
            check_failures(&[0, 1]);
            expect_eval(app, World::Page, "return document.title;", "Locked", "page after cancelling");
        });
        step("the right password signs in", |app| sign_in(app, vec![credential("correct")]));
        step("the signed-in page is shown", |app| {
            check_failures(&[0]);
            expect_eval(app, World::Page, "return document.title;", "Staff", "page after signing in");
        });
    }

    fn queue_file_steps() {
        step("an address the server does not know loads", |app| {
            let url = server_url("/missing");
            navigate(app, "the missing page", move |app, page| app.load_url(page, &url));
        });
        step("the server's own error page is shown", |app| {
            expect_eval(app, World::Page, "return document.title;", "Missing", "the error page");
        });
        step("back to the plain page", |app| {
            let url = server_url("/page");
            navigate(app, "the plain page", move |app, page| app.load_url(page, &url));
        });
        step("a web archive holds the page as MHTML", |app| {
            app.web_archive(
                page(),
                Box::new(|app, result| {
                    let bytes = result.unwrap_or_else(|error| fail(&format!("web archive: {error}")));
                    let text = String::from_utf8_lossy(&bytes).replace("=\r\n", "");
                    check(text.contains("Content-Type: multipart/related"), "MHTML header");
                    check(text.contains("Hello orbweave"), "MHTML body");
                    next(app);
                }),
            );
        });
        step("printing to PDF follows the paper size", |app| {
            let path = scratch("paper.pdf");
            app.print_to_pdf(
                page(),
                paper(),
                &path.clone(),
                Box::new(move |app, result| {
                    check(result.is_ok(), &format!("print to PDF {result:?}"));
                    let bytes = std::fs::read(&path).unwrap_or_else(|error| fail(&format!("read PDF: {error}")));
                    let _ = std::fs::remove_file(&path);
                    check(bytes.starts_with(b"%PDF"), "PDF magic");
                    let size = media_box(&bytes).unwrap_or_default();
                    let fits = size.len() == 4 && (size[2] - 842.0).abs() <= 1.0 && (size[3] - 595.0).abs() <= 1.0;
                    check(fits, &format!("PDF paper size {size:?}"));
                    next(app);
                }),
            );
        });
        step("printing to PDF reports a folder it cannot write to", |app| {
            app.print_to_pdf(
                page(),
                paper(),
                &scratch("missing").join("paper.pdf"),
                Box::new(|app, result| {
                    check(result.is_err(), &format!("print to a missing folder {result:?}"));
                    next(app);
                }),
            );
        });
    }

    fn queue_download_steps() {
        step("a download starts from its address", |app| {
            check(!app.start_download(page(), "no scheme"), "an address without a scheme is refused");
            download(app, "/report.txt");
        });
        step("the started download has the served bytes", |app| {
            check(downloaded_text() == ATTACHMENT_BODY, "download body");
            next(app);
        });
        step("a page is downloaded instead of shown", |app| download(app, "/page"));
        step("the downloaded page is a file and the tab stays put", |app| {
            check(downloaded_text().contains("Hello orbweave"), "downloaded page body");
            expect_eval(app, World::Page, "return document.title;", "Page", "the tab after the download");
        });
        step("a missing address is reported as a failed download", |app| download(app, "/missing"));
        step("the failed download gives a reason", |app| {
            let (path, error) = finished_download();
            check(path.is_none() && error.as_deref() == Some("the server answered 404"), &format!("{path:?} {error:?}"));
            app.destroy_webview(page());
            next(app);
        });
    }

    fn read_request(stream: &mut TcpStream) -> String {
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        String::from_utf8_lossy(&request).into_owned()
    }

    fn respond(request: &str) -> String {
        let path = request.split_whitespace().nth(1).unwrap_or_default();
        let html = "Content-Type: text/html";
        let (status, headers, body) = match path {
            "/page" => ("200 OK", html, "<!doctype html><title>Page</title><p>Hello orbweave</p>".to_string()),
            "/echo" => ("200 OK", html, format!("<title>Echo</title><pre>{}</pre>", request.to_ascii_lowercase())),
            "/staff" if request.contains(&format!("Basic {STAFF_TOKEN}")) => ("200 OK", html, "<title>Staff</title>".to_string()),
            "/staff" => (
                "401 Unauthorized",
                "WWW-Authenticate: Basic realm=\"Staff\"\r\nContent-Type: text/html",
                "<title>Locked</title><p>Sign in to see this page.</p>".to_string(),
            ),
            "/report.txt" => (
                "200 OK",
                "Content-Type: text/plain\r\nContent-Disposition: attachment; filename=\"orbweave-page-check.txt\"",
                ATTACHMENT_BODY.to_string(),
            ),
            _ => ("404 Not Found", html, "<title>Missing</title>".to_string()),
        };
        format!("HTTP/1.1 {status}\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn serve() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|error| fail(&format!("bind: {error}")));
        let port = listener.local_addr().map(|address| address.port()).unwrap_or_else(|error| fail(&format!("port: {error}")));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let request = read_request(&mut stream);
                    let _ = stream.write_all(respond(&request).as_bytes());
                });
            }
        });
        port
    }

    pub fn start() {
        unsafe { std::env::set_var("ORBWEAVE_DATA_DIR", scratch("data")) };
        set_hidden(true);
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        let port = serve();
        with_state(|state| state.port = port);
        set_chrome_resolver(Box::new(|_| None));
        run(handle);
    }
}
