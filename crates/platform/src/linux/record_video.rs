use std::ffi::{CString, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::super::ffi::{FALSE, GError, GValue, Ptr, borrowed, cstring};
use super::ffi::gst::*;
use super::ffi::{FLOW_OK, G_TYPE_STRING, MESSAGE_EOS, MESSAGE_ERROR, STATE_CHANGE_FAILURE, STATE_NULL, STATE_PLAYING};
use crate::overlay_layout::Bitmap;
use crate::slices::env::VideoFormat;

pub(crate) const PATIENCE: Duration = Duration::from_secs(5);
const PROGRESS_POLL: Duration = Duration::from_millis(250);
const PROBE_SIDE: usize = 64;
const QUEUED_FRAMES: u64 = 2;

const NO_ENCODER: &str = "GStreamer has no video encoder; install gstreamer1.0-plugins-good for WebM or gstreamer1.0-plugins-ugly for MP4 (gst-plugins-good and gst-plugins-ugly on Arch, gstreamer1-plugins-good on Fedora)";
const NO_WEBM: &str =
    "GStreamer has no VP9 or VP8 encoder; install gstreamer1.0-plugins-good (gst-plugins-good on Arch, gstreamer1-plugins-good on Fedora)";
const NO_GSTREAMER: &str = "GStreamer could not be loaded; install gstreamer1.0-plugins-base and gstreamer1.0-plugins-good";

pub(crate) struct Codec {
    pub(crate) format: VideoFormat,
    chain: &'static str,
}

const CODECS: [Codec; 4] = [
    Codec {
        format: VideoFormat::Mp4,
        chain: "x264enc speed-preset=veryfast pass=qual quantizer=21 key-int-max=150 bframes=0 ! video/x-h264,profile=high ! mp4mux fragment-duration=1000 fragment-mode=first-moov-then-finalise",
    },
    Codec {
        format: VideoFormat::Mp4,
        chain: "openh264enc rate-control=bitrate bitrate=8000000 max-bitrate=16000000 enable-frame-skip=false gop-size=150 ! h264parse ! mp4mux fragment-duration=1000 fragment-mode=first-moov-then-finalise",
    },
    Codec {
        format: VideoFormat::Webm,
        chain: "vp9enc deadline=1 cpu-used=8 threads=4 row-mt=true tile-columns=2 lag-in-frames=0 end-usage=cq cq-level=24 target-bitrate=8000000 keyframe-max-dist=150 timebase=1/1000 ! webmmux",
    },
    Codec {
        format: VideoFormat::Webm,
        chain: "vp8enc deadline=1 cpu-used=8 threads=4 lag-in-frames=0 end-usage=cq cq-level=24 target-bitrate=8000000 keyframe-max-dist=150 timebase=1/1000 ! webmmux",
    },
];

fn take_error(error: *mut GError) -> String {
    if error.is_null() {
        return "unknown error".to_string();
    }
    let message = borrowed(unsafe { (*error).message });
    unsafe { g_error_free(error) };
    message
}

#[derive(Clone, Copy)]
pub(crate) enum PluginScan {
    InChildProcess,
    InThisProcess,
}

pub(crate) fn start_gstreamer(scan: PluginScan) -> Result<(), String> {
    static STARTED: Mutex<bool> = Mutex::new(false);
    let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    if *started {
        unsafe { gst_update_registry() };
        return Ok(());
    }
    load().map_err(|error| format!("{NO_GSTREAMER} ({error})"))?;
    let mut error: *mut GError = std::ptr::null_mut();
    let ready = unsafe {
        gst_registry_fork_set_enabled(c_int::from(matches!(scan, PluginScan::InChildProcess)));
        gst_init_check(std::ptr::null_mut(), std::ptr::null_mut(), &mut error)
    };
    if ready == FALSE {
        return Err(format!("GStreamer could not start: {}", take_error(error)));
    }
    *started = true;
    Ok(())
}

pub(crate) fn codec(index: usize) -> Option<&'static Codec> {
    CODECS.get(index)
}

fn works(codec: &Codec) -> bool {
    let mut frame = Bitmap::default();
    frame.resize(PROBE_SIDE, PROBE_SIDE);
    Encoder::open(codec, PROBE_SIDE, PROBE_SIDE, 15, Path::new("/dev/null"))
        .and_then(|encoder| {
            encoder.push(&frame, 0)?;
            encoder.finish(PATIENCE)
        })
        .is_ok()
}

pub(crate) fn find_encoder(webm_only: bool) -> Result<usize, String> {
    start_gstreamer(PluginScan::InChildProcess)?;
    let wanted = |codec: &Codec| !webm_only || codec.format == VideoFormat::Webm;
    let missing = if webm_only { NO_WEBM } else { NO_ENCODER };
    CODECS.iter().position(|codec| wanted(codec) && works(codec)).ok_or_else(|| missing.to_string())
}

pub(crate) struct Encoder {
    pipeline: Ptr,
    source: Ptr,
    bus: Ptr,
    path: PathBuf,
    frame_bytes: u64,
    frame_time: u64,
}

unsafe impl Send for Encoder {}

fn child(pipeline: Ptr, name: &std::ffi::CStr) -> Ptr {
    unsafe { gst_bin_get_by_name(pipeline, name.as_ptr()) }
}

fn set_location(sink: Ptr, path: &Path) -> Result<(), String> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
    let mut value = GValue::zeroed();
    unsafe {
        g_value_init(&mut value, G_TYPE_STRING);
        g_value_set_string(&mut value, path.as_ptr());
        g_object_set_property(sink, c"location".as_ptr(), &value);
        g_value_unset(&mut value);
    }
    Ok(())
}

impl Encoder {
    pub(crate) fn open(codec: &Codec, width: usize, height: usize, fps: u32, path: &Path) -> Result<Self, String> {
        let description = cstring(&format!(
            "appsrc name=source format=time caps=video/x-raw,format=BGRx,width={width},height={height},framerate={fps}/1 ! videoconvert ! video/x-raw,format=I420 ! {} ! filesink name=sink buffer-mode=unbuffered",
            codec.chain
        ));
        let mut error: *mut GError = std::ptr::null_mut();
        let pipeline = unsafe { gst_parse_launch(description.as_ptr(), &mut error) };
        if !error.is_null() {
            if !pipeline.is_null() {
                unsafe { gst_object_unref(pipeline) };
            }
            return Err(take_error(error));
        }
        let encoder = Self {
            pipeline,
            source: child(pipeline, c"source"),
            bus: unsafe { gst_element_get_bus(pipeline) },
            path: path.to_owned(),
            frame_bytes: (width * height * 4) as u64,
            frame_time: 1_000_000_000 / u64::from(fps.max(1)),
        };
        let sink = child(pipeline, c"sink");
        let located = set_location(sink, path);
        unsafe { gst_object_unref(sink) };
        located?;
        if unsafe { gst_element_set_state(pipeline, STATE_PLAYING) } == STATE_CHANGE_FAILURE {
            encoder.check()?;
            return Err("the video encoder did not start".to_string());
        }
        Ok(encoder)
    }

    fn wait(&self, timeout: Duration, kinds: c_int) -> Result<bool, String> {
        let nanos = u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX);
        let message = unsafe { gst_bus_timed_pop_filtered(self.bus, nanos, kinds) };
        if message.is_null() {
            return Ok(false);
        }
        let failed = unsafe { (*message).kind } == MESSAGE_ERROR;
        let (mut error, mut debug) = (std::ptr::null_mut(), std::ptr::null_mut());
        if failed {
            unsafe {
                gst_message_parse_error(message, &mut error, &mut debug);
                g_free(debug.cast());
            }
        }
        unsafe { gst_mini_object_unref(message.cast()) };
        if failed { Err(take_error(error)) } else { Ok(true) }
    }

    fn check(&self) -> Result<(), String> {
        self.wait(Duration::ZERO, MESSAGE_ERROR).map(|_| ())
    }

    fn queued_bytes(&self) -> u64 {
        unsafe { gst_app_src_get_current_level_bytes(self.source) }
    }

    pub(crate) fn ready(&self) -> Result<bool, String> {
        self.check()?;
        Ok(self.queued_bytes() < self.frame_bytes * QUEUED_FRAMES)
    }

    pub(crate) fn push(&self, frame: &Bitmap, pts_ms: u64) -> Result<(), String> {
        let size = frame.pixels.len() * 4;
        let flow = unsafe {
            let buffer = gst_buffer_new_allocate(std::ptr::null_mut(), size, std::ptr::null_mut());
            if buffer.is_null() {
                return Err("no memory for the video frame".to_string());
            }
            gst_buffer_fill(buffer, 0, frame.pixels.as_ptr().cast(), size);
            (*buffer).pts = pts_ms * 1_000_000;
            (*buffer).dts = (*buffer).pts;
            (*buffer).duration = self.frame_time;
            gst_app_src_push_buffer(self.source, buffer)
        };
        self.check()?;
        if flow == FLOW_OK { Ok(()) } else { Err("the frame was not appended".to_string()) }
    }

    fn progress(&self) -> (u64, u64) {
        (self.queued_bytes(), std::fs::metadata(&self.path).map_or(0, |file| file.len()))
    }

    fn reach_end(&self, patience: Duration) -> Result<(), String> {
        unsafe { gst_app_src_end_of_stream(self.source) };
        let (mut seen, mut since) = (self.progress(), Instant::now());
        while !self.wait(PROGRESS_POLL, MESSAGE_EOS | MESSAGE_ERROR)? {
            let now = self.progress();
            if now != seen {
                (seen, since) = (now, Instant::now());
            } else if since.elapsed() >= patience {
                return Err(stalled(&self.path));
            }
        }
        Ok(())
    }

    pub(crate) fn finish(self, patience: Duration) -> Result<(), String> {
        let ended = self.reach_end(patience);
        if ended.is_err() {
            std::thread::spawn(move || drop(self));
        }
        ended
    }
}

pub(crate) fn stalled(path: &Path) -> String {
    format!("the video encoder stopped answering; what it had written until then is kept in {}", path.display())
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            gst_element_set_state(self.pipeline, STATE_NULL);
            gst_object_unref(self.source);
            gst_object_unref(self.bus);
            gst_object_unref(self.pipeline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ffi::gst_probe;
    use super::*;

    const FORMAT_TIME: c_int = 3;
    const LIMIT: Duration = Duration::from_secs(30);

    fn play(path: &Path, width: usize, height: usize) -> Encoder {
        gst_probe::load().unwrap();
        let description =
            cstring(&format!("filesrc name=file ! decodebin ! video/x-raw,width={width},height={height} ! fakesink name=sink sync=false"));
        let mut error: *mut GError = std::ptr::null_mut();
        let pipeline = unsafe { gst_parse_launch(description.as_ptr(), &mut error) };
        assert!(error.is_null(), "{}", take_error(error));
        let file = child(pipeline, c"file");
        set_location(file, path).unwrap();
        let bus = unsafe { gst_element_get_bus(pipeline) };
        let player = Encoder { pipeline, source: file, bus, path: path.to_owned(), frame_bytes: 0, frame_time: 0 };
        unsafe { gst_element_set_state(pipeline, STATE_PLAYING) };
        assert_eq!(player.wait(LIMIT, MESSAGE_EOS | MESSAGE_ERROR), Ok(true), "{}", path.display());
        player
    }

    fn duration_ms(path: &Path, width: usize, height: usize) -> i64 {
        let player = play(path, width, height);
        let mut duration = 0;
        assert_ne!(unsafe { gst_probe::gst_element_query_duration(player.pipeline, FORMAT_TIME, &mut duration) }, FALSE);
        duration / 1_000_000
    }

    fn hold(encoder: &Encoder, micros: &std::ffi::CStr) {
        gst_probe::load().unwrap();
        let held = child(encoder.pipeline, c"held");
        unsafe {
            gst_probe::gst_util_set_object_arg(held, c"sleep-time".as_ptr(), micros.as_ptr());
            gst_object_unref(held);
        }
    }

    #[test]
    fn an_encoder_that_hangs_late_ends_soon_and_keeps_what_it_wrote() {
        start_gstreamer(PluginScan::InChildProcess).unwrap();
        for (index, codec) in CODECS.iter().enumerate().filter(|(_, codec)| works(codec)) {
            let chain: &'static str = codec.chain.replacen(" ! ", " ! identity name=held ! ", 1).leak();
            let path = std::env::temp_dir().join(format!("orbweave held video {index} {}", std::process::id()));
            let encoder = Encoder::open(&Codec { format: codec.format, chain }, 320, 200, 10, &path).unwrap();
            let mut frame = Bitmap::default();
            frame.resize(320, 200);
            for step in 0..100 {
                if step == 90 {
                    while encoder.queued_bytes() > 0 {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    hold(&encoder, c"60000000");
                }
                frame.pixels.fill(0xff00_0000 + step);
                encoder.push(&frame, u64::from(step) * 100).unwrap();
            }
            let asked = Instant::now();
            let answer = encoder.finish(Duration::from_secs(1));
            assert!(asked.elapsed() < Duration::from_secs(10), "{}: {:?}", codec.chain, asked.elapsed());
            assert_eq!(answer, Err(stalled(&path)), "{}", codec.chain);
            assert!(std::fs::metadata(&path).unwrap().len() > 0, "{}", codec.chain);
            drop(play(&path, 320, 200));
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn every_installed_codec_writes_a_file_that_decodes() {
        start_gstreamer(PluginScan::InChildProcess).unwrap();
        let mut decoded = 0;
        for (index, codec) in CODECS.iter().enumerate().filter(|(_, codec)| works(codec)) {
            let path = std::env::temp_dir().join(format!("orbweave video \"{index}\" {}", std::process::id()));
            let encoder = Encoder::open(codec, 320, 200, 10, &path).unwrap();
            let mut frame = Bitmap::default();
            frame.resize(320, 200);
            for (step, pts) in [0, 100, 215, 600, 1000, 1400].into_iter().enumerate() {
                frame.pixels.fill(0xff00_0000 + step as u32 * 30);
                while !encoder.ready().unwrap() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                encoder.push(&frame, pts).unwrap();
            }
            encoder.finish(LIMIT).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let is_webm = bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]);
            assert_eq!(is_webm, codec.format == VideoFormat::Webm, "{}", codec.chain);
            assert_eq!(&bytes[4..8] == b"ftyp", codec.format == VideoFormat::Mp4, "{}", codec.chain);
            let duration = duration_ms(&path, 320, 200);
            std::fs::remove_file(&path).unwrap();
            assert!((1480..=1520).contains(&duration), "{}: {duration} ms", codec.chain);
            decoded += 1;
        }
        assert!(decoded > 0, "{NO_ENCODER}");
    }

    #[test]
    fn a_file_that_cannot_be_written_is_an_error() {
        let codec = codec(find_encoder(false).unwrap()).unwrap();
        assert_eq!(super::codec(find_encoder(true).unwrap()).unwrap().format, VideoFormat::Webm);
        assert!(Encoder::open(codec, 64, 64, 10, Path::new("/nonexistent/video")).is_err());
    }
}
