use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSinkWriter, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MF_TRANSCODE_CONTAINERTYPE, MF_VERSION,
    MFMediaType_Video, MFNominalRange_16_235, MFSTARTUP_LITE, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO,
    MFTranscodeContainerType_MPEG4, MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFVideoPrimaries_BT709,
    MFVideoTransFunc_709, MFVideoTransferMatrix_BT709, eAVEncH264VProfile_High,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR, Result as WinResult, s, w};

use super::super::strings::{error_text, hstring};
use crate::overlay_layout::Bitmap;
use crate::record_plan::{bitrate, nv12_size, pair, sample_duration, sample_time, write_nv12};

const NO_ENCODER: &str =
    "Windows has no H.264 encoder; on Windows N editions, add the Media Feature Pack under Optional features in Settings";

type Raw = *mut c_void;
type Make = unsafe extern "system" fn(*mut Raw) -> HRESULT;

struct Media {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    attributes: unsafe extern "system" fn(*mut Raw, u32) -> HRESULT,
    media_type: Make,
    sample: Make,
    buffer: unsafe extern "system" fn(u32, *mut Raw) -> HRESULT,
    writer: unsafe extern "system" fn(PCWSTR, Raw, Raw, *mut Raw) -> HRESULT,
    transforms: unsafe extern "system" fn(
        GUID,
        u32,
        *const MFT_REGISTER_TYPE_INFO,
        *const MFT_REGISTER_TYPE_INFO,
        *mut *mut Option<IMFActivate>,
        *mut u32,
    ) -> HRESULT,
}

type Entry = unsafe extern "system" fn() -> isize;

fn entry(library: PCWSTR, name: PCSTR) -> Option<Entry> {
    unsafe { GetProcAddress(LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?, name) }
}

macro_rules! function {
    ($library:expr, $name:literal, $kind:ty) => {
        unsafe { std::mem::transmute::<Entry, $kind>(entry($library, s!($name))?) }
    };
}

fn build<T: Interface>(make: impl FnOnce(*mut Raw) -> HRESULT) -> WinResult<T> {
    let mut raw = std::ptr::null_mut();
    make(&mut raw).ok()?;
    if raw.is_null() { Err(windows::core::Error::empty()) } else { Ok(unsafe { T::from_raw(raw) }) }
}

impl Media {
    fn load() -> Option<Media> {
        let platform = w!("mfplat.dll");
        let media = Media {
            startup: function!(platform, "MFStartup", unsafe extern "system" fn(u32, u32) -> HRESULT),
            attributes: function!(platform, "MFCreateAttributes", unsafe extern "system" fn(*mut Raw, u32) -> HRESULT),
            media_type: function!(platform, "MFCreateMediaType", Make),
            sample: function!(platform, "MFCreateSample", Make),
            buffer: function!(platform, "MFCreateMemoryBuffer", unsafe extern "system" fn(u32, *mut Raw) -> HRESULT),
            writer: function!(
                w!("mfreadwrite.dll"),
                "MFCreateSinkWriterFromURL",
                unsafe extern "system" fn(PCWSTR, Raw, Raw, *mut Raw) -> HRESULT
            ),
            transforms: function!(
                platform,
                "MFTEnumEx",
                unsafe extern "system" fn(
                    GUID,
                    u32,
                    *const MFT_REGISTER_TYPE_INFO,
                    *const MFT_REGISTER_TYPE_INFO,
                    *mut *mut Option<IMFActivate>,
                    *mut u32,
                ) -> HRESULT
            ),
        };
        unsafe { (media.startup)(MF_VERSION, MFSTARTUP_LITE) }.is_ok().then_some(media)
    }

    fn encodes_h264(&self) -> bool {
        let wanted = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let flags = MFT_ENUM_FLAG_SYNCMFT.0.cast_unsigned();
        let (mut found, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        unsafe {
            let listed = (self.transforms)(MFT_CATEGORY_VIDEO_ENCODER, flags, std::ptr::null(), &wanted, &mut found, &mut count);
            if listed.is_err() || found.is_null() {
                return false;
            }
            for index in 0..count as usize {
                drop(found.add(index).read());
            }
            CoTaskMemFree(Some(found.cast()));
        }
        count > 0
    }
}

fn media() -> Result<&'static Media, String> {
    static MEDIA: OnceLock<Option<Media>> = OnceLock::new();
    MEDIA.get_or_init(|| Media::load().filter(Media::encodes_h264)).as_ref().ok_or_else(|| NO_ENCODER.to_string())
}

pub(crate) fn available() -> Result<(), String> {
    media().map(|_| ())
}

pub(crate) struct Encoder {
    media: &'static Media,
    writer: IMFSinkWriter,
    stream: u32,
    duration: i64,
}

impl Encoder {
    pub(crate) fn open(width: usize, height: usize, fps: u32, path: &Path) -> Result<Encoder, String> {
        let media = media()?;
        let side = |value| u32::try_from(value).map_err(|_| "the video is too large".to_string());
        let (width, height, fps) = (side(width)?, side(height)?, fps.max(1));
        let describe = |format: GUID| -> WinResult<IMFMediaType> {
            unsafe {
                let kind: IMFMediaType = build(|out| (media.media_type)(out))?;
                kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                kind.SetGUID(&MF_MT_SUBTYPE, &format)?;
                kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
                kind.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
                kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                for (key, value) in [
                    (MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0),
                    (MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0),
                    (MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0),
                    (MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0),
                    (MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0),
                ] {
                    kind.SetUINT32(&key, value.cast_unsigned())?;
                }
                Ok(kind)
            }
        };
        let open = || -> WinResult<(IMFSinkWriter, u32)> {
            unsafe {
                let attributes: IMFAttributes = build(|out| (media.attributes)(out, 1))?;
                attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
                let url = hstring(&path.to_string_lossy());
                let writer: IMFSinkWriter =
                    build(|out| (media.writer)(PCWSTR(url.as_ptr()), std::ptr::null_mut(), attributes.as_raw(), out))?;
                let output = describe(MFVideoFormat_H264)?;
                output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(width, height, fps))?;
                output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0.cast_unsigned())?;
                let stream = writer.AddStream(&output)?;
                writer.SetInputMediaType(stream, &describe(MFVideoFormat_NV12)?, None)?;
                writer.BeginWriting()?;
                Ok((writer, stream))
            }
        };
        let (writer, stream) = open().map_err(|error| format!("the video encoder did not start: {}", error_text(&error)))?;
        Ok(Encoder { media, writer, stream, duration: sample_duration(fps) })
    }

    fn sample(&self, frame: &Bitmap, pts_ms: u64) -> WinResult<IMFSample> {
        let size = nv12_size(frame.width, frame.height);
        let length = u32::try_from(size).unwrap_or(u32::MAX);
        unsafe {
            let buffer: IMFMediaBuffer = build(|out| (self.media.buffer)(length, out))?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            std::ptr::write_bytes(data, 0, size);
            write_nv12(&frame.pixels, frame.width, std::slice::from_raw_parts_mut(data, size));
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample: IMFSample = build(|out| (self.media.sample)(out))?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(sample_time(pts_ms))?;
            sample.SetSampleDuration(self.duration)?;
            Ok(sample)
        }
    }

    pub(crate) fn push(&self, frame: &Bitmap, pts_ms: u64) -> Result<(), String> {
        self.sample(frame, pts_ms)
            .and_then(|sample| unsafe { self.writer.WriteSample(self.stream, &sample) })
            .map_err(|error| format!("the frame was not appended: {}", error_text(&error)))
    }

    pub(crate) fn finish(self) -> Result<(), String> {
        unsafe { self.writer.Finalize() }.map_err(|error| format!("the video could not be finalized: {}", error_text(&error)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::draw::Com;
    use super::*;

    #[test]
    fn frames_become_an_h264_movie() {
        let _com = Com::enter().unwrap();
        available().unwrap();
        let path = std::env::temp_dir().join(format!("orbweave encoder check {}", std::process::id()));
        let encoder = Encoder::open(320, 200, 10, &path).unwrap();
        let mut frame = Bitmap::default();
        frame.resize(320, 200);
        for (step, pts) in [0, 100, 215, 600, 1000, 1400].into_iter().enumerate() {
            frame.pixels.fill(0xff00_0000 + step as u32 * 30);
            encoder.push(&frame, pts).unwrap();
        }
        encoder.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        assert!(bytes.windows(4).any(|window| window == b"avc1"));
    }

    #[test]
    fn a_file_that_cannot_be_written_is_an_error() {
        let _com = Com::enter().unwrap();
        assert!(Encoder::open(320, 200, 10, Path::new("Z:\\missing folder\\video")).is_err());
    }
}
