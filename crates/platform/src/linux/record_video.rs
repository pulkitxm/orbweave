use std::ffi::{CString, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::super::ffi::{FALSE, GError, GValue, Ptr, cstring, g_free, g_value_init, g_value_unset, take_error};
use super::ffi::gst::*;
use super::ffi::{FLOW_OK, G_TYPE_STRING, MESSAGE_EOS, MESSAGE_ERROR, STATE_CHANGE_FAILURE, STATE_NULL, STATE_PLAYING};
use crate::overlay_layout::Bitmap;
use crate::slices::env::VideoFormat;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_SIDE: usize = 64;
const QUEUED_FRAMES: u64 = 2;

const NO_ENCODER: &str = "GStreamer has no video encoder; install gstreamer1.0-plugins-good for WebM or gstreamer1.0-plugins-ugly for MP4 (gst-plugins-good and gst-plugins-ugly on Arch, gstreamer1-plugins-good on Fedora)";
const NO_WEBM: &str =
    "GStreamer has no VP9 or VP8 encoder; install gstreamer1.0-plugins-good (gst-plugins-good on Arch, gstreamer1-plugins-good on Fedora)";
const NO_GSTREAMER: &str = "GStreamer could not be loaded; install gstreamer1.0-plugins-base and gstreamer1.0-plugins-good";

pub(crate) struct Codec {
    format: VideoFormat,
    chain: &'static str,
}

const CODECS: [Codec; 4] = [
    Codec {
        format: VideoFormat::Mp4,
        chain: "x264enc speed-preset=veryfast pass=qual quantizer=21 key-int-max=150 bframes=0 ! video/x-h264,profile=high ! mp4mux",
    },
    Codec {
        format: VideoFormat::Mp4,
        chain: "openh264enc rate-control=bitrate bitrate=8000000 max-bitrate=16000000 enable-frame-skip=false gop-size=150 ! h264parse ! mp4mux",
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

static LOADED: OnceLock<()> = OnceLock::new();
static USABLE: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn start_gstreamer() -> Result<(), String> {
    if LOADED.get().is_some() {
        return Ok(());
    }
    load().map_err(|error| format!("{NO_GSTREAMER} ({error})"))?;
    let mut error: *mut GError = std::ptr::null_mut();
    if unsafe { gst_init_check(std::ptr::null_mut(), std::ptr::null_mut(), &mut error) } == FALSE {
        return Err(format!("GStreamer could not start: {}", take_error(error)));
    }
    let _ = LOADED.set(());
    Ok(())
}

pub(crate) fn codec(format: VideoFormat) -> Result<Option<&'static Codec>, String> {
    let mut usable = USABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(index) = usable.iter().find(|index| CODECS[**index].format == format) {
        return Ok(Some(&CODECS[*index]));
    }
    start_gstreamer()?;
    unsafe { gst_update_registry() };
    let found = CODECS.iter().position(|codec| codec.format == format && works(codec));
    usable.extend(found);
    Ok(found.map(|index| &CODECS[index]))
}

fn works(codec: &Codec) -> bool {
    let mut frame = Bitmap::default();
    frame.resize(PROBE_SIDE, PROBE_SIDE);
    Encoder::open(codec, PROBE_SIDE, PROBE_SIDE, 15, Path::new("/dev/null"))
        .and_then(|encoder| {
            encoder.push(&frame, 0)?;
            encoder.finish(PROBE_TIMEOUT)
        })
        .is_ok()
}

pub(crate) fn resolve(wanted: VideoFormat) -> Result<VideoFormat, String> {
    match wanted {
        VideoFormat::Gif => Ok(VideoFormat::Gif),
        VideoFormat::Webm => codec(VideoFormat::Webm)?.map(|codec| codec.format).ok_or_else(|| NO_WEBM.to_string()),
        VideoFormat::Mp4 => match codec(VideoFormat::Mp4)? {
            Some(codec) => Ok(codec.format),
            None => codec(VideoFormat::Webm)?.map(|codec| codec.format).ok_or_else(|| NO_ENCODER.to_string()),
        },
    }
}

pub(crate) struct Encoder {
    pipeline: Ptr,
    source: Ptr,
    bus: Ptr,
    frame_bytes: u64,
    frame_time: u64,
}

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
            "appsrc name=source format=time caps=video/x-raw,format=BGRx,width={width},height={height},framerate={fps}/1 ! videoconvert ! video/x-raw,format=I420 ! {} ! filesink name=sink",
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

    pub(crate) fn ready(&self) -> Result<bool, String> {
        self.check()?;
        Ok(unsafe { gst_app_src_get_current_level_bytes(self.source) } < self.frame_bytes * QUEUED_FRAMES)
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

    pub(crate) fn finish(self, timeout: Duration) -> Result<(), String> {
        unsafe { gst_app_src_end_of_stream(self.source) };
        if self.wait(timeout, MESSAGE_EOS | MESSAGE_ERROR)? { Ok(()) } else { Err("the video took too long to finish".to_string()) }
    }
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

    fn duration_ms(path: &Path, width: usize, height: usize) -> i64 {
        gst_probe::load().unwrap();
        let description =
            cstring(&format!("filesrc name=file ! decodebin ! video/x-raw,width={width},height={height} ! fakesink name=sink sync=false"));
        let mut error: *mut GError = std::ptr::null_mut();
        let pipeline = unsafe { gst_parse_launch(description.as_ptr(), &mut error) };
        assert!(error.is_null(), "{}", take_error(error));
        let file = child(pipeline, c"file");
        set_location(file, path).unwrap();
        let bus = unsafe { gst_element_get_bus(pipeline) };
        let player = Encoder { pipeline, source: file, bus, frame_bytes: 0, frame_time: 0 };
        unsafe { gst_element_set_state(pipeline, STATE_PLAYING) };
        assert_eq!(player.wait(LIMIT, MESSAGE_EOS | MESSAGE_ERROR), Ok(true), "{}", path.display());
        let mut duration = 0;
        assert_ne!(unsafe { gst_probe::gst_element_query_duration(pipeline, FORMAT_TIME, &mut duration) }, FALSE);
        duration / 1_000_000
    }

    #[test]
    fn every_installed_codec_writes_a_file_that_decodes() {
        crate::linux::ffi::load().unwrap();
        start_gstreamer().unwrap();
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
        crate::linux::ffi::load().unwrap();
        let codec = codec(resolve(VideoFormat::Mp4).unwrap()).unwrap().unwrap();
        assert!(Encoder::open(codec, 64, 64, 10, Path::new("/nonexistent/video")).is_err());
    }
}
