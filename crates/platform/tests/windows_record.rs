#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    scenario::start();
}

#[cfg(target_os = "windows")]
mod scenario {
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, VecDeque};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use orbweave_platform::slices::env::{BarStyle, HighlightBox, Overlay, RecorderOptions, RecordingSummary, Ripple, VideoFormat};
    use orbweave_platform::{App, Content, Event, Parent, Rect, Store, WebViewId, WebViewOptions, run, set_hidden};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows::Win32::System::Threading::{
        GetThreadDescription, OpenThread, ResumeThread, SuspendThread, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    const HOST_SIZE: (f64, f64) = (640.0, 400.0);
    const WATCHDOG: Duration = Duration::from_secs(180);
    const WAIT_LIMIT: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(100);
    const FRAMES: u64 = 5;
    const PAGE_COLOR: [u8; 3] = [0x20, 0x80, 0x40];
    const PAGE: &str = "data:text/html,%3Ctitle%3ERecorded%3C%2Ftitle%3E%3Cbody%20style%3D%22margin%3A0%3Bbackground%3A%23208040%22%3E";

    type Step = Box<dyn FnOnce(&mut App)>;
    type Finished = Box<dyn FnOnce(&mut App, RecorderOptions, RecordingSummary, Vec<u8>)>;

    thread_local! {
        static PAGE_VIEW: Cell<Option<WebViewId>> = const { Cell::new(None) };
        static LOADED: Cell<bool> = const { Cell::new(false) };
        static PASSED: Cell<usize> = const { Cell::new(0) };
        static STEPS: RefCell<VecDeque<(&'static str, Step)>> = const { RefCell::new(VecDeque::new()) };
        static TIMERS: RefCell<HashMap<u64, Step>> = RefCell::new(HashMap::new());
        static NEXT_TIMER: Cell<u64> = const { Cell::new(0) };
    }

    fn fail(message: &str) -> ! {
        eprintln!("FAIL: {message}");
        std::process::exit(1);
    }

    fn check(condition: bool, message: &str) {
        if !condition {
            fail(message);
        }
        PASSED.set(PASSED.get() + 1);
        println!("ok: {message}");
    }

    fn page() -> WebViewId {
        PAGE_VIEW.get().unwrap_or_else(|| fail("web view missing"))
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
                println!("all {} checks passed", PASSED.get());
                app.quit();
            }
        }
    }

    fn later(app: &mut App, job: impl FnOnce(&mut App) + 'static) {
        let key = NEXT_TIMER.get() + 1;
        NEXT_TIMER.set(key);
        TIMERS.with_borrow_mut(|timers| timers.insert(key, Box::new(job)));
        let proxy = app.proxy();
        std::thread::spawn(move || {
            std::thread::sleep(POLL);
            proxy.send(Box::new(move |app| {
                if let Some(job) = TIMERS.with_borrow_mut(|timers| timers.remove(&key)) {
                    job(app);
                }
            }));
        });
    }

    fn wait_for_load(app: &mut App, started: Instant) {
        if LOADED.get() {
            check(true, "page loaded");
            next(app);
        } else if started.elapsed() > WAIT_LIMIT {
            fail("timed out waiting for the page");
        } else {
            later(app, move |app| wait_for_load(app, started));
        }
    }

    fn options(name: &str, format: VideoFormat) -> RecorderOptions {
        let path = std::env::temp_dir().join(format!("orbweave-record-{}-{name}", std::process::id()));
        RecorderOptions { path, format, width: 641, height: 400, fps: 10 }
    }

    fn begin(app: &mut App, options: &RecorderOptions) -> u32 {
        app.env_record_start(options.clone()).unwrap_or_else(|error| fail(&format!("record start: {error}")))
    }

    fn full_overlay(frame: u64) -> Overlay {
        let at = 60.0 + 40.0 * frame as f64;
        Overlay {
            viewport: HOST_SIZE,
            cursor: Some((at, 150.0)),
            ripples: vec![Ripple { x: at, y: 150.0, progress: 0.4 }],
            caption: Some("Creating a project \u{1f680}".into()),
            caption_top: false,
            keys: Some("Ctrl+K".into()),
            highlight: Some(HighlightBox { rect: Rect::new(200.0, 80.0, 120.0, 40.0), label: Some("Save".into()) }),
            bar: BarStyle::Window,
            url: "https://example.com/projects".into(),
        }
    }

    fn record(app: &mut App, id: u32, frame: u64, options: RecorderOptions, done: Finished) {
        let repeated = frame == FRAMES;
        app.env_record_frame(
            id,
            page(),
            full_overlay(frame.min(FRAMES - 1)),
            frame * 100,
            true,
            Box::new(move |app, result| {
                check(result == Ok(!repeated), &format!("recorded frame {frame}: {result:?}"));
                if repeated { finish(app, id, options, done) } else { record(app, id, frame + 1, options, done) }
            }),
        );
    }

    fn finish(app: &mut App, id: u32, options: RecorderOptions, done: Finished) {
        let poster = options.path.with_extension("jpg");
        app.env_record_finish(
            id,
            Some(poster.clone()),
            Box::new(move |app, result| {
                let summary = result.unwrap_or_else(|error| fail(&format!("record finish: {error}")));
                let file = std::fs::read(&options.path).unwrap_or_default();
                let image = std::fs::read(&poster).unwrap_or_default();
                let _ = std::fs::remove_file(&options.path);
                let _ = std::fs::remove_file(&poster);
                check(summary.frames == FRAMES, &format!("{} frames recorded", summary.frames));
                check(summary.bytes == file.len() as u64 && summary.bytes > 0, &format!("{} bytes recorded", summary.bytes));
                check(summary.poster == Some(poster), "poster written");
                check(jpeg_size(&image) == Some((640, 400)), &format!("poster size {:?}", jpeg_size(&image)));
                done(app, options, summary, file);
            }),
        );
    }

    fn word(bytes: &[u8], at: usize) -> Option<usize> {
        Some(usize::from(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])))
    }

    fn jpeg_size(bytes: &[u8]) -> Option<(usize, usize)> {
        if !bytes.starts_with(&[0xff, 0xd8]) {
            return None;
        }
        let mut at = 2;
        loop {
            let marker = word(bytes, at)?;
            if (0xffc0..=0xffc2).contains(&marker) {
                return Some((word(bytes, at + 7)?, word(bytes, at + 5)?));
            }
            at += 2 + word(bytes, at + 2)?;
        }
    }

    fn contains(bytes: &[u8], wanted: &[u8]) -> bool {
        bytes.windows(wanted.len()).any(|window| window == wanted)
    }

    fn movie_ms(file: &[u8]) -> Option<u64> {
        let at = file.windows(4).position(|window| window == b"mvhd")? + 4;
        let long = |at: usize| Some(u64::from(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?)));
        let (scale, duration) =
            if *file.get(at)? == 1 { (long(at + 20)?, long(at + 24)? << 32 | long(at + 28)?) } else { (long(at + 12)?, long(at + 16)?) };
        (duration * 1000).checked_div(scale)
    }

    struct Recorder(HANDLE);

    impl Recorder {
        fn paused() -> Self {
            let handle = recorder_thread().unwrap_or_else(|| fail("the recorder thread was not found"));
            check(unsafe { SuspendThread(handle) } != u32::MAX, "the recorder thread is paused");
            Self(handle)
        }

        fn resume(self) {
            check(unsafe { ResumeThread(self.0) } != u32::MAX, "the recorder thread goes on");
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    fn recorder_thread() -> Option<HANDLE> {
        let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.ok()?;
        let mut entry = THREADENTRY32 { dwSize: u32::try_from(size_of::<THREADENTRY32>()).ok()?, ..Default::default() };
        let mut found = None;
        let mut more = unsafe { Thread32First(list, &mut entry) }.is_ok();
        while more && found.is_none() {
            if entry.th32OwnerProcessID == std::process::id() {
                found = named_recorder(entry.th32ThreadID);
            }
            more = unsafe { Thread32Next(list, &mut entry) }.is_ok();
        }
        let _ = unsafe { CloseHandle(list) };
        found
    }

    fn named_recorder(thread: u32) -> Option<HANDLE> {
        let handle = unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION, false, thread) }.ok()?;
        let named = unsafe { GetThreadDescription(handle) }.is_ok_and(|name| {
            let recorder = unsafe { name.to_string() }.is_ok_and(|name| name == "recorder");
            unsafe { LocalFree(Some(HLOCAL(name.0.cast()))) };
            recorder
        });
        if !named {
            let _ = unsafe { CloseHandle(handle) };
        }
        named.then_some(handle)
    }

    fn finish_hung(app: &mut App, id: u32, path: PathBuf) {
        let recorder = Recorder::paused();
        let started = Instant::now();
        let finished = move |app: &mut App, result: Result<RecordingSummary, String>| {
            let waited = started.elapsed();
            let error = result.err().unwrap_or_else(|| fail("a hung encoder finished"));
            check(error.starts_with("the video encoder stopped answering"), &error);
            check(error.contains(&path.display().to_string()), "the message names the file");
            check(waited < Duration::from_secs(20), &format!("given up after {waited:?}"));
            check(path.exists(), "the recording is kept");
            recorder.resume();
            wait_for_movie(app, path, Instant::now());
        };
        app.env_record_finish(id, None, Box::new(finished));
    }

    fn wait_for_movie(app: &mut App, path: PathBuf, started: Instant) {
        if std::fs::read(&path).is_ok_and(|file| movie_ms(&file).is_some()) {
            let _ = std::fs::remove_file(&path);
            check(true, "an encoder that answers again still completes the file");
            next(app);
        } else if started.elapsed() > WAIT_LIMIT {
            fail("the recording was not completed after the hang");
        } else {
            later(app, move |app| wait_for_movie(app, path, started));
        }
    }

    fn check_format(app: &mut App, wanted: VideoFormat, expected: Result<VideoFormat, &'static str>) {
        app.env_video_format(
            wanted,
            Box::new(move |app, result| {
                check(result == expected.map_err(str::to_string), &format!("format {wanted:?}: {result:?}"));
                next(app);
            }),
        );
    }

    fn queue_steps() {
        step("the page loads in a hidden host", |app| wait_for_load(app, Instant::now()));
        step("MP4 has an encoder", |app| check_format(app, VideoFormat::Mp4, Ok(VideoFormat::Mp4)));
        step("GIF is always available", |app| check_format(app, VideoFormat::Gif, Ok(VideoFormat::Gif)));
        step("WebM is refused", |app| check_format(app, VideoFormat::Webm, Err("WebM is not encoded on this platform")));
        step("a hidden page records to MP4", record_mp4);
        step("a hidden page records to GIF", record_gif);
        step("a page that is not visible still records", |app| {
            app.set_visible(page(), false);
            record_gif(app);
        });
        step("a frame that arrives while the recorder is busy is dropped", |app| {
            app.set_visible(page(), true);
            let options = options("busy.gif", VideoFormat::Gif);
            let id = begin(app, &options);
            app.env_record_frame(
                id,
                page(),
                Overlay::default(),
                0,
                false,
                Box::new(move |app, result| {
                    check(result == Ok(true), &format!("first frame {result:?}"));
                    app.env_record_finish(
                        id,
                        None,
                        Box::new(move |app, result| {
                            check(result.is_ok_and(|summary| summary.frames == 1 && summary.poster.is_none()), "one frame kept");
                            let _ = std::fs::remove_file(&options.path);
                            next(app);
                        }),
                    );
                }),
            );
            let dropped = |_: &mut App, result| check(result == Ok(false), &format!("second frame {result:?}"));
            app.env_record_frame(id, page(), Overlay::default(), 10, false, Box::new(dropped));
        });
        step("an encoder that hangs ends the recording soon and keeps its file", |app| {
            let options = options("hung.mp4", VideoFormat::Mp4);
            let id = begin(app, &options);
            let first = move |app: &mut App, result| {
                check(result == Ok(true), &format!("frame before the hang {result:?}"));
                later(app, move |app| finish_hung(app, id, options.path));
            };
            app.env_record_frame(id, page(), Overlay::default(), 0, false, Box::new(first));
        });
        step("an empty recording leaves no file", |app| {
            let options = options("empty.mp4", VideoFormat::Mp4);
            let id = begin(app, &options);
            app.env_record_finish(
                id,
                None,
                Box::new(move |app, result| {
                    check(result == Err("no frames were recorded".into()), &format!("empty recording {result:?}"));
                    check(!options.path.exists(), "no file is left");
                    next(app);
                }),
            );
        });
        step("a finished recording takes no frames", |app| {
            app.env_record_frame(
                99,
                page(),
                Overlay::default(),
                0,
                false,
                Box::new(|app, result| {
                    check(result == Err("the recording is not running".into()), &format!("unknown recording {result:?}"));
                    next(app);
                }),
            );
        });
        step("a page becomes a scaled JPEG", |app| {
            app.env_jpeg(
                page(),
                320,
                0.6,
                Box::new(|app, result| {
                    let jpeg = result.unwrap_or_else(|error| fail(&format!("jpeg: {error}")));
                    check(jpeg_size(&jpeg) == Some((320, 200)), &format!("JPEG size {:?}", jpeg_size(&jpeg)));
                    next(app);
                }),
            );
        });
    }

    fn record_mp4(app: &mut App) {
        let options = options("video.mp4", VideoFormat::Mp4);
        let id = begin(app, &options);
        let done = |app: &mut App, _, _, file: Vec<u8>| {
            check(file.get(4..8) == Some(b"ftyp") && contains(&file, b"avc1"), "an H.264 MP4 file");
            let duration = movie_ms(&file);
            check(duration.is_some_and(|ms| (450..=550).contains(&ms)), &format!("video length {duration:?} ms"));
            next(app);
        };
        record(app, id, 0, options, Box::new(done));
    }

    fn record_gif(app: &mut App) {
        let options = options("video.gif", VideoFormat::Gif);
        let id = begin(app, &options);
        let done = |app: &mut App, _, _, file: Vec<u8>| {
            check(file.starts_with(b"GIF89a") && file.get(6..10) == Some(&[0x80, 2, 0x90, 1]), "a 640x400 GIF file");
            let palette = file.get(50..50 + 768).unwrap_or_default();
            let near = |color: &[u8]| color.iter().zip(PAGE_COLOR).all(|(channel, wanted)| channel.abs_diff(wanted) <= 4);
            check(palette.chunks(3).any(near), "the page color is in the first frame");
            next(app);
        };
        record(app, id, 0, options, Box::new(done));
    }

    fn handle(app: &mut App, event: Event) {
        match event {
            Event::Ready => {
                let host = app.create_host(HOST_SIZE.0, HOST_SIZE.1);
                let view = app.create_webview(WebViewOptions {
                    parent: Parent::Host(host),
                    frame: Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1),
                    store: Store::Ephemeral(1),
                    content: Content::Url(PAGE.into()),
                    user_scripts: Vec::new(),
                    transparent: false,
                    agent: true,
                    user_agent: None,
                    session: None,
                    https_upgrade: false,
                });
                PAGE_VIEW.set(Some(view));
                queue_steps();
                next(app);
            }
            Event::LoadFinished { .. } => LOADED.set(true),
            Event::LoadFailed { url, error, .. } => fail(&format!("load failed for {url}: {error}")),
            Event::WebProcessTerminated { .. } => fail("web content process terminated"),
            _ => {}
        }
    }

    fn data_dir() -> PathBuf {
        std::env::temp_dir().join(format!("orbweave-record-check-{}", std::process::id()))
    }

    pub fn start() {
        unsafe { std::env::set_var("ORBWEAVE_DATA_DIR", data_dir()) };
        set_hidden(true);
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG);
            eprintln!("FAIL: watchdog expired");
            std::process::exit(2);
        });
        run(handle);
    }
}
