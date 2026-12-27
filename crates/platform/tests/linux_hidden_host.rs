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
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, VecDeque};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use std::path::PathBuf;
    use std::rc::Rc;

    static HELD_US: AtomicU64 = AtomicU64::new(0);

    use super::gtk;
    use orbweave_platform::slices::env::{Overlay, RecorderOptions, VideoFormat};
    use orbweave_platform::{
        App, Content, Event, FileType, HostId, Parent, Pick, Rect, Store, WebViewId, WebViewOptions, WindowId, WindowOptions, World,
        find_video_encoder, run, set_hidden, watch_main_loop,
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
                let _ = std::fs::remove_dir_all(scratch(""));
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
            Event::LoadFailed { url, .. } if url == NO_ADDRESS => {}
            Event::LoadFailed { url, error, .. } => fail(&format!("load failed for {url}: {error}")),
            Event::WebProcessTerminated { .. } => fail("web content process terminated"),
            _ => {}
        }
    }

    fn hosted(host: HostId, url: &str) -> WebViewOptions {
        WebViewOptions {
            parent: Parent::Host(host),
            frame: Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1),
            store: Store::Ephemeral(9),
            content: Content::Url(url.into()),
            user_scripts: Vec::new(),
            transparent: false,
            agent: true,
            user_agent: None,
            session: None,
            https_upgrade: false,
        }
    }

    fn setup(app: &mut App) {
        watch_main_loop(|held| _ = HELD_US.fetch_max(held.as_micros() as u64, Ordering::SeqCst));
        let host = app.create_host(HOST_SIZE.0, HOST_SIZE.1);
        let page = app.create_webview(hosted(host, PAGE));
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
    const COMPOSITED_PROBE: &str = "const box = document.body.appendChild(document.createElement(\"canvas\")); const gl = box.getContext(\"webgl\"); box.style.willChange = \"transform\"; const start = performance.now(); for (let n = 0; n < 40; n += 1) { await new Promise((r) => requestAnimationFrame(r)); gl?.clearColor(n / 40, 0, 0, 1); gl?.clear(gl.COLOR_BUFFER_BIT); box.style.transform = `translate3d(${n}px, 0, 0)`; } box.remove(); return performance.now() - start < 4000 ? \"full rate\" : \"held back\";";
    const SLOW_ANSWER: Duration = Duration::from_millis(1500);
    const NO_ADDRESS: &str = "";
    const REDRAW: Duration = Duration::from_millis(5);
    const LONGEST_HOLD: Duration = Duration::from_millis(200);

    fn redraw_while(app: &mut App, starting: Rc<Cell<bool>>) {
        gtk::redraw_windows();
        if starting.get() {
            later(app, REDRAW, move |app| redraw_while(app, starting));
        }
    }

    fn start_slow_page(app: &mut App) {
        let host = STATE.with_borrow(|state| state.host).unwrap_or_else(|| fail("host missing"));
        let loads = STATE.with_borrow(|state| state.loads);
        let starting = Rc::new(Cell::new(true));
        redraw_while(app, Rc::clone(&starting));
        let page = app.create_webview(hosted(host, NO_ADDRESS));
        later(app, POLL, move |app| {
            HELD_US.store(0, Ordering::SeqCst);
            app.load_url(page, &slow_address());
        });
        let loaded = move || STATE.with_borrow(|state| state.loads) > loads;
        wait_then(app, "a page from a slow server", loaded, move |app| {
            starting.set(false);
            let held = Duration::from_micros(HELD_US.load(Ordering::SeqCst));
            check(held < LONGEST_HOLD, &format!("the main loop was held for {held:?} by a page nobody sees"));
            app.destroy_webview(page);
            next(app);
        });
    }

    fn slow_address() -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap_or_else(|error| fail(&format!("slow server: {error}")));
        let address = listener.local_addr().unwrap_or_else(|error| fail(&format!("slow server address: {error}")));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                std::thread::sleep(SLOW_ANSWER);
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 11\r\nConnection: close\r\n\r\n<p>slow</p>");
            }
        });
        format!("http://{address}/")
    }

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
        step("recording a detached host view", |app| {
            app.env_video_format(
                VideoFormat::Mp4,
                Box::new(|app, format| {
                    let format = format.unwrap_or_else(|error| fail(&format!("video format: {error}")));
                    check(format != VideoFormat::Gif, &format!("a real video format: {format:?}"));
                    let path = std::env::temp_dir().join(format!("orbweave-hidden-host-{}.video", std::process::id()));
                    let options = RecorderOptions { path, format, width: 640, height: 400, fps: 10 };
                    let id = app.env_record_start(options.clone()).unwrap_or_else(|error| fail(&format!("record start: {error}")));
                    record_frame(app, id, 0, options);
                }),
            );
        });
        step("JPEG of a detached host view", |app| {
            app.env_jpeg(
                page(),
                320,
                0.6,
                Box::new(|app, result| {
                    let jpeg = result.unwrap_or_else(|error| fail(&format!("jpeg: {error}")));
                    check(jpeg.starts_with(&[0xff, 0xd8, 0xff]), "JPEG data");
                    next(app);
                }),
            );
        });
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
        step("a composited page draws at full rate in the docked host", |app| {
            eventually(app, World::Page, COMPOSITED_PROBE, "full rate", "docked composited frames");
        });
        step("a page that starts in the docked host does not hold the main loop", start_slow_page);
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
        queue_visible_steps();
        step("destroying the hosted view", |app| {
            open_print_dialog(app, |app| {
                let page = page();
                app.destroy_webview(page);
                check(app.url(page).is_none(), "hosted view is gone");
                wait_then(app, "its print dialog to close", || gtk::windows(PRINT_DIALOG).is_empty(), next);
            });
        });
        step("quitting does not wait for an open dialog", |app| {
            app.pick(Some(window()), files(false), Box::new(|_, _| {}));
            wait_then(app, "the last file dialog", || !gtk::windows(FILE_DIALOG).is_empty(), next);
        });
    }

    const FILE_DIALOG: &str = "GtkFileChooserDialog";
    const PRINT_DIALOG: &str = "GtkPrintUnixDialog";
    const RESPONSE_ACCEPT: i32 = -3;
    const RESPONSE_OK: i32 = -5;
    const RESPONSE_CANCEL: i32 = -6;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-visible-check-{}", std::process::id())).join(name)
    }

    fn wait_then(app: &mut App, label: &'static str, ready: impl Fn() -> bool + 'static, then: impl FnOnce(&mut App) + 'static) {
        attempt(app, label, Instant::now(), ready, then);
    }

    fn attempt(
        app: &mut App,
        label: &'static str,
        started: Instant,
        ready: impl Fn() -> bool + 'static,
        then: impl FnOnce(&mut App) + 'static,
    ) {
        if ready() {
            check(true, label);
            then(app);
        } else if started.elapsed() > WAIT_LIMIT {
            fail(&format!("timed out waiting for {label}"));
        } else {
            later(app, POLL, move |app| attempt(app, label, started, ready, then));
        }
    }

    fn files(multiple: bool) -> Pick {
        Pick::Files { multiple, types: vec![FileType { name: "Text files".into(), extensions: vec!["txt".into()] }] }
    }

    fn choose_folder(app: &mut App) {
        let wanted = scratch("picked");
        std::fs::create_dir_all(&wanted).unwrap_or_else(|error| fail(&format!("picked folder: {error}")));
        let chosen = Rc::new(RefCell::new(None));
        let answer = Rc::clone(&chosen);
        let pick = Pick::Folder { start: Some(wanted.join("gone")) };
        app.pick(Some(window()), pick, Box::new(move |_, paths| *answer.borrow_mut() = Some(paths)));
        let open = || !gtk::windows(FILE_DIALOG).is_empty();
        wait_then(app, "the folder dialog", open, move |app| {
            let dialog = gtk::windows(FILE_DIALOG)[0];
            let settled = Rc::clone(&chosen);
            let expected = wanted.clone();
            let asked = Cell::new(None);
            let answered = move || {
                let open = settled.borrow().is_none() && gtk::windows(FILE_DIALOG).contains(&dialog) && gtk::shows_folder(dialog);
                if open && gtk::selects(dialog, &expected, &asked) {
                    gtk::respond(dialog, RESPONSE_ACCEPT);
                }
                settled.borrow().is_some()
            };
            wait_then(app, "the chosen folder", answered, move |app| {
                let paths = chosen.borrow_mut().take();
                check(paths == Some(Ok(vec![wanted])), &format!("chosen {paths:?}"));
                next(app);
            });
        });
    }

    fn choose(app: &mut App, multiple: bool, pick: Option<PathBuf>) {
        let expected: Vec<PathBuf> = pick.iter().cloned().collect();
        let chosen = Rc::new(RefCell::new(None));
        let answer = Rc::clone(&chosen);
        app.pick(Some(window()), files(multiple), Box::new(move |_, paths| *answer.borrow_mut() = paths.ok()));
        wait_then(
            app,
            "the file dialog",
            || !gtk::windows(FILE_DIALOG).is_empty(),
            move |app| {
                let dialog = gtk::windows(FILE_DIALOG)[0];
                let response = if pick.is_some() { RESPONSE_ACCEPT } else { RESPONSE_CANCEL };
                let settled = Rc::clone(&chosen);
                let asked = Cell::new(None);
                let answered = move || {
                    let open = settled.borrow().is_none() && gtk::windows(FILE_DIALOG).contains(&dialog) && gtk::shows_folder(dialog);
                    if open && pick.as_ref().is_none_or(|path| gtk::selects(dialog, path, &asked)) {
                        gtk::respond(dialog, response);
                    }
                    settled.borrow().is_some()
                };
                wait_then(app, "the chosen files", answered, move |app| {
                    let paths = chosen.borrow_mut().take().unwrap_or_default();
                    check(paths == expected, &format!("chosen {paths:?}"));
                    next(app);
                });
            },
        );
    }

    const EARLY_CLOSES: [u64; 8] = [0, 2, 4, 8, 12, 20, 35, 60];

    fn close_while_reading(app: &mut App) {
        let home = std::env::home_dir().unwrap_or_else(|| fail("home missing"));
        let deep = scratch("a/b/c/d/e/f/g/h/i/j/k/l");
        std::fs::create_dir_all(&deep).unwrap_or_else(|error| fail(&format!("deep folder: {error}")));
        unsafe { std::env::set_var("HOME", &deep) };
        close_early(app, EARLY_CLOSES.to_vec(), home);
    }

    fn close_early(app: &mut App, mut delays: Vec<u64>, home: PathBuf) {
        let Some(delay) = delays.pop() else {
            unsafe { std::env::set_var("HOME", home) };
            return later(app, Duration::from_secs(3), next);
        };
        let answered = Rc::new(RefCell::new(None));
        let answer = Rc::clone(&answered);
        app.pick(Some(window()), files(delay % 4 == 0), Box::new(move |_, paths| *answer.borrow_mut() = paths.ok()));
        later(app, Duration::from_millis(delay), move |app| {
            gtk::windows(FILE_DIALOG).into_iter().for_each(|dialog| gtk::respond(dialog, RESPONSE_CANCEL));
            wait_then(
                app,
                "a dialog closed while it reads its folder",
                move || answered.borrow().as_ref().is_some_and(Vec::is_empty),
                move |app| close_early(app, delays, home),
            );
        });
    }

    fn open_print_dialog(app: &mut App, then: impl FnOnce(&mut App) + 'static) {
        app.print(
            page(),
            Some(window()),
            Box::new(|app, result| {
                check(result.is_ok(), &format!("print {result:?}"));
                wait_then(app, "the print dialog", || !gtk::windows(PRINT_DIALOG).is_empty(), then);
            }),
        );
    }

    fn page_prints(app: &mut App, then: impl FnOnce(&mut App) + 'static) {
        app.eval(page(), World::Page, "setTimeout(() => print()); return 1;", Box::new(|_, _| {}));
        let open = || gtk::windows(PRINT_DIALOG).len() == 1;
        wait_then(app, "the page's print dialog", open, |app| later(app, Duration::ZERO, then));
    }

    fn queue_visible_steps() {
        step("files open in their default app", |app| {
            let note = scratch("note.txt");
            std::fs::write(&note, "opened by the default app").unwrap_or_else(|error| fail(&format!("note: {error}")));
            check(app.open_path(&note), "the note opened");
            check(!app.open_path(&scratch("missing.txt")), "a missing file does not open");
            let opened = || std::fs::read_to_string(scratch("opened.txt")).is_ok_and(|text| text == "opened by the default app");
            wait_then(app, "the default app to receive the note", opened, next);
        });
        step("one file can be chosen", |app| choose(app, false, Some(scratch("note.txt"))));
        step("several files can be chosen", |app| choose(app, true, Some(scratch("note.txt"))));
        step("a folder can be chosen", choose_folder);
        step("a cancelled file dialog chooses nothing", |app| choose(app, false, None));
        step("a file dialog can close while it still reads its folder", close_while_reading);
        step("a cancelled print dialog prints nothing", |app| {
            open_print_dialog(app, |app| {
                gtk::respond(gtk::windows(PRINT_DIALOG)[0], RESPONSE_CANCEL);
                wait_then(app, "the print dialog to close", || gtk::windows(PRINT_DIALOG).is_empty(), next);
            });
        });
        step("an accepted print dialog prints with its settings", |app| {
            open_print_dialog(app, |app| {
                let dialog = gtk::windows(PRINT_DIALOG)[0];
                gtk::print_to_file(dialog, &scratch("dialog.pdf"));
                wait_then(
                    app,
                    "a printer",
                    move || gtk::has_printer(dialog),
                    move |app| {
                        gtk::respond(dialog, RESPONSE_OK);
                        let printed = || std::fs::read(scratch("dialog.pdf")).is_ok_and(|bytes| bytes.ends_with(b"%%EOF\n"));
                        wait_then(app, "the printed file", printed, next);
                    },
                );
            });
        });
        step("the inspector opens for a page in the window", |app| {
            app.reparent(page(), Parent::Window(window()));
            let before = gtk::toplevel_count();
            check(app.show_inspector(page(), true).is_ok(), "inspector accepted");
            wait_then(app, "the inspector window", move || gtk::toplevel_count() > before, next);
        });
        step("print requests share one dialog", |app| {
            open_print_dialog(app, |app| {
                open_print_dialog(app, |app| {
                    check(gtk::windows(PRINT_DIALOG).len() == 1, "one print dialog");
                    gtk::close(gtk::windows(PRINT_DIALOG)[0]);
                    wait_then(app, "the shared dialog to close", || gtk::windows(PRINT_DIALOG).is_empty(), next);
                });
            });
        });
        step("a page prints through a dialog that can be closed", |app| {
            page_prints(app, |app| {
                gtk::close(gtk::windows(PRINT_DIALOG)[0]);
                wait_then(app, "the page's print dialog to close", || gtk::windows(PRINT_DIALOG).is_empty(), next);
            });
        });
        step("navigating closes the page's print dialog", |app| {
            open_print_dialog(app, |app| {
                app.load_url(page(), PAGE);
                wait_then(app, "the old page's print dialog to close", || gtk::windows(PRINT_DIALOG).is_empty(), next);
            });
        });
        step("a window closes its dialogs", |app| {
            let extra = app.create_window(WindowOptions { title: "extra".into(), frame: None, min_size: (400.0, 300.0) });
            let answers = Rc::new(RefCell::new(Vec::new()));
            for multiple in [false, true] {
                let chosen = Rc::clone(&answers);
                app.pick(Some(extra), files(multiple), Box::new(move |_, paths| chosen.borrow_mut().push(paths == Ok(Vec::new()))));
            }
            let saved = Rc::clone(&answers);
            let save = Pick::Save { suggested: scratch("report.txt"), types: Vec::new() };
            app.pick(Some(extra), save, Box::new(move |_, paths| saved.borrow_mut().push(paths == Ok(Vec::new()))));
            app.print(page(), Some(extra), Box::new(|_, result| check(result.is_ok(), "print in the extra window")));
            let open = || gtk::windows(FILE_DIALOG).len() == 3 && gtk::windows(PRINT_DIALOG).len() == 1;
            wait_then(app, "four dialogs", open, move |app| {
                app.close_window(extra);
                let closed = move || {
                    let gone = gtk::windows(FILE_DIALOG).is_empty() && gtk::windows(PRINT_DIALOG).is_empty();
                    gone && *answers.borrow() == [true, true, true]
                };
                wait_then(app, "every dialog to close unanswered", closed, next);
            });
        });
        step("the hidden app opens no dialog", |app| {
            set_hidden(true);
            app.eval(page(), World::Page, "window.print(); return 1;", Box::new(|_, _| {}));
            app.pick(
                Some(window()),
                files(false),
                Box::new(|_, paths| check(paths == Err("choosing files needs a visible window".into()), "no files while hidden")),
            );
            check(app.show_inspector(page(), false).is_err(), "no inspector while hidden");
            check(!app.open_path(&scratch("note.txt")), "no app started while hidden");
            app.print(
                page(),
                Some(window()),
                Box::new(|app, result| {
                    check(result == Err("printing needs a visible window".into()), &format!("hidden print {result:?}"));
                    later(app, Duration::from_millis(700), |app| {
                        check(gtk::windows(FILE_DIALOG).is_empty() && gtk::windows(PRINT_DIALOG).is_empty(), "no dialog while hidden");
                        set_hidden(false);
                        next(app);
                    });
                }),
            );
        });
    }

    fn install_default_app() {
        let folder = scratch("applications");
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Orbweave check\nExec=cp %f {}\nMimeType=text/plain;\n",
            scratch("opened.txt").display()
        );
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(folder.join("orbweave-check.desktop"), entry))
            .and_then(|()| std::fs::write(folder.join("mimeapps.list"), "[Default Applications]\ntext/plain=orbweave-check.desktop\n"));
        written.unwrap_or_else(|error| fail(&format!("default app: {error}")));
        unsafe { std::env::set_var("XDG_DATA_HOME", scratch("")) };
    }

    const RECORDED_FRAMES: u64 = 5;

    fn record_frame(app: &mut App, id: u32, frame: u64, options: RecorderOptions) {
        let repeated = frame == RECORDED_FRAMES;
        let cursor = Some((20.0 * frame.min(RECORDED_FRAMES - 1) as f64, 50.0));
        let overlay = Overlay { viewport: HOST_SIZE, cursor, ..Overlay::default() };
        app.env_record_frame(
            id,
            page(),
            overlay,
            frame * 100,
            true,
            Box::new(move |app, result| {
                if !repeated && result == Ok(false) {
                    return later(app, POLL, move |app| record_frame(app, id, frame, options));
                }
                check(result == Ok(!repeated), &format!("recorded frame {frame}: {result:?}"));
                if repeated { record_finish(app, id, options) } else { record_frame(app, id, frame + 1, options) }
            }),
        );
    }

    fn record_finish(app: &mut App, id: u32, options: RecorderOptions) {
        let poster = options.path.with_extension("jpg");
        app.env_record_finish(
            id,
            Some(poster.clone()),
            Box::new(move |app, result| {
                let summary = result.unwrap_or_else(|error| fail(&format!("record finish: {error}")));
                let video = std::fs::read(&options.path).unwrap_or_default();
                let _ = std::fs::remove_file(&options.path);
                let _ = std::fs::remove_file(&poster);
                check(summary.frames == RECORDED_FRAMES, &format!("{} frames recorded", summary.frames));
                check(summary.bytes == video.len() as u64 && summary.bytes > 0, &format!("{} bytes recorded", summary.bytes));
                check(summary.poster == Some(poster), "poster written");
                let webm = video.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]);
                check(webm == (options.format == VideoFormat::Webm), "the container matches the reported format");
                next(app);
            }),
        );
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
        if find_video_encoder(&std::env::args().skip(1).collect::<Vec<_>>()) {
            return;
        }
        unsafe { std::env::remove_var("ORBWEAVE_HEADLESS") };
        unsafe { std::env::set_var("GDK_DEBUG", "no-portals") };
        super::gtk_log::fail_on_criticals();
        install_default_app();
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        run(handle);
    }
}

#[cfg(target_os = "linux")]
mod gtk {
    use std::cell::Cell;
    use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
    use std::path::Path;
    use std::time::{Duration, Instant};

    type Ptr = *mut c_void;

    #[cfg_attr(target_env = "gnu", link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
        fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
    }

    const RTLD_NOW: c_int = 2;
    const TIME_TO_SELECT: Duration = Duration::from_secs(3);

    macro_rules! gtk {
        ($name:ident($($arg:expr => $kind:ty),*) -> $ret:ty) => {{
            let name = CString::new(stringify!($name)).expect("symbol name");
            let found = unsafe { dlsym(dlopen(c"libgtk-4.so.1".as_ptr(), RTLD_NOW), name.as_ptr()) };
            assert!(!found.is_null(), "GTK has no symbol {name:?}");
            unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn($($kind),*) -> $ret>(found)($($arg),*) }
        }};
    }

    fn is(widget: Ptr, kind: &str) -> bool {
        let name = gtk!(g_type_name_from_instance(widget => Ptr) -> *const c_char);
        unsafe { CStr::from_ptr(name) }.to_bytes() == kind.as_bytes()
    }

    fn toplevels() -> Vec<Ptr> {
        let list = gtk!(gtk_window_get_toplevels() -> Ptr);
        let count = gtk!(g_list_model_get_n_items(list => Ptr) -> c_uint);
        (0..count)
            .map(|index| {
                let window = gtk!(g_list_model_get_item(list => Ptr, index => c_uint) -> Ptr);
                gtk!(g_object_unref(window => Ptr) -> ());
                window
            })
            .collect()
    }

    fn find(widget: Ptr, kind: &str) -> Option<Ptr> {
        if is(widget, kind) {
            return Some(widget);
        }
        let mut child = gtk!(gtk_widget_get_first_child(widget => Ptr) -> Ptr);
        while !child.is_null() {
            if let Some(found) = find(child, kind) {
                return Some(found);
            }
            child = gtk!(gtk_widget_get_next_sibling(child => Ptr) -> Ptr);
        }
        None
    }

    fn path_buttons(dialog: Ptr) -> Vec<Ptr> {
        let mut buttons = Vec::new();
        if let Some(row) = find(dialog, "GtkPathBar").and_then(|bar| find(bar, "GtkBox")) {
            let mut button = gtk!(gtk_widget_get_first_child(row => Ptr) -> Ptr);
            while !button.is_null() {
                buttons.push(button);
                button = gtk!(gtk_widget_get_next_sibling(button => Ptr) -> Ptr);
            }
        }
        buttons
    }

    pub fn shows_folder(dialog: Ptr) -> bool {
        !path_buttons(dialog).is_empty()
    }

    fn shows_folder_of(dialog: Ptr, path: &Path) -> bool {
        let folder = if path.is_dir() { Some(path) } else { path.parent() };
        let folder = folder.and_then(Path::file_name).and_then(std::ffi::OsStr::to_str);
        let current = path_buttons(dialog).into_iter().find(|button| gtk!(gtk_toggle_button_get_active(*button => Ptr) -> c_int) != 0);
        current.and_then(|button| find(button, "GtkLabel")).is_some_and(|label| {
            let text = gtk!(gtk_label_get_text(label => Ptr) -> *const c_char);
            unsafe { CStr::from_ptr(text) }.to_str().ok() == folder
        })
    }

    pub fn toplevel_count() -> usize {
        toplevels().len()
    }

    pub fn windows(kind: &str) -> Vec<Ptr> {
        toplevels().into_iter().filter(|window| is(*window, kind) && gtk!(gtk_widget_get_mapped(*window => Ptr) -> c_int) != 0).collect()
    }

    fn redraw(widget: Ptr) {
        gtk!(gtk_widget_queue_draw(widget => Ptr) -> ());
        let mut child = gtk!(gtk_widget_get_first_child(widget => Ptr) -> Ptr);
        while !child.is_null() {
            redraw(child);
            child = gtk!(gtk_widget_get_next_sibling(child => Ptr) -> Ptr);
        }
    }

    pub fn redraw_windows() {
        toplevels().into_iter().for_each(redraw);
    }

    pub fn close(window: Ptr) {
        gtk!(gtk_window_close(window => Ptr) -> ());
    }

    pub fn respond(dialog: Ptr, response: c_int) {
        gtk!(gtk_dialog_response(dialog => Ptr, response => c_int) -> ());
    }

    fn file(path: &Path) -> Ptr {
        let path = CString::new(path.to_string_lossy().as_bytes()).expect("path");
        gtk!(g_file_new_for_path(path.as_ptr() => *const c_char) -> Ptr)
    }

    pub fn selects(dialog: Ptr, path: &Path, asked: &Cell<Option<Instant>>) -> bool {
        let wanted = file(path);
        let current = gtk!(gtk_file_chooser_get_file(dialog => Ptr) -> Ptr);
        let selected = !current.is_null() && gtk!(g_file_equal(current => Ptr, wanted => Ptr) -> c_int) != 0;
        if !selected && asked.get().is_none_or(|asked| asked.elapsed() > TIME_TO_SELECT) {
            asked.set(Some(Instant::now()));
            gtk!(gtk_file_chooser_set_file(dialog => Ptr, wanted => Ptr, std::ptr::null_mut() => Ptr) -> c_int);
        }
        if !current.is_null() {
            gtk!(g_object_unref(current => Ptr) -> ());
        }
        gtk!(g_object_unref(wanted => Ptr) -> ());
        selected && shows_folder_of(dialog, path)
    }

    pub fn print_to_file(dialog: Ptr, path: &Path) {
        let file = file(path);
        let uri = gtk!(g_file_get_uri(file => Ptr) -> *mut c_char);
        let settings = gtk!(gtk_print_settings_new() -> Ptr);
        for (key, value) in
            [(c"output-uri", uri.cast_const()), (c"output-file-format", c"pdf".as_ptr()), (c"printer", c"Print to File".as_ptr())]
        {
            gtk!(gtk_print_settings_set(settings => Ptr, key.as_ptr() => *const c_char, value => *const c_char) -> ());
        }
        gtk!(gtk_print_unix_dialog_set_settings(dialog => Ptr, settings => Ptr) -> ());
        gtk!(g_object_unref(settings => Ptr) -> ());
        gtk!(g_object_unref(file => Ptr) -> ());
        gtk!(g_free(uri => *mut c_char) -> ());
    }

    pub fn has_printer(dialog: Ptr) -> bool {
        !gtk!(gtk_print_unix_dialog_get_selected_printer(dialog => Ptr) -> Ptr).is_null()
    }
}
