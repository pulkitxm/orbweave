#[path = "record_draw.rs"]
mod draw;
#[path = "ffi_record.rs"]
mod ffi;
#[path = "record_video.rs"]
mod video;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ffi::c_int;
use std::fs::File;
use std::io::{BufWriter, Read};
use std::mem::ManuallyDrop;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::capture::snapshot_texture;
use super::dispatch::{Pending, Proxy, after, fail_later};
use super::ffi::{Ptr, g_object_unref, gdk_texture_download, gdk_texture_get_height, gdk_texture_get_width};
use super::runtime::schedule;
use crate::gif::Gif;
use crate::overlay_layout::{Bitmap, even, fit_width};
use crate::slices::env::{Overlay, RecorderOptions, RecordingSummary, VideoFormat};
use crate::types::{Reply, WebViewId};
use video::{Codec, Encoder};

const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const SEARCH_LIMIT: Duration = Duration::from_secs(10);
const KILL_GRACE: Duration = Duration::from_secs(2);
const SEARCH_FLAG: &str = "--find-video-encoder";
const WEBM_ONLY: &str = "webm";
const ANY_CODEC: &str = "any";
const FOUND_WORD: &str = "found";
const MISSING_WORD: &str = "missing";
const NO_ANSWER: &str = "GStreamer did not answer, so one of its plugins may be broken; try again, or record with format gif";
const FINISH_TIMEOUT: Duration = Duration::from_secs(120);
const POSTER_QUALITY: f64 = 0.8;
const UNKNOWN_VIEW: &str = "unknown web view";
const NOT_RUNNING: &str = "the recording is not running";

struct Texture(Ptr);

unsafe impl Send for Texture {}

impl Drop for Texture {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0) };
    }
}

impl Texture {
    fn read_into(self, bitmap: &mut Bitmap) {
        let (width, height) = unsafe { (gdk_texture_get_width(self.0), gdk_texture_get_height(self.0)) };
        bitmap.resize(usize::try_from(width).unwrap_or(0), usize::try_from(height).unwrap_or(0));
        let stride = draw::stride(bitmap);
        unsafe { gdk_texture_download(self.0, bitmap.pixels.as_mut_ptr().cast(), stride) };
    }
}

type Answer<T> = Box<dyn FnOnce(Result<T, String>) + Send>;

struct MainOnly<T>(ManuallyDrop<T>);

unsafe impl<T> Send for MainOnly<T> {}

impl<T> MainOnly<T> {
    fn open(self) -> T {
        ManuallyDrop::into_inner(self.0)
    }
}

pub(crate) fn on_main<T: Send + 'static>(job: impl FnOnce(Result<T, String>) + 'static) -> Answer<T> {
    let job = MainOnly(ManuallyDrop::new(job));
    Box::new(move |result| Proxy::new().send(Box::new(move |_| job.open()(result))))
}

struct Shot {
    page: Texture,
    overlay: Overlay,
    pts_ms: u64,
    skip_unchanged: bool,
}

enum Work {
    Frame(Shot, Answer<bool>),
    Finish(Option<PathBuf>, Arc<AtomicBool>, Answer<RecordingSummary>),
}

struct Recorder {
    path: PathBuf,
    work: Sender<Work>,
    shots: u64,
    busy: Option<u64>,
}

impl Recorder {
    fn claim(&mut self) -> u64 {
        self.shots += 1;
        self.busy = Some(self.shots);
        self.shots
    }
}

static FOUND: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

thread_local! {
    static ASKING: RefCell<Vec<(VideoFormat, Pending<VideoFormat>)>> = const { RefCell::new(Vec::new()) };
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
    page: Bitmap,
    canvas: Bitmap,
    last: Bitmap,
    frames: u64,
    last_pts: Option<u64>,
}

impl Studio {
    fn open(options: &RecorderOptions) -> Result<Self, String> {
        ffi::canvas::load()?;
        let (width, height) = (even(options.width), even(options.height));
        let sink = if options.format == VideoFormat::Gif {
            let side = |value| u16::try_from(value).map_err(|_| "the GIF is too large".to_string());
            let file = File::create(&options.path).map_err(|error| format!("cannot create {}: {error}", options.path.display()))?;
            Sink::Gif(Gif::new(BufWriter::new(file), side(width)?, side(height)?).map_err(|error| error.to_string())?)
        } else {
            let codec = known_codec(options.format).ok_or("no encoder is installed for this video format")?;
            video::start_gstreamer(video::PluginScan::InThisProcess)?;
            Sink::Video(Encoder::open(codec, width, height, options.fps, &options.path)?)
        };
        let mut canvas = Bitmap::default();
        canvas.resize(width, height);
        Ok(Self { path: options.path.clone(), sink, page: Bitmap::default(), canvas, last: Bitmap::default(), frames: 0, last_pts: None })
    }

    fn frame(&mut self, shot: Shot) -> Result<bool, String> {
        if let Sink::Video(encoder) = &self.sink
            && !encoder.ready()?
        {
            return Ok(false);
        }
        shot.page.read_into(&mut self.page);
        draw::compose(&mut self.canvas, &mut self.page, &shot.overlay)?;
        if shot.skip_unchanged && self.canvas.pixels == self.last.pixels {
            return Ok(false);
        }
        let pts = self.last_pts.map_or(shot.pts_ms, |last| shot.pts_ms.max(last + 1));
        match &mut self.sink {
            Sink::Video(encoder) => encoder.push(&self.canvas, pts)?,
            Sink::Gif(gif) => gif.push(&self.canvas.pixels, pts).map_err(|error| format!("the GIF frame could not be written: {error}"))?,
        }
        std::mem::swap(&mut self.canvas, &mut self.last);
        self.canvas.resize(self.last.width, self.last.height);
        self.last_pts = Some(pts);
        self.frames += 1;
        Ok(true)
    }

    fn finish(self, poster: Option<PathBuf>) -> Result<RecordingSummary, String> {
        if self.frames == 0 {
            let _ = std::fs::remove_file(&self.path);
            return Err("no frames were recorded".to_string());
        }
        match self.sink {
            Sink::Video(encoder) => encoder.finish(video::PATIENCE)?,
            Sink::Gif(gif) => gif.finish().map_err(|error| format!("the GIF could not be finalized: {error}"))?,
        }
        let last = &self.last;
        let poster = poster.filter(|path| draw::jpeg(last, POSTER_QUALITY).is_ok_and(|bytes| std::fs::write(path, bytes).is_ok()));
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
    let mut studio = Studio::open(options);
    if studio.is_err() {
        let _ = std::fs::remove_file(&options.path);
    }
    while let Ok(item) = work.recv() {
        match item {
            Work::Frame(shot, answer) => answer(studio.as_mut().map_err(|error| error.clone()).and_then(|studio| studio.frame(shot))),
            Work::Finish(poster, begun, answer) => {
                begun.store(true, Ordering::Relaxed);
                return answer(studio.and_then(|studio| studio.finish(poster)));
            }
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
    RECORDERS.with_borrow_mut(|recorders| recorders.insert(id, Recorder { path, work, shots: 0, busy: None }));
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
        recorder.work.send(Work::Frame(shot, answer)).map_err(|_| NOT_RUNNING.to_string())
    })
}

fn frame(id: u32, view: Ptr, overlay: Overlay, pts_ms: u64, skip_unchanged: bool, reply: Reply<bool>) {
    let capture = RECORDERS.with_borrow_mut(|recorders| {
        let recorder = recorders.get_mut(&id)?;
        Some(if recorder.busy.is_some() { None } else { Some(recorder.claim()) })
    });
    let capture = match capture {
        None => return fail_later(reply, NOT_RUNNING),
        Some(None) => return schedule(move |app| reply(app, Ok(false))),
        Some(Some(capture)) => capture,
    };
    let pending = Pending::new(reply, FRAME_TIMEOUT);
    after(FRAME_TIMEOUT, move || release(id, capture));
    snapshot_texture(view, move |page| {
        let sent = page.and_then(|page| submit(id, capture, Shot { page: Texture(page), overlay, pts_ms, skip_unchanged }, &pending));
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
    let pending = Pending::new(reply, FINISH_TIMEOUT + FRAME_TIMEOUT);
    let answer = on_main({
        let pending = pending.clone();
        move |result| pending.settle(result)
    });
    let begun = Arc::new(AtomicBool::new(false));
    if recorder.work.send(Work::Finish(poster, Arc::clone(&begun), answer)).is_err() {
        return pending.settle(Err(NOT_RUNNING.to_string()));
    }
    after(video::PATIENCE, move || {
        if !begun.load(Ordering::Relaxed) {
            pending.settle(Err(video::stalled(&recorder.path)));
        }
    });
}

fn known_codec(format: VideoFormat) -> Option<&'static Codec> {
    let found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    found.iter().filter_map(|index| video::codec(*index)).find(|codec| codec.format == format)
}

fn known_format(wanted: VideoFormat) -> Option<VideoFormat> {
    (wanted == VideoFormat::Gif || known_codec(wanted).is_some()).then_some(wanted)
}

fn search(wanted: VideoFormat, pending: Pending<VideoFormat>) {
    let running = ASKING.with_borrow_mut(|asking| {
        asking.push((wanted, pending));
        asking.iter().filter(|(format, _)| *format == wanted).count() > 1
    });
    if running {
        return;
    }
    let helper = Command::new("/proc/self/exe")
        .arg0("orbweave")
        .args([SEARCH_FLAG, if wanted == VideoFormat::Webm { WEBM_ONLY } else { ANY_CODEC }])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn();
    let mut helper = match helper {
        Ok(helper) => helper,
        Err(error) => return answer_search(wanted, &Err(format!("the search for a video encoder could not start: {error}"))),
    };
    let output = helper.stdout.take();
    let group = -i32::try_from(helper.id()).unwrap_or(i32::MAX);
    let limit = Rc::new(Cell::new(None));
    let expiring = Rc::clone(&limit);
    limit.set(Some(after(SEARCH_LIMIT, move || {
        expiring.take();
        unsafe { ffi::kill(group, ffi::SIGNAL_KILL) };
    })));
    let answer = on_main(move |answer: Result<VideoFormat, String>| {
        if let Some(limit) = limit.take() {
            limit.cancel();
        }
        unsafe { ffi::kill(group, ffi::SIGNAL_KILL) };
        std::thread::spawn(move || helper.wait());
        answer_search(wanted, &answer);
    });
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = output.map(|mut output| output.read_to_string(&mut text));
        answer(if matches!(read, Some(Ok(_))) { read_search(&text) } else { Err(NO_ANSWER.to_string()) });
    });
}

fn read_search(text: &str) -> Result<VideoFormat, String> {
    let line = text.lines().last().ok_or(NO_ANSWER)?;
    let (word, rest) = line.split_once(' ').ok_or(NO_ANSWER)?;
    match word {
        FOUND_WORD => {
            let index = rest.parse().map_err(|_| NO_ANSWER)?;
            let codec = video::codec(index).ok_or(NO_ANSWER)?;
            FOUND.lock().unwrap_or_else(PoisonError::into_inner).insert(index);
            Ok(codec.format)
        }
        MISSING_WORD => Err(rest.to_string()),
        _ => Err(NO_ANSWER.to_string()),
    }
}

fn answer_search(wanted: VideoFormat, answer: &Result<VideoFormat, String>) {
    let asked = ASKING.with_borrow_mut(|asking| asking.extract_if(.., |(format, _)| *format == wanted).collect::<Vec<_>>());
    for (_, pending) in asked {
        pending.settle(answer.clone());
    }
}

unsafe extern "C" fn end_own_group(_signal: c_int) {
    unsafe { ffi::kill(0, ffi::SIGNAL_KILL) };
}

pub(crate) fn find_encoder_when_asked(args: &[String]) -> bool {
    let [flag, wanted] = args else { return false };
    if flag != SEARCH_FLAG {
        return false;
    }
    unsafe {
        ffi::signal(ffi::SIGNAL_TERMINATE, end_own_group);
        ffi::prctl(ffi::PR_SET_PDEATHSIG, ffi::SIGNAL_TERMINATE);
    }
    match video::find_encoder(wanted == WEBM_ONLY) {
        Ok(index) => println!("{FOUND_WORD} {index}"),
        Err(error) => println!("{MISSING_WORD} {}", error.replace('\n', " ")),
    }
    true
}

fn scaled_jpeg(page: Texture, max_width: u32, quality: f64) -> Result<Vec<u8>, String> {
    ffi::canvas::load()?;
    let mut full = Bitmap::default();
    page.read_into(&mut full);
    let (width, height) = fit_width(full.width, full.height, max_width);
    if width == full.width {
        return draw::jpeg(&full, quality);
    }
    let mut small = Bitmap::default();
    small.resize(width, height);
    draw::compose(&mut small, &mut full, &Overlay::default())?;
    draw::jpeg(&small, quality)
}

impl super::App {
    pub fn env_jpeg(&mut self, webview: WebViewId, max_width: u32, quality: f64, reply: Reply<Vec<u8>>) {
        let Some(view) = self.view(webview) else {
            return fail_later(reply, UNKNOWN_VIEW);
        };
        let pending = Pending::new(reply, FRAME_TIMEOUT);
        snapshot_texture(view, move |page| match page {
            Ok(page) => {
                let page = Texture(page);
                let answer = on_main(move |result| pending.settle(result));
                std::thread::spawn(move || answer(scaled_jpeg(page, max_width, quality)));
            }
            Err(error) => pending.settle(Err(error)),
        });
    }

    pub fn env_video_format(&mut self, wanted: VideoFormat, reply: Reply<VideoFormat>) {
        match known_format(wanted) {
            Some(format) => schedule(move |app| reply(app, Ok(format))),
            None => search(wanted, Pending::new(reply, SEARCH_LIMIT + KILL_GRACE)),
        }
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
        match self.view(webview) {
            Some(view) => frame(id, view, overlay, pts_ms, skip_unchanged, reply),
            None => fail_later(reply, UNKNOWN_VIEW),
        }
    }

    pub fn env_record_finish(&mut self, id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
        finish(id, poster, reply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webm_in_place_of_mp4_is_not_the_answer_for_the_next_recording() {
        let answer = |index: usize| read_search(&format!("a plugin warning\n{FOUND_WORD} {index}\n"));
        assert_eq!(known_format(VideoFormat::Gif), Some(VideoFormat::Gif));
        assert_eq!(answer(2), Ok(VideoFormat::Webm));
        assert_eq!(known_format(VideoFormat::Webm), Some(VideoFormat::Webm));
        assert_eq!(known_format(VideoFormat::Mp4), None, "an H.264 encoder may have been installed since");
        assert_eq!(answer(0), Ok(VideoFormat::Mp4));
        assert_eq!(known_format(VideoFormat::Mp4), Some(VideoFormat::Mp4));
        assert_eq!(read_search(&format!("{MISSING_WORD} no encoder")), Err("no encoder".to_string()));
        assert_eq!(read_search(""), Err(NO_ANSWER.to_string()));
    }
}
