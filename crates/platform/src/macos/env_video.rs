use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString};
use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};

use super::draw::compose;
use super::ffi::*;
use super::{class, file_url};
use crate::macos::dispatch::{self, Pending, fail_later};
use crate::macos::strings::{error_message, ns};
use crate::slices::env::{Overlay, RecorderOptions, RecordingSummary, VideoFormat};
use crate::stall::{Stall, file_length, stalled};
use crate::types::Reply;

const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const FINISH_TIMEOUT: Duration = Duration::from_secs(120);
const FINISH_POLL: Duration = Duration::from_millis(40);
const FRAGMENT_MS: u64 = 1000;
const HASH_STRIDE: usize = 61;
const WRITER_FAILED: isize = 3;
const LOCK_READ_ONLY: u64 = 1;

struct Image(CGImageRef);

impl Drop for Image {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CGImageRelease(self.0) };
        }
    }
}

struct PixelBuffer(CVPixelBufferRef);

impl PixelBuffer {
    fn keep(buffer: CVPixelBufferRef) -> Option<PixelBuffer> {
        if buffer.is_null() {
            return None;
        }
        Some(PixelBuffer(unsafe { CVPixelBufferRetain(buffer) }))
    }

    fn write_jpeg(&self, width: usize, height: usize, path: &Path) -> bool {
        unsafe {
            if CVPixelBufferLockBaseAddress(self.0, LOCK_READ_ONLY) != 0 {
                return false;
            }
            let base = CVPixelBufferGetBaseAddress(self.0);
            let row = CVPixelBufferGetBytesPerRow(self.0);
            let space = CGColorSpaceCreateDeviceRGB();
            let context = if base.is_null() {
                std::ptr::null_mut()
            } else {
                CGBitmapContextCreate(base, width, height, 8, row, space, BITMAP_PREMULTIPLIED_FIRST_LITTLE)
            };
            CGColorSpaceRelease(space);
            let mut written = false;
            if !context.is_null() {
                let image = Image(CGBitmapContextCreateImage(context));
                written = !image.0.is_null() && write_image(image.0, path, "public.jpeg", Some(0.8));
                drop(image);
                CGContextRelease(context);
            }
            CVPixelBufferUnlockBaseAddress(self.0, LOCK_READ_ONLY);
            written
        }
    }
}

impl Drop for PixelBuffer {
    fn drop(&mut self) {
        unsafe { CVPixelBufferRelease(self.0) };
    }
}

struct Writer {
    writer: Retained<AnyObject>,
    input: Retained<AnyObject>,
    adaptor: Retained<AnyObject>,
}

struct Recorder {
    format: VideoFormat,
    width: usize,
    height: usize,
    frame_ms: u64,
    path: PathBuf,
    writer: Option<Writer>,
    frames_dir: Option<PathBuf>,
    gif_frames: Vec<(PathBuf, u64)>,
    frames: u64,
    last_hash: Option<u64>,
    last_pts: Option<u64>,
    last_image: Option<Image>,
    last_buffer: Option<PixelBuffer>,
    busy: Option<u64>,
    shots: u64,
}

thread_local! {
    static RECORDERS: RefCell<HashMap<u32, Recorder>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

fn even(value: u32) -> usize {
    let value = usize::try_from(value.max(16)).unwrap_or(16);
    value - value % 2
}

fn ns_key(key: &CFTypeRef) -> &NSString {
    unsafe { &*(*key).cast::<NSString>() }
}

fn number(value: usize) -> Retained<NSNumber> {
    NSNumber::new_u64(u64::try_from(value).unwrap_or(0))
}

fn make_writer(path: &Path, width: usize, height: usize) -> Result<Writer, String> {
    let writer_class = class(c"AVAssetWriter").ok_or("AVFoundation is not available")?;
    let input_class = class(c"AVAssetWriterInput").ok_or("AVFoundation is not available")?;
    let adaptor_class = class(c"AVAssetWriterInputPixelBufferAdaptor").ok_or("AVFoundation is not available")?;
    let url = file_url(path);
    let writer: Option<Retained<AnyObject>> = unsafe {
        msg_send![writer_class, assetWriterWithURL: &*url, fileType: AVFileTypeMPEG4, error: std::ptr::null_mut::<*mut NSError>()]
    };
    let writer = writer.ok_or("the video writer could not be created")?;
    let (w, h) = (number(width), number(height));
    let in_order = NSDictionary::from_slices(&[unsafe { AVVideoAllowFrameReorderingKey }], &[&*NSNumber::new_bool(false) as &AnyObject]);
    let keys = unsafe { [AVVideoCodecKey, AVVideoWidthKey, AVVideoHeightKey, AVVideoCompressionPropertiesKey] };
    let settings = NSDictionary::from_slices(
        &keys,
        &[unsafe { AVVideoCodecTypeH264 } as &AnyObject, &*w as &AnyObject, &*h as &AnyObject, &*in_order as &AnyObject],
    );
    let input: Retained<AnyObject> =
        unsafe { msg_send![input_class, assetWriterInputWithMediaType: AVMediaTypeVideo, outputSettings: &*settings] };
    unsafe {
        let _: () = msg_send![&*input, setExpectsMediaDataInRealTime: true];
    }
    let format = NSNumber::new_u32(PIXEL_FORMAT_BGRA);
    let pixel_keys =
        unsafe { [ns_key(&kCVPixelBufferPixelFormatTypeKey), ns_key(&kCVPixelBufferWidthKey), ns_key(&kCVPixelBufferHeightKey)] };
    let attributes = NSDictionary::from_slices(&pixel_keys, &[&*format as &AnyObject, &*w as &AnyObject, &*h as &AnyObject]);
    let adaptor: Retained<AnyObject> = unsafe {
        msg_send![adaptor_class, assetWriterInputPixelBufferAdaptorWithAssetWriterInput: &*input, sourcePixelBufferAttributes: &*attributes]
    };
    let can_add: bool = unsafe { msg_send![&*writer, canAddInput: &*input] };
    if !can_add {
        return Err("the video writer refused the H.264 input".to_string());
    }
    unsafe {
        let _: () = msg_send![&*writer, addInput: &*input];
    }
    unsafe { send_time(&writer, sel!(setMovieFragmentInterval:), CMTime::millis(FRAGMENT_MS)) };
    let started: bool = unsafe { msg_send![&*writer, startWriting] };
    if !started {
        return Err(writer_error(&writer).unwrap_or_else(|| "the video writer did not start".to_string()));
    }
    unsafe { send_time(&writer, sel!(startSessionAtSourceTime:), kCMTimeZero) };
    Ok(Writer { writer, input, adaptor })
}

fn writer_error(writer: &AnyObject) -> Option<String> {
    let error: Option<Retained<NSError>> = unsafe { msg_send![writer, error] };
    error.map(|error| error_message(&error))
}

pub(crate) fn resolve(wanted: VideoFormat) -> Result<VideoFormat, String> {
    if wanted == VideoFormat::Webm { Err("WebM is not encoded on this platform".to_string()) } else { Ok(wanted) }
}

pub(crate) fn start(options: RecorderOptions) -> Result<u32, String> {
    resolve(options.format)?;
    let width = even(options.width);
    let height = even(options.height);
    if let Some(parent) = options.path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    if options.path.exists() {
        std::fs::remove_file(&options.path).map_err(|error| format!("cannot replace {}: {error}", options.path.display()))?;
    }
    let (writer, frames_dir) = match options.format {
        VideoFormat::Mp4 | VideoFormat::Webm => (Some(make_writer(&options.path, width, height)?), None),
        VideoFormat::Gif => {
            let dir = options.path.with_extension("frames");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
            (None, Some(dir))
        }
    };
    let id = NEXT.get() + 1;
    NEXT.set(id);
    let recorder = Recorder {
        format: options.format,
        width,
        height,
        frame_ms: 1000 / u64::from(options.fps.max(1)),
        path: options.path,
        writer,
        frames_dir,
        gif_frames: Vec::new(),
        frames: 0,
        last_hash: None,
        last_pts: None,
        last_image: None,
        last_buffer: None,
        busy: None,
        shots: 0,
    };
    RECORDERS.with_borrow_mut(|recorders| recorders.insert(id, recorder));
    Ok(id)
}

fn hash(data: *const u8, bytes_per_row: usize, height: usize) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    if data.is_null() {
        return hash;
    }
    let total = bytes_per_row * height;
    let mut offset = 0;
    while offset + 4 <= total {
        let word = unsafe { std::ptr::read_unaligned(data.add(offset).cast::<u32>()) };
        hash ^= u64::from(word);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        offset += HASH_STRIDE * 4;
    }
    hash
}

fn draw_into(
    data: *mut c_void,
    bytes_per_row: usize,
    width: usize,
    height: usize,
    page: CGImageRef,
    overlay: &Overlay,
) -> Option<CGContextRef> {
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        let context = CGBitmapContextCreate(data, width, height, 8, bytes_per_row, space, BITMAP_PREMULTIPLIED_FIRST_LITTLE);
        CGColorSpaceRelease(space);
        if context.is_null() {
            return None;
        }
        compose(context, width as f64, height as f64, page, overlay);
        Some(context)
    }
}

fn write_image(image: CGImageRef, path: &Path, uti: &str, quality: Option<f64>) -> bool {
    let url = file_url(path);
    let kind = ns(uti);
    unsafe {
        let destination = CGImageDestinationCreateWithURL(as_cf(&*url), as_cf(&*kind), 1, std::ptr::null());
        if destination.is_null() {
            return false;
        }
        let properties = quality.map(|quality| {
            let value = NSNumber::new_f64(quality);
            NSDictionary::from_slices(&[ns_key(&kCGImageDestinationLossyCompressionQuality)], &[&*value as &AnyObject])
        });
        let props = properties.as_deref().map_or(std::ptr::null(), as_cf);
        CGImageDestinationAddImage(destination, image, props);
        let ok = CGImageDestinationFinalize(destination);
        CFRelease(destination.cast_const());
        ok
    }
}

enum Captured {
    Skipped,
    Appended,
}

fn capture(id: u32, page: CGImageRef, overlay: &Overlay, pts_ms: u64, skip_unchanged: bool) -> Result<Captured, String> {
    RECORDERS.with_borrow_mut(|recorders| {
        let recorder = recorders.get_mut(&id).ok_or("the recording is not running")?;
        let pts = match recorder.last_pts {
            Some(last) if pts_ms <= last => last + 1,
            _ => pts_ms,
        };
        let (width, height) = (recorder.width, recorder.height);
        match recorder.format {
            VideoFormat::Mp4 | VideoFormat::Webm => {
                let writer = recorder.writer.as_ref().ok_or("the video writer is gone")?;
                let ready: bool = unsafe { msg_send![&*writer.input, isReadyForMoreMediaData] };
                if !ready {
                    return Ok(Captured::Skipped);
                }
                let mut buffer: CVPixelBufferRef = std::ptr::null_mut();
                unsafe {
                    let pool = pixel_pool(&writer.adaptor);
                    let status = if pool.is_null() {
                        CVPixelBufferCreate(std::ptr::null(), width, height, PIXEL_FORMAT_BGRA, std::ptr::null(), &raw mut buffer)
                    } else {
                        CVPixelBufferPoolCreatePixelBuffer(std::ptr::null(), pool, &raw mut buffer)
                    };
                    if status != 0 || buffer.is_null() {
                        return Err(format!("no pixel buffer for the frame ({status})"));
                    }
                    if CVPixelBufferLockBaseAddress(buffer, 0) != 0 {
                        CVPixelBufferRelease(buffer);
                        return Err("the frame buffer could not be locked".to_string());
                    }
                    let base = CVPixelBufferGetBaseAddress(buffer);
                    let row = CVPixelBufferGetBytesPerRow(buffer);
                    let context = if base.is_null() { None } else { draw_into(base, row, width, height, page, overlay) };
                    let drawn = context.is_some();
                    if let Some(context) = context {
                        CGContextRelease(context);
                    }
                    let digest = hash(base.cast(), row, height);
                    CVPixelBufferUnlockBaseAddress(buffer, 0);
                    if !drawn || (skip_unchanged && recorder.last_hash == Some(digest)) {
                        CVPixelBufferRelease(buffer);
                        return if drawn { Ok(Captured::Skipped) } else { Err("the frame could not be drawn".to_string()) };
                    }
                    let appended = append_pixels(&writer.adaptor, buffer, CMTime::millis(pts));
                    if !appended {
                        CVPixelBufferRelease(buffer);
                        return Err(writer_error(&writer.writer).unwrap_or_else(|| "the frame was not appended".to_string()));
                    }
                    recorder.last_buffer = PixelBuffer::keep(buffer);
                    CVPixelBufferRelease(buffer);
                    recorder.last_hash = Some(digest);
                }
            }
            VideoFormat::Gif => {
                let row = width * 4;
                let context = draw_into(std::ptr::null_mut(), row, width, height, page, overlay).ok_or("the frame could not be drawn")?;
                let digest = unsafe { hash(CGBitmapContextGetData(context).cast(), CGBitmapContextGetBytesPerRow(context), height) };
                if skip_unchanged && recorder.last_hash == Some(digest) {
                    unsafe { CGContextRelease(context) };
                    return Ok(Captured::Skipped);
                }
                let image = Image(unsafe { CGBitmapContextCreateImage(context) });
                unsafe { CGContextRelease(context) };
                let dir = recorder.frames_dir.clone().ok_or("the frame folder is gone")?;
                let path = dir.join(format!("frame-{:06}.png", recorder.frames));
                if !write_image(image.0, &path, "public.png", None) {
                    return Err("the GIF frame could not be written".to_string());
                }
                recorder.gif_frames.push((path, pts));
                recorder.last_hash = Some(digest);
                recorder.last_image = Some(image);
            }
        }
        recorder.frames += 1;
        recorder.last_pts = Some(pts);
        Ok(Captured::Appended)
    })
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

pub(crate) fn frame(
    mtm: MainThreadMarker,
    id: u32,
    view: &WKWebView,
    overlay: Overlay,
    pts_ms: u64,
    skip_unchanged: bool,
    reply: Reply<bool>,
) {
    let shot = RECORDERS.with_borrow_mut(|recorders| match recorders.get_mut(&id) {
        Some(recorder) if recorder.busy.is_some() => Some(None),
        Some(recorder) => {
            recorder.shots += 1;
            recorder.busy = Some(recorder.shots);
            Some(Some(recorder.shots))
        }
        None => None,
    });
    let shot = match shot {
        None => return fail_later(reply, "the recording is not running"),
        Some(None) => {
            crate::macos::runtime::schedule(move |app| reply(app, Ok(false)));
            return;
        }
        Some(Some(shot)) => shot,
    };
    let pending = Pending::new(mtm, reply, FRAME_TIMEOUT);
    dispatch::after(mtm, FRAME_TIMEOUT, move || release(id, shot));
    let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
    let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let result = match (unsafe { image.as_ref() }, unsafe { error.as_ref() }) {
            (_, Some(error)) => Err(error_message(error)),
            (Some(image), None) => {
                let object: &AnyObject = image;
                let page = unsafe { cg_image_of(object) };
                capture(id, page, &overlay, pts_ms, skip_unchanged).map(|captured| matches!(captured, Captured::Appended))
            }
            (None, None) => Err("snapshot returned no image".to_string()),
        };
        release(id, shot);
        pending.settle(result);
    });
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &block) };
}

fn write_gif(recorder: &Recorder) -> Result<(), String> {
    let url = file_url(&recorder.path);
    let kind = ns("com.compuserve.gif");
    let count = recorder.gif_frames.len();
    if count == 0 {
        return Err("no frames were recorded".to_string());
    }
    unsafe {
        let destination = CGImageDestinationCreateWithURL(as_cf(&*url), as_cf(&*kind), count, std::ptr::null());
        if destination.is_null() {
            return Err("the GIF could not be created".to_string());
        }
        let zero = NSNumber::new_u32(0);
        let looping = NSDictionary::from_slices(&[ns_key(&kCGImagePropertyGIFLoopCount)], &[&*zero as &AnyObject]);
        let file_props = NSDictionary::from_slices(&[ns_key(&kCGImagePropertyGIFDictionary)], &[&*looping as &AnyObject]);
        CGImageDestinationSetProperties(destination, as_cf(&*file_props));
        for (index, (path, pts)) in recorder.gif_frames.iter().enumerate() {
            let next = recorder.gif_frames.get(index + 1).map_or(pts + recorder.frame_ms, |(_, next)| *next);
            let delay = NSNumber::new_f64((next.saturating_sub(*pts) as f64 / 1000.0).max(0.02));
            let frame = NSDictionary::from_slices(
                &[ns_key(&kCGImagePropertyGIFDelayTime), ns_key(&kCGImagePropertyGIFUnclampedDelayTime)],
                &[&*delay as &AnyObject, &*delay as &AnyObject],
            );
            let frame_props = NSDictionary::from_slices(&[ns_key(&kCGImagePropertyGIFDictionary)], &[&*frame as &AnyObject]);
            let source_url = file_url(path);
            let source = CGImageSourceCreateWithURL(as_cf(&*source_url), std::ptr::null());
            if source.is_null() {
                continue;
            }
            let image = CGImageSourceCreateImageAtIndex(source, 0, std::ptr::null());
            CFRelease(source.cast_const());
            if image.is_null() {
                continue;
            }
            CGImageDestinationAddImage(destination, image, as_cf(&*frame_props));
            CGImageRelease(image);
        }
        let ok = CGImageDestinationFinalize(destination);
        CFRelease(destination.cast_const());
        if ok { Ok(()) } else { Err("the GIF could not be finalized".to_string()) }
    }
}

fn summary(recorder: &Recorder, poster: Option<PathBuf>) -> RecordingSummary {
    let poster = poster.filter(|path| match (&recorder.last_buffer, &recorder.last_image) {
        (Some(buffer), _) => buffer.write_jpeg(recorder.width, recorder.height, path),
        (None, Some(image)) => !image.0.is_null() && write_image(image.0, path, "public.jpeg", Some(0.8)),
        (None, None) => false,
    });
    let bytes = std::fs::metadata(&recorder.path).map(|meta| meta.len()).unwrap_or(0);
    RecordingSummary { frames: recorder.frames, bytes, poster }
}

enum Closing {
    Writing,
    Done,
    Failed(String),
    Stalled,
}

fn closing(recorder: &Recorder, stall: &mut Stall<u64>) -> Closing {
    let Some(writer) = recorder.writer.as_ref() else {
        return Closing::Failed("the video writer is gone".to_string());
    };
    let status: isize = unsafe { msg_send![&*writer.writer, status] };
    match status {
        WRITER_COMPLETED => Closing::Done,
        WRITER_FAILED => Closing::Failed(writer_error(&writer.writer).unwrap_or_else(|| "the video could not be finished".to_string())),
        _ if stall.stopped(file_length(&recorder.path), FINISH_POLL) => Closing::Stalled,
        _ => Closing::Writing,
    }
}

fn await_writer(
    mtm: MainThreadMarker,
    recorder: Recorder,
    poster: Option<PathBuf>,
    pending: Pending<RecordingSummary>,
    mut stall: Stall<u64>,
) {
    match closing(&recorder, &mut stall) {
        Closing::Writing => dispatch::after(mtm, FINISH_POLL, move || await_writer(mtm, recorder, poster, pending, stall)),
        Closing::Done => pending.settle(Ok(summary(&recorder, poster))),
        Closing::Failed(error) => pending.settle(Err(error)),
        Closing::Stalled => {
            pending.settle(Err(stalled(&recorder.path)));
            std::mem::forget(recorder);
        }
    }
}

fn close(recorder: &Recorder, writer: &Writer) {
    let end = recorder.last_pts.unwrap_or(0) + recorder.frame_ms;
    let done = RcBlock::new(|| {});
    unsafe {
        let _: () = msg_send![&*writer.input, markAsFinished];
        send_time(&writer.writer, sel!(endSessionAtSourceTime:), CMTime::millis(end));
        let _: () = msg_send![&*writer.writer, finishWritingWithCompletionHandler: &*done];
    }
}

pub(crate) fn finish(mtm: MainThreadMarker, id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
    let Some(recorder) = RECORDERS.with_borrow_mut(|recorders| recorders.remove(&id)) else {
        return fail_later(reply, "the recording is not running");
    };
    let pending = Pending::new(mtm, reply, FINISH_TIMEOUT + Duration::from_secs(5));
    match recorder.format {
        VideoFormat::Gif => {
            let result = write_gif(&recorder).map(|()| summary(&recorder, poster));
            if let Some(dir) = &recorder.frames_dir {
                let _ = std::fs::remove_dir_all(dir);
            }
            pending.settle(result);
        }
        VideoFormat::Mp4 | VideoFormat::Webm => {
            let Some(writer) = recorder.writer.as_ref() else {
                pending.settle(Err("the video writer is gone".to_string()));
                return;
            };
            if recorder.frames == 0 {
                unsafe {
                    let _: () = msg_send![&*writer.writer, cancelWriting];
                }
                let _ = std::fs::remove_file(&recorder.path);
                pending.settle(Err("no frames were recorded".to_string()));
                return;
            }
            close(&recorder, writer);
            await_writer(mtm, recorder, poster, pending, Stall::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie_ms(path: &Path) -> u64 {
        let file = std::fs::read(path).expect("video file");
        let header = file.windows(4).rposition(|name| name == b"mvhd").expect("movie header") + 4;
        assert_eq!(file[header], 0, "the movie header is version 0");
        let number = |at: usize| u64::from(u32::from_be_bytes(file[header + at..header + at + 4].try_into().expect("four bytes")));
        number(16) * 1000 / number(12)
    }

    fn page() -> Image {
        unsafe {
            let space = CGColorSpaceCreateDeviceRGB();
            let context = CGBitmapContextCreate(std::ptr::null_mut(), 64, 64, 8, 256, space, BITMAP_PREMULTIPLIED_FIRST_LITTLE);
            CGColorSpaceRelease(space);
            let image = Image(CGBitmapContextCreateImage(context));
            CGContextRelease(context);
            image
        }
    }

    fn recorded(path: &Path, moments: &[u64]) -> Recorder {
        let options = RecorderOptions { path: path.to_owned(), format: VideoFormat::Mp4, width: 64, height: 64, fps: 10 };
        let id = start(options).expect("recorder");
        let page = page();
        for pts in moments {
            let captured = (0..200).any(|_| {
                let done = matches!(capture(id, page.0, &Overlay::default(), *pts, false), Ok(Captured::Appended));
                if !done {
                    std::thread::sleep(Duration::from_millis(10));
                }
                done
            });
            assert!(captured, "the frame at {pts} ms was not taken");
        }
        RECORDERS.with_borrow_mut(|recorders| recorders.remove(&id)).expect("recorder")
    }

    #[test]
    fn a_writer_that_never_ends_is_given_up_and_its_file_stays() {
        let path = std::env::temp_dir().join(format!("orbweave-hung-writer-{}.mp4", std::process::id()));
        let recorder = recorded(&path, &[0, 600, 1200, 1800, 2400, 3000]);
        let mut stall = Stall::new();
        let given_up = (0..2000).any(|_| {
            std::thread::sleep(Duration::from_millis(1));
            matches!(closing(&recorder, &mut stall), Closing::Stalled)
        });
        assert!(given_up, "a writer that is still writing was waited for");
        std::mem::forget(recorder);
        let kept = path.exists();
        let _ = std::fs::remove_file(&path);
        assert!(kept, "the recording was not kept");
    }

    #[test]
    fn a_slow_last_frame_does_not_stretch_the_video() {
        let path = std::env::temp_dir().join(format!("orbweave-slow-frames-{}.mp4", std::process::id()));
        let recorder = recorded(&path, &[0, 600, 1200]);
        let writer = recorder.writer.as_ref().expect("writer");
        close(&recorder, writer);
        let completed = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            let status: isize = unsafe { msg_send![&*writer.writer, status] };
            status == WRITER_COMPLETED
        });
        assert!(completed, "{:?}", writer_error(&writer.writer));
        let length = movie_ms(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(length, 1300);
    }
}
