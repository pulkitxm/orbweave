#[path = "record_draw.rs"]
mod draw;
#[path = "record_video.rs"]
mod video;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use super::app::Access;
use super::cdp;
use super::dispatch::{Pending, Proxy, after, fail_later, settle_later};
use crate::gif::Gif;
use crate::overlay_layout::{Bitmap, even};
use crate::record_plan::{frame_params, frame_png, resolve};
use crate::slices::env::{Overlay, RecorderOptions, RecordingSummary, VideoFormat};
use crate::stall::{Stall, file_length, stalled};
use crate::types::{Reply, WebViewId};
use draw::{Artist, Com, Images};
use video::Encoder;

const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(60);
const FINISH_TIMEOUT: Duration = Duration::from_secs(130);
const PROGRESS_POLL: Duration = Duration::from_millis(250);
const POSTER_QUALITY: f64 = 0.8;
const NOT_RUNNING: &str = "the recording is not running";

type Answer<T> = Box<dyn FnOnce(Result<T, String>) + Send>;

struct MainOnly<T>(ManuallyDrop<T>);

unsafe impl<T> Send for MainOnly<T> {}

impl<T> MainOnly<T> {
    fn open(self) -> T {
        ManuallyDrop::into_inner(self.0)
    }
}

fn on_main<T: Send + 'static>(job: impl FnOnce(Result<T, String>) + 'static) -> Answer<T> {
    let job = MainOnly(ManuallyDrop::new(job));
    Box::new(move |result| Proxy::new().send(Box::new(move |_| job.open()(result))))
}

struct Shot {
    page: String,
    overlay: Overlay,
    pts_ms: u64,
    skip_unchanged: bool,
}

enum Work {
    Frame(Box<Shot>, Answer<bool>),
    Finish(Option<PathBuf>, Answer<RecordingSummary>),
}

struct Recorder {
    path: PathBuf,
    work: Sender<Work>,
    shots: u64,
    busy: Option<u64>,
    unseen: Vec<WebViewId>,
}

impl Recorder {
    fn claim(&mut self) -> u64 {
        self.shots += 1;
        self.busy = Some(self.shots);
        self.shots
    }
}

thread_local! {
    static RECORDERS: RefCell<HashMap<u32, Recorder>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

enum Sink {
    Video(Encoder),
    Gif(Gif<BufWriter<File>>),
}

struct Studio {
    path: PathBuf,
    sink: Sink,
    artist: Artist,
    canvas: Bitmap,
    last: Bitmap,
    frames: u64,
    last_pts: Option<u64>,
}

impl Studio {
    fn open(options: &RecorderOptions) -> Result<Self, String> {
        let (width, height) = (even(options.width), even(options.height));
        let artist = Artist::new(width, height)?;
        let sink = if resolve(options.format, video::available)? == VideoFormat::Gif {
            let side = |value| u16::try_from(value).map_err(|_| "the GIF is too large".to_string());
            let file = File::create(&options.path).map_err(|error| format!("cannot create {}: {error}", options.path.display()))?;
            Sink::Gif(Gif::new(BufWriter::new(file), side(width)?, side(height)?).map_err(|error| error.to_string())?)
        } else {
            Sink::Video(Encoder::open(width, height, options.fps, &options.path)?)
        };
        Ok(Self { path: options.path.clone(), sink, artist, canvas: Bitmap::default(), last: Bitmap::default(), frames: 0, last_pts: None })
    }

    fn frame(&mut self, shot: &Shot) -> Result<bool, String> {
        self.artist.compose(&mut self.canvas, &frame_png(&shot.page)?, &shot.overlay)?;
        if shot.skip_unchanged && self.canvas.pixels == self.last.pixels {
            return Ok(false);
        }
        let pts = self.last_pts.map_or(shot.pts_ms, |last| shot.pts_ms.max(last + 1));
        match &mut self.sink {
            Sink::Video(encoder) => encoder.push(&self.canvas, pts)?,
            Sink::Gif(gif) => gif.push(&self.canvas.pixels, pts).map_err(|error| format!("the GIF frame could not be written: {error}"))?,
        }
        std::mem::swap(&mut self.canvas, &mut self.last);
        self.last_pts = Some(pts);
        self.frames += 1;
        Ok(true)
    }

    fn finish(self, poster: Option<PathBuf>) -> Result<RecordingSummary, String> {
        if self.frames == 0 {
            drop(self.sink);
            let _ = std::fs::remove_file(&self.path);
            return Err("no frames were recorded".to_string());
        }
        match self.sink {
            Sink::Video(encoder) => encoder.finish()?,
            Sink::Gif(gif) => gif.finish().map_err(|error| format!("the GIF could not be finalized: {error}"))?,
        }
        let image = self.artist.images().jpeg(&self.last, POSTER_QUALITY);
        let poster = poster.filter(|path| image.is_ok_and(|bytes| std::fs::write(path, bytes).is_ok()));
        let bytes = std::fs::metadata(&self.path).map(|meta| meta.len()).unwrap_or(0);
        Ok(RecordingSummary { frames: self.frames, bytes, poster })
    }
}

fn prepare_path(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    if path.exists() {
        std::fs::remove_file(path).map_err(|error| format!("cannot replace {}: {error}", path.display()))?;
    }
    File::create(path).map(|_| ()).map_err(|error| format!("cannot create {}: {error}", path.display()))
}

fn work_loop(options: &RecorderOptions, work: &Receiver<Work>) {
    let com = Com::enter();
    let mut studio = com.as_ref().map_err(|error| error.clone()).and_then(|_| Studio::open(options));
    if studio.is_err() {
        let _ = std::fs::remove_file(&options.path);
    }
    while let Ok(item) = work.recv() {
        match item {
            Work::Frame(shot, answer) => answer(studio.as_mut().map_err(|error| error.clone()).and_then(|studio| studio.frame(&shot))),
            Work::Finish(poster, answer) => return answer(studio.and_then(|studio| studio.finish(poster))),
        }
    }
}

fn start(options: RecorderOptions) -> Result<u32, String> {
    prepare_path(&options.path)?;
    let (work, inbox) = channel();
    let path = options.path.clone();
    std::thread::Builder::new()
        .name("recorder".to_string())
        .spawn(move || work_loop(&options, &inbox))
        .map_err(|error| format!("the recorder could not start: {error}"))?;
    let id = NEXT.get() + 1;
    NEXT.set(id);
    RECORDERS.with_borrow_mut(|recorders| recorders.insert(id, Recorder { path, work, shots: 0, busy: None, unseen: Vec::new() }));
    Ok(id)
}

fn release(id: u32, shot: u64) {
    RECORDERS.with_borrow_mut(|recorders| {
        if let Some(recorder) = recorders.get_mut(&id)
            && recorder.busy == Some(shot)
        {
            recorder.busy = None;
        }
    });
}

fn submit(id: u32, capture: u64, shot: Shot, pending: &Pending<bool>) -> Result<(), String> {
    RECORDERS.with_borrow_mut(|recorders| {
        let recorder = recorders.get_mut(&id).filter(|recorder| recorder.busy == Some(capture)).ok_or(NOT_RUNNING)?;
        let encoding = recorder.claim();
        let pending = pending.clone();
        let answer = on_main(move |result| {
            release(id, encoding);
            pending.settle(result);
        });
        recorder.work.send(Work::Frame(Box::new(shot), answer)).map_err(|_| NOT_RUNNING.to_string())
    })
}

fn capture_page(webview: &ICoreWebView2, done: impl FnOnce(Result<String, String>) + 'static) {
    cdp::call(webview, "Page.captureScreenshot", &frame_params(), done);
}

fn frame(id: u32, webview: &ICoreWebView2, overlay: Overlay, pts_ms: u64, skip_unchanged: bool, reply: Reply<bool>) {
    let capture = RECORDERS.with_borrow_mut(|recorders| {
        let recorder = recorders.get_mut(&id)?;
        Some(if recorder.busy.is_some() { None } else { Some(recorder.claim()) })
    });
    let capture = match capture {
        None => return fail_later(reply, NOT_RUNNING),
        Some(None) => return settle_later(reply, false),
        Some(Some(capture)) => capture,
    };
    let pending = Pending::new(reply, FRAME_TIMEOUT);
    after(FRAME_TIMEOUT, move || release(id, capture));
    capture_page(webview, move |page| {
        let sent = page.and_then(|page| submit(id, capture, Shot { page, overlay, pts_ms, skip_unchanged }, &pending));
        if let Err(error) = sent {
            release(id, capture);
            pending.settle(Err(error));
        }
    });
}

fn finish(id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
    let Some(recorder) = RECORDERS.with_borrow_mut(|recorders| recorders.remove(&id)) else {
        return fail_later(reply, NOT_RUNNING);
    };
    let pending = Pending::new(reply, FINISH_TIMEOUT);
    let answered = Rc::new(Cell::new(false));
    let answer = on_main({
        let (pending, answered) = (pending.clone(), Rc::clone(&answered));
        move |result| {
            answered.set(true);
            pending.settle(result);
        }
    });
    if recorder.work.send(Work::Finish(poster, answer)).is_err() {
        return pending.settle(Err(NOT_RUNNING.to_string()));
    }
    watch(recorder.path, answered, pending, Stall::new());
}

fn watch(path: PathBuf, answered: Rc<Cell<bool>>, pending: Pending<RecordingSummary>, mut stall: Stall<u64>) {
    after(PROGRESS_POLL, move || {
        if answered.get() {
            return;
        }
        if stall.stopped(file_length(&path), PROGRESS_POLL) {
            return pending.settle(Err(stalled(&path)));
        }
        watch(path, answered, pending, stall);
    });
}

fn page_jpeg(page: &str, max_width: u32, quality: f64) -> Result<Vec<u8>, String> {
    let _com = Com::enter()?;
    Images::new()?.page_jpeg(&frame_png(page)?, max_width, quality)
}

impl super::App {
    pub fn env_jpeg(&mut self, webview: WebViewId, max_width: u32, quality: f64, reply: Reply<Vec<u8>>) {
        let live = match self.access(webview) {
            Access::Live(live) => live,
            Access::Pending => return self.queue(webview, Box::new(move |app| app.env_jpeg(webview, max_width, quality, reply))),
            Access::Gone(error) => return fail_later(reply, error),
        };
        let pending = Pending::new(self.while_rendering(webview, reply), FRAME_TIMEOUT);
        capture_page(&live.webview, move |page| match page {
            Ok(page) => {
                let answer = on_main(move |result| pending.settle(result));
                std::thread::spawn(move || answer(page_jpeg(&page, max_width, quality)));
            }
            Err(error) => pending.settle(Err(error)),
        });
    }

    pub fn env_video_format(&mut self, wanted: VideoFormat, reply: Reply<VideoFormat>) {
        let pending = Pending::new(reply, RESOLVE_TIMEOUT);
        let answer = on_main(move |result| pending.settle(result));
        std::thread::spawn(move || answer(Com::enter().and_then(|_com| resolve(wanted, video::available))));
    }

    pub fn env_record_start(&mut self, options: RecorderOptions) -> Result<u32, String> {
        start(options)
    }

    pub fn env_record_frame(
        &mut self,
        id: u32,
        webview: WebViewId,
        overlay: Overlay,
        pts_ms: u64,
        skip_unchanged: bool,
        reply: Reply<bool>,
    ) {
        match self.access(webview) {
            Access::Live(live) => {
                if RECORDERS.with_borrow(|recorders| recorders.contains_key(&id)) && self.render_unseen(webview) {
                    RECORDERS.with_borrow_mut(|recorders| {
                        if let Some(recorder) = recorders.get_mut(&id).filter(|recorder| !recorder.unseen.contains(&webview)) {
                            recorder.unseen.push(webview);
                        }
                    });
                }
                frame(id, &live.webview, overlay, pts_ms, skip_unchanged, reply);
            }
            Access::Pending => {
                let retry = move |app: &mut Self| app.env_record_frame(id, webview, overlay, pts_ms, skip_unchanged, reply);
                self.queue(webview, Box::new(retry));
            }
            Access::Gone(error) => fail_later(reply, error),
        }
    }

    pub fn env_record_finish(&mut self, id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
        let unseen = RECORDERS.with_borrow_mut(|recorders| recorders.get_mut(&id).map(|recorder| std::mem::take(&mut recorder.unseen)));
        for webview in unseen.unwrap_or_default() {
            self.stop_unseen(webview);
        }
        finish(id, poster, reply);
    }
}
