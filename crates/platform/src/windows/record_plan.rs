use serde_json::{Value, json};

use crate::devtools::screenshot_data;
use crate::slices::env::VideoFormat;

const NO_WEBM: &str = "WebM is not encoded on this platform";
const UNITS_PER_SECOND: i64 = 10_000_000;
const UNITS_PER_MS: i64 = 10_000;
const MIN_BITRATE: u64 = 2_000_000;
const MAX_BITRATE: u64 = 20_000_000;
const PIXELS_PER_BIT: u64 = 5;

pub(crate) fn resolve(wanted: VideoFormat, encoder: impl FnOnce() -> Result<(), String>) -> Result<VideoFormat, String> {
    match wanted {
        VideoFormat::Gif => Ok(wanted),
        VideoFormat::Mp4 => encoder().map(|()| wanted),
        VideoFormat::Webm => Err(NO_WEBM.to_string()),
    }
}

pub(crate) fn frame_params() -> Value {
    json!({ "format": "png", "optimizeForSpeed": true, "fromSurface": true })
}

pub(crate) fn frame_png(response: &str) -> Result<Vec<u8>, String> {
    let data = screenshot_data(response).ok_or("the page returned no image")?;
    orbweave_sys::base64::decode(&data).map_err(|error| format!("the page image could not be read: {error:?}"))
}

pub(crate) fn single_line(text: &str) -> String {
    text.chars().map(|letter| if letter.is_control() || matches!(letter, '\u{2028}' | '\u{2029}') { ' ' } else { letter }).collect()
}

pub(crate) fn pair(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

pub(crate) fn sample_time(pts_ms: u64) -> i64 {
    i64::try_from(pts_ms).unwrap_or(i64::MAX).saturating_mul(UNITS_PER_MS)
}

pub(crate) fn sample_duration(fps: u32) -> i64 {
    UNITS_PER_SECOND / i64::from(fps.max(1))
}

pub(crate) fn bitrate(width: u32, height: u32, fps: u32) -> u32 {
    let bits = u64::from(width) * u64::from(height) * u64::from(fps) / PIXELS_PER_BIT;
    u32::try_from(bits.clamp(MIN_BITRATE, MAX_BITRATE)).unwrap_or(u32::MAX)
}

fn weigh(color: [i32; 3], weights: [i32; 3], offset: i32) -> u8 {
    let sum: i32 = color.iter().zip(weights).map(|(channel, weight)| channel * weight).sum();
    u8::try_from((sum + (offset << 16) + (1 << 15)) >> 16).unwrap_or(u8::MAX)
}

fn color(pixel: u32) -> [i32; 3] {
    let [_, red, green, blue] = pixel.to_be_bytes();
    [red, green, blue].map(i32::from)
}

pub(crate) fn nv12_size(width: usize, height: usize) -> usize {
    width * height * 3 / 2
}

pub(crate) fn write_nv12(pixels: &[u32], width: usize, out: &mut [u8]) {
    let (luma, chroma) = out.split_at_mut(pixels.len());
    for (value, pixel) in luma.iter_mut().zip(pixels) {
        *value = weigh(color(*pixel), [11_966, 40_254, 4_064], 16);
    }
    for (rows, line) in pixels.chunks_exact(width * 2).zip(chroma.chunks_exact_mut(width)) {
        let (top, bottom) = rows.split_at(width);
        let squares = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
        for (([a, b], [c, d]), value) in squares.zip(line.as_chunks_mut::<2>().0) {
            let colors = [*a, *b, *c, *d].map(color);
            let mean = [0, 1, 2].map(|channel| (colors.iter().map(|color| color[channel]).sum::<i32>() + 2) / 4);
            *value = [weigh(mean, [-6_596, -22_189, 28_785], 128), weigh(mean, [28_785, -26_145, -2_640], 128)];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webm_is_refused_and_mp4_needs_an_encoder() {
        let missing = || Err("no encoder".to_string());
        assert_eq!(resolve(VideoFormat::Webm, || Ok(())), Err("WebM is not encoded on this platform".into()));
        assert_eq!(resolve(VideoFormat::Mp4, || Ok(())), Ok(VideoFormat::Mp4));
        assert_eq!(resolve(VideoFormat::Mp4, missing), Err("no encoder".into()));
        assert_eq!(resolve(VideoFormat::Gif, missing), Ok(VideoFormat::Gif));
    }

    #[test]
    fn page_images_are_read_from_the_reply() {
        assert_eq!(frame_params()["format"], "png");
        assert_eq!(frame_png(r#"{"data":"iVBORw=="}"#), Ok(b"\x89PNG".to_vec()));
        assert!(frame_png("{}").is_err() && frame_png(r#"{"data":"*"}"#).is_err());
    }

    #[test]
    fn text_stays_on_one_line() {
        assert_eq!(single_line("one\r\ntwo\tthree\u{2028}four"), "one  two three four");
    }

    #[test]
    fn times_and_rates_use_media_units() {
        assert_eq!(pair(1280, 800), 0x0000_0500_0000_0320);
        assert_eq!((sample_time(1500), sample_duration(15), sample_duration(0)), (15_000_000, 666_666, 10_000_000));
        assert_eq!([bitrate(64, 64, 10), bitrate(1280, 800, 15), bitrate(3840, 2160, 60)], [2_000_000, 3_072_000, 20_000_000]);
    }

    #[test]
    fn colors_become_limited_range_bt709() {
        let convert = |pixel: u32| {
            let mut out = vec![0; nv12_size(2, 2)];
            write_nv12(&[pixel; 4], 2, &mut out);
            assert!(out[..4].iter().all(|value| *value == out[0]));
            [out[0], out[4], out[5]]
        };
        assert_eq!(convert(0xff00_0000), [16, 128, 128]);
        assert_eq!(convert(0xffff_ffff), [235, 128, 128]);
        assert_eq!(convert(0xffff_0000), [63, 102, 240]);
        assert_eq!(convert(0xff00_ff00), [173, 42, 26]);
        assert_eq!(convert(0xff00_00ff), [32, 240, 118]);
    }

    #[test]
    fn rows_stay_in_order_and_chroma_is_averaged() {
        let (black, white, red) = (0xff00_0000, 0xffff_ffff, 0xffff_0000);
        let mut out = vec![0; nv12_size(4, 4)];
        write_nv12(&[[white; 4], [black; 4], [red; 4], [red; 4]].concat(), 4, &mut out);
        assert_eq!(out[..16], [[235; 4], [16; 4], [63; 4], [63; 4]].concat());
        assert_eq!(out[16..], [128, 128, 128, 128, 102, 240, 102, 240]);
    }
}
