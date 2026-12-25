#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    scenario::start();
}

#[cfg(target_os = "macos")]
mod scenario {
    use std::time::Duration;

    use objc2_app_kit::NSApplication;
    use objc2_foundation::MainThreadMarker;
    use orbweave_platform::{App, Event, Rect, WindowOptions, run, set_hidden};

    const WATCHDOG: Duration = Duration::from_secs(60);
    const SETTLE: Duration = Duration::from_millis(500);
    const OFFSCREEN: f64 = -10000.0;

    fn fail(message: &str) -> ! {
        eprintln!("FAIL: {message}");
        std::process::exit(1);
    }

    pub fn start() {
        set_hidden(true);
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            fail("watchdog expired");
        });
        run(|app, event| {
            if let Event::Ready = event {
                open_windows(app);
            }
        });
    }

    fn open_windows(app: &mut App) {
        let plain = app.create_window(WindowOptions { title: "hidden plain".into(), frame: None, min_size: (400.0, 300.0) });
        let framed = WindowOptions {
            title: "hidden framed".into(),
            frame: Some(Rect { x: 40.0, y: 40.0, width: 760.0, height: 560.0 }),
            min_size: (400.0, 300.0),
        };
        app.create_window(framed);
        app.focus_window(plain);
        app.set_fullscreen(plain, true);
        let proxy = app.proxy();
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE);
            proxy.send(Box::new(check_windows));
        });
    }

    fn check_windows(app: &mut App) {
        let Some(mtm) = MainThreadMarker::new() else { fail("not on the main thread") };
        let windows = NSApplication::sharedApplication(mtm).windows();
        let mut titled = 0;
        for window in windows.iter() {
            let frame = window.frame();
            let title = window.title().to_string();
            if frame.origin.x > OFFSCREEN || frame.origin.y > OFFSCREEN {
                fail(&format!("hidden window {title:?} is on screen at {:?}", frame.origin));
            }
            if title.starts_with("hidden ") {
                titled += 1;
            }
        }
        if titled != 2 {
            fail(&format!("expected the 2 test windows, found {titled}"));
        }
        if NSApplication::sharedApplication(mtm).isActive() {
            fail("hidden mode activated the app");
        }
        println!("ok: hidden windows stay offscreen and the app stays inactive");
        app.quit();
    }
}
