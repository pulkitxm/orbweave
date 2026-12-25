#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    scenario::start();
}

#[cfg(target_os = "linux")]
mod scenario {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::time::{Duration, Instant};

    use orbweave_platform::{
        App, Content, Event, HostId, Parent, Rect, Store, WebViewId, WebViewOptions, WindowId, WindowOptions, World, run,
    };

    const HOST_SIZE: (f64, f64) = (640.0, 400.0);
    const WATCHDOG: Duration = Duration::from_secs(180);
    const WAIT_LIMIT: Duration = Duration::from_secs(30);
    const POLL: Duration = Duration::from_millis(100);
    const PAGE: &str = "data:text/html,%3Ctitle%3EHidden%3C%2Ftitle%3E%3Cp%3Eagent%20host%20find%20target%3C%2Fp%3E";

    #[derive(Default)]
    struct State {
        window: Option<WindowId>,
        host: Option<HostId>,
        page: Option<WebViewId>,
        loads: usize,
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
        STATE.with_borrow(|state| state.page).unwrap_or_else(|| fail("page missing"))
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

    fn eventually(app: &mut App, world: World, js: &'static str, expected: &'static str, label: &'static str) {
        retry(app, world, js, expected, label, Instant::now());
    }

    fn retry(app: &mut App, world: World, js: &'static str, expected: &'static str, label: &'static str, started: Instant) {
        app.eval(
            page(),
            world,
            js,
            Box::new(move |app, result| match result {
                Ok(value) if value == expected => {
                    check(true, &format!("{label}: got {value}"));
                    next(app);
                }
                Ok(value) if started.elapsed() > WAIT_LIMIT => fail(&format!("{label}: got {value}")),
                Err(error) if started.elapsed() > WAIT_LIMIT => fail(&format!("{label}: {error}")),
                _ => later(app, POLL, move |app| retry(app, world, js, expected, label, started)),
            }),
        );
    }

    fn handle(app: &mut App, event: Event) {
        match event {
            Event::Ready => setup(app),
            Event::LoadFinished { .. } => STATE.with_borrow_mut(|state| state.loads += 1),
            Event::LoadFailed { url, error, .. } => fail(&format!("load failed for {url}: {error}")),
            Event::WebProcessTerminated { .. } => fail("web content process terminated"),
            _ => {}
        }
    }

    fn setup(app: &mut App) {
        let host = app.create_host(HOST_SIZE.0, HOST_SIZE.1);
        let page = app.create_webview(WebViewOptions {
            parent: Parent::Host(host),
            frame: Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1),
            store: Store::Ephemeral(9),
            content: Content::Url(PAGE.into()),
            user_scripts: Vec::new(),
            transparent: false,
            agent: true,
            user_agent: None,
            session: None,
            https_upgrade: false,
        });
        STATE.with_borrow_mut(|state| {
            state.host = Some(host);
            state.page = Some(page);
        });
        queue_steps();
        next(app);
    }

    fn open_window(app: &mut App, title: &str) -> WindowId {
        let window = app.create_window(WindowOptions { title: title.into(), frame: None, min_size: (400.0, 300.0) });
        STATE.with_borrow_mut(|state| state.window = Some(window));
        window
    }

    fn window() -> WindowId {
        STATE.with_borrow(|state| state.window).unwrap_or_else(|| fail("window missing"))
    }

    const FRAME_PROBE: &str = "return await Promise.race([new Promise((r) => requestAnimationFrame(() => r(\"frame\"))), new Promise((r) => setTimeout(() => r(\"no frame\"), 1000))]);";
    const TIMER_PROBE: &str = "const start = performance.now(); await new Promise((r) => { let n = 0; const tick = () => { n += 1; if (n < 20) setTimeout(tick, 10); else r(); }; tick(); }); return performance.now() - start < 3000 ? \"full rate\" : \"throttled\";";

    fn queue_steps() {
        step("page loads in a detached host", |app| wait_for_load(app, Instant::now()));
        step("detached host lays out at the host size", |app| {
            eventually(app, World::Page, "return [innerWidth, innerHeight];", "[640,400]", "detached viewport");
        });
        step("without a window the host page is hidden", |app| {
            eventually(app, World::Page, "return document.visibilityState;", "hidden", "detached visibility");
        });
        step("agent world runs timers in a detached host", |app| {
            eventually(app, World::Agent, "await new Promise((r) => setTimeout(r, 10)); return document.title;", "Hidden", "agent timer");
        });
        step("snapshot of a detached host view", |app| snapshot_check(app, HOST_SIZE));
        step("find in a detached host view", |app| {
            app.find(
                page(),
                "find target",
                false,
                Box::new(|app, result| {
                    check(result == Ok(true), &format!("find {result:?}"));
                    next(app);
                }),
            );
        });
        step("a window docks the host on its invisible stage", |app| {
            open_window(app, "orbweave hidden host test");
            eventually(app, World::Page, "return document.visibilityState;", "visible", "docked visibility");
        });
        step("docked host keeps the host size", |app| {
            eventually(app, World::Page, "return [innerWidth, innerHeight];", "[640,400]", "docked viewport");
        });
        step("animation frames run in the docked host", |app| {
            eventually(app, World::Page, FRAME_PROBE, "frame", "docked animation frame");
        });
        step("page timers run at full rate in the docked host", |app| {
            eventually(app, World::Page, TIMER_PROBE, "full rate", "docked timers");
        });
        step("snapshot of a docked host view", |app| snapshot_check(app, HOST_SIZE));
        step("agent pages cannot take the user's window fullscreen", |app| {
            let before = app.window_size(window());
            app.eval(
                page(),
                World::Page,
                "document.documentElement.requestFullscreen().catch(() => {}); await new Promise((r) => setTimeout(r, 500)); const size = [innerWidth, innerHeight]; document.exitFullscreen().catch(() => {}); return JSON.stringify(size);",
                Box::new(move |app, result| {
                    check(result.as_deref() == Ok("[640,400]"), &format!("hosted fullscreen stays in the host {result:?}"));
                    let after = app.window_size(window());
                    check(after == before, &format!("window size {before:?} then {after:?}"));
                    next(app);
                }),
            );
        });
        step("set_frame resizes a docked view", |app| {
            app.set_frame(page(), Rect::new(0.0, 0.0, 500.0, 300.0));
            eventually(app, World::Page, "return [innerWidth, innerHeight];", "[500,300]", "resized viewport");
        });
        step("moving into the window keeps the page visible", |app| {
            app.reparent(page(), Parent::Window(window()));
            eventually(app, World::Page, "return [document.visibilityState, innerWidth];", "[\"visible\",500]", "visible in window");
        });
        step("moving back keeps it rendering on the stage", |app| {
            let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
            app.reparent(page(), Parent::Host(host));
            eventually(app, World::Page, "return [document.visibilityState, innerWidth];", "[\"visible\",500]", "visible after return");
        });
        step("closing the window detaches the host and keeps the page", |app| {
            app.close_window(window());
            eventually(app, World::Page, "return [document.visibilityState, document.title];", "[\"hidden\",\"Hidden\"]", "detached again");
        });
        step("a new window docks the host again", |app| {
            open_window(app, "orbweave second window");
            eventually(app, World::Page, "return [document.visibilityState, innerWidth];", "[\"visible\",500]", "docked again");
        });
        step("animation frames run after docking again", |app| {
            eventually(app, World::Page, FRAME_PROBE, "frame", "animation frame after docking again");
        });
        step("destroying the hosted view", |app| {
            let page = page();
            app.destroy_webview(page);
            check(app.url(page).is_none(), "hosted view is gone");
            app.close_window(window());
            next(app);
        });
    }

    fn snapshot_check(app: &mut App, size: (f64, f64)) {
        app.snapshot(
            page(),
            None,
            Box::new(move |app, result| {
                let image = result.unwrap_or_else(|error| fail(&format!("snapshot: {error}")));
                let scale = f64::from(image.width) / size.0;
                check(scale >= 1.0 && f64::from(image.height) == size.1 * scale, &format!("snapshot {}x{}", image.width, image.height));
                check(image.png.starts_with(b"\x89PNG"), "PNG data");
                next(app);
            }),
        );
    }

    fn wait_for_load(app: &mut App, started: Instant) {
        if STATE.with_borrow(|state| state.loads) > 0 {
            check(true, "hidden page loaded");
            next(app);
        } else if started.elapsed() > WAIT_LIMIT {
            fail("timed out waiting for the hidden page");
        } else {
            later(app, POLL, move |app| wait_for_load(app, started));
        }
    }

    pub fn start() {
        unsafe { std::env::remove_var("ORBWEAVE_HEADLESS") };
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        run(handle);
    }
}
