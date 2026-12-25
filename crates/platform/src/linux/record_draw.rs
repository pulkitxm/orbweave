use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::ffi::{c_char, c_int};

use super::super::ffi::{FALSE, GError, Ptr, TRUE, cstring, g_free, g_object_unref, take_error};
use super::ffi::canvas::*;
use super::ffi::{EXTEND_PAD, FORMAT_ARGB32, LINE_JOIN_ROUND, PANGO_SCALE, PANGO_WEIGHT_SEMIBOLD, STATUS_SUCCESS};
use crate::slices::env::{BarStyle, Overlay};
use crate::types::Rect;

#[derive(Clone, Copy)]
struct Rgba(f64, f64, f64, f64);

const SURFACE: Rgba = Rgba(25.0 / 255.0, 25.0 / 255.0, 28.0 / 255.0, 1.0);
const RAISED: Rgba = Rgba(35.0 / 255.0, 35.0 / 255.0, 39.0 / 255.0, 1.0);
const CAPTION: Rgba = Rgba(17.0 / 255.0, 17.0 / 255.0, 19.0 / 255.0, 0.88);
const TEXT: Rgba = Rgba(237.0 / 255.0, 237.0 / 255.0, 239.0 / 255.0, 1.0);
const TEXT_SECONDARY: Rgba = Rgba(161.0 / 255.0, 161.0 / 255.0, 170.0 / 255.0, 1.0);
const ACCENT: Rgba = Rgba(91.0 / 255.0, 84.0 / 255.0, 232.0 / 255.0, 1.0);
const RING: Rgba = Rgba(129.0 / 255.0, 140.0 / 255.0, 248.0 / 255.0, 1.0);
const WHITE: Rgba = Rgba(1.0, 1.0, 1.0, 1.0);
const BLACK: Rgba = Rgba(0.0, 0.0, 0.0, 1.0);
const LIGHTS: [Rgba; 3] = [
    Rgba(1.0, 95.0 / 255.0, 87.0 / 255.0, 1.0),
    Rgba(1.0, 189.0 / 255.0, 46.0 / 255.0, 1.0),
    Rgba(40.0 / 255.0, 200.0 / 255.0, 64.0 / 255.0, 1.0),
];

const BAR_HEIGHT: f64 = 40.0;
const CURSOR: [(f64, f64); 7] = [(0.0, 0.0), (0.0, 17.0), (4.2, 13.1), (7.2, 20.0), (10.0, 18.8), (7.1, 12.2), (12.4, 12.2)];

#[derive(Default)]
pub(crate) struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl Bitmap {
    pub(crate) fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.pixels.resize(width * height, 0);
    }

    pub(crate) fn stride(&self) -> usize {
        self.width * 4
    }

    pub(crate) fn data(&mut self) -> *mut u8 {
        self.pixels.as_mut_ptr().cast()
    }
}

struct Canvas {
    surface: Ptr,
    context: Ptr,
}

impl Canvas {
    fn over(bitmap: &mut Bitmap) -> Canvas {
        let surface = image_surface(bitmap);
        Canvas { surface, context: unsafe { cairo_create(surface) } }
    }

    fn finish(&self) -> Result<(), String> {
        unsafe { cairo_surface_flush(self.surface) };
        if unsafe { cairo_status(self.context) } == STATUS_SUCCESS { Ok(()) } else { Err("the frame could not be drawn".to_string()) }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            cairo_destroy(self.context);
            cairo_surface_destroy(self.surface);
        }
    }
}

fn int(value: usize) -> c_int {
    c_int::try_from(value).unwrap_or(0)
}

fn image_surface(bitmap: &mut Bitmap) -> Ptr {
    let (width, height, stride) = (int(bitmap.width), int(bitmap.height), int(bitmap.stride()));
    unsafe { cairo_image_surface_create_for_data(bitmap.data(), FORMAT_ARGB32, width, height, stride) }
}

fn source(context: Ptr, color: Rgba) {
    unsafe { cairo_set_source_rgba(context, color.0, color.1, color.2, color.3) };
}

fn drawable(rect: &Rect) -> bool {
    [rect.x, rect.y, rect.width, rect.height].iter().all(|value| value.is_finite()) && rect.width > 0.0 && rect.height > 0.0
}

fn round_rect(context: Ptr, rect: Rect, radius: f64, color: Rgba) {
    if !drawable(&rect) {
        return;
    }
    let radius = if radius.is_finite() { radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0) } else { 0.0 };
    let (left, top) = (rect.x + radius, rect.y + radius);
    let (right, bottom) = (rect.x + rect.width - radius, rect.y + rect.height - radius);
    source(context, color);
    unsafe {
        cairo_new_sub_path(context);
        cairo_arc(context, right, top, radius, -FRAC_PI_2, 0.0);
        cairo_arc(context, right, bottom, radius, 0.0, FRAC_PI_2);
        cairo_arc(context, left, bottom, radius, FRAC_PI_2, PI);
        cairo_arc(context, left, top, radius, PI, PI + FRAC_PI_2);
        cairo_close_path(context);
        cairo_fill(context);
    }
}

struct Line {
    layout: Ptr,
    width: f64,
    ascent: f64,
    descent: f64,
}

impl Line {
    fn new(context: Ptr, text: &str, size: f64, bold: bool) -> Line {
        let text = cstring(text);
        let (mut width, mut height) = (0, 0);
        unsafe {
            let layout = pango_cairo_create_layout(context);
            let font = pango_font_description_new();
            pango_font_description_set_family(font, c"system-ui, sans-serif".as_ptr());
            pango_font_description_set_absolute_size(font, size * PANGO_SCALE);
            if bold {
                pango_font_description_set_weight(font, PANGO_WEIGHT_SEMIBOLD);
            }
            pango_layout_set_font_description(layout, font);
            pango_font_description_free(font);
            pango_layout_set_single_paragraph_mode(layout, TRUE);
            pango_layout_set_text(layout, text.as_ptr(), -1);
            pango_layout_get_size(layout, &mut width, &mut height);
            let ascent = f64::from(pango_layout_get_baseline(layout)) / PANGO_SCALE;
            Line { layout, width: f64::from(width) / PANGO_SCALE, ascent, descent: f64::from(height) / PANGO_SCALE - ascent }
        }
    }

    fn height(&self) -> f64 {
        self.ascent + self.descent
    }

    fn draw(&self, context: Ptr, x: f64, baseline: f64, color: Rgba) {
        if !x.is_finite() || !baseline.is_finite() {
            return;
        }
        source(context, color);
        unsafe {
            cairo_move_to(context, x, baseline);
            pango_cairo_show_layout_line(context, pango_layout_get_line_readonly(self.layout, 0));
            cairo_new_path(context);
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.layout) };
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

fn pill_text(context: Ptr, text: &str, size: f64, anchor: (f64, f64), pad: (f64, f64), max_width: f64, background: Rgba) {
    let (center_x, bottom) = anchor;
    let mut text = truncate(text, 120);
    let mut line = Line::new(context, &text, size, false);
    while line.width + pad.0 * 2.0 > max_width && text.chars().count() >= 8 {
        text = truncate(&text, text.chars().count() * 9 / 10);
        line = Line::new(context, &text, size, false);
    }
    let height = line.height() + pad.1 * 2.0;
    let width = line.width + pad.0 * 2.0;
    let rect = Rect::new(center_x - width / 2.0, bottom - height, width, height);
    round_rect(context, rect, (height / 2.0).min(12.0 * size / 18.0 + 4.0), background);
    line.draw(context, rect.x + pad.0, bottom - pad.1 - line.descent, TEXT);
}

fn cursor(context: Ptr, x: f64, y: f64, scale: f64) {
    unsafe {
        cairo_new_path(context);
        for (dx, dy) in CURSOR {
            cairo_line_to(context, x + dx * scale, y + dy * scale);
        }
        cairo_close_path(context);
        source(context, WHITE);
        cairo_fill_preserve(context);
        source(context, BLACK);
        cairo_set_line_width(context, 1.3 * scale);
        cairo_set_line_join(context, LINE_JOIN_ROUND);
        cairo_stroke(context);
    }
}

fn circle(context: Ptr, x: f64, y: f64, radius: f64) {
    unsafe {
        cairo_new_path(context);
        cairo_arc(context, x, y, radius, 0.0, TAU);
    }
}

fn ripple(context: Ptr, x: f64, y: f64, progress: f64, scale: f64) {
    let progress = progress.clamp(0.0, 1.0);
    let alpha = (1.0 - progress) * 0.85;
    circle(context, x, y, (8.0 + 26.0 * progress) * scale);
    source(context, Rgba(RING.0, RING.1, RING.2, alpha));
    unsafe {
        cairo_set_line_width(context, 3.0 * scale);
        cairo_stroke_preserve(context);
        source(context, Rgba(ACCENT.0, ACCENT.1, ACCENT.2, alpha * 0.25));
        cairo_fill(context);
    }
}

fn bar(context: Ptr, width: f64, style: BarStyle, url: &str, scale: f64) {
    let bar_height = BAR_HEIGHT * scale;
    let mut left = 12.0 * scale;
    if style == BarStyle::Window {
        let size = 12.0 * scale;
        for color in LIGHTS {
            circle(context, left + size / 2.0, bar_height / 2.0, size / 2.0);
            source(context, color);
            unsafe { cairo_fill(context) };
            left += size + 8.0 * scale;
        }
        left += 8.0 * scale;
    }
    let pill_height = 26.0 * scale;
    let pill_width = (width - left * 2.0).min(720.0 * scale).max(80.0 * scale);
    let pill_x = ((width - pill_width) / 2.0).max(left);
    round_rect(context, Rect::new(pill_x, (bar_height - pill_height) / 2.0, pill_width, pill_height), pill_height / 2.0, RAISED);
    let line = Line::new(context, &truncate(url, 90), 13.0 * scale, false);
    let x = pill_x + ((pill_width - line.width) / 2.0).max(12.0 * scale);
    line.draw(context, x, (bar_height + line.ascent - line.descent) / 2.0, TEXT_SECONDARY);
}

fn draw_page(context: Ptr, page: &mut Bitmap, area: Rect) {
    if page.width == 0 || page.height == 0 {
        return;
    }
    unsafe {
        let surface = image_surface(page);
        cairo_save(context);
        cairo_translate(context, area.x, area.y);
        cairo_scale(context, area.width / page.width as f64, area.height / page.height as f64);
        cairo_set_source_surface(context, surface, 0.0, 0.0);
        cairo_pattern_set_extend(cairo_get_source(context), EXTEND_PAD);
        cairo_rectangle(context, 0.0, 0.0, page.width as f64, page.height as f64);
        cairo_fill(context);
        cairo_restore(context);
        cairo_surface_destroy(surface);
    }
}

pub(crate) fn compose(target: &mut Bitmap, page: &mut Bitmap, overlay: &Overlay) -> Result<(), String> {
    let (width, height) = (target.width as f64, target.height as f64);
    let canvas = Canvas::over(target);
    let context = canvas.context;
    let (view_width, view_height) = if overlay.viewport.0 > 0.0 && overlay.viewport.1 > 0.0 { overlay.viewport } else { (width, height) };
    let scale = (width / view_width).max(0.1);
    let page_height = if overlay.bar == BarStyle::None { height } else { (height - BAR_HEIGHT * scale).max(1.0) };
    let page_top = height - page_height;
    source(context, SURFACE);
    unsafe {
        cairo_rectangle(context, 0.0, 0.0, width, height);
        cairo_fill(context);
    }
    draw_page(context, page, Rect::new(0.0, page_top, width, page_height));
    if overlay.bar != BarStyle::None {
        bar(context, width, overlay.bar, &overlay.url, scale);
    }
    let sy = page_height / view_height;
    let point = |x: f64, y: f64| (x * scale, page_top + y * sy);
    if let Some(highlight) = &overlay.highlight {
        let (x, y) = point(highlight.rect.x, highlight.rect.y);
        let rect = Rect::new(x, y, highlight.rect.width * scale, highlight.rect.height * sy);
        if drawable(&rect) {
            source(context, RING);
            unsafe {
                cairo_rectangle(context, rect.x, rect.y, rect.width, rect.height);
                cairo_set_line_width(context, 3.0 * scale);
                cairo_stroke(context);
            }
        }
        if let Some(label) = &highlight.label {
            let anchor = (rect.x + rect.width / 2.0, y - 6.0 * scale);
            pill_text(context, label, 13.0 * scale, anchor, (10.0 * scale, 5.0 * scale), width, ACCENT);
        }
    }
    for wave in &overlay.ripples {
        let (x, y) = point(wave.x, wave.y);
        ripple(context, x, y, wave.progress, scale);
    }
    if let Some((x, y)) = overlay.cursor {
        let (x, y) = point(x, y);
        cursor(context, x, y, scale.max(1.0));
    }
    if let Some(keys) = &overlay.keys {
        let line = Line::new(context, keys, 15.0 * scale, true);
        let pad = 10.0 * scale;
        let (chip_width, chip_height) = (line.width + pad * 2.0, line.height() + pad);
        let margin = 24.0 * scale;
        let rect = Rect::new(width - chip_width - margin, height - margin - chip_height, chip_width, chip_height);
        round_rect(context, rect, 8.0 * scale, CAPTION);
        line.draw(context, rect.x + pad, rect.y + pad / 2.0 + line.ascent, TEXT);
    }
    if let Some(caption) = &overlay.caption {
        let size = 20.0 * scale;
        let pad = (18.0 * scale, 10.0 * scale);
        let margin = 32.0 * scale;
        let bottom = if overlay.caption_top { page_top + margin + size * 1.3 + pad.1 * 2.0 } else { height - margin };
        pill_text(context, caption, size, (width / 2.0, bottom), pad, width - 48.0 * scale, CAPTION);
    }
    canvas.finish()
}

pub(crate) fn jpeg(bitmap: &Bitmap, quality: f64) -> Result<Vec<u8>, String> {
    if bitmap.pixels.is_empty() {
        return Err("the image is empty".to_string());
    }
    let rgb: Vec<u8> = bitmap
        .pixels
        .iter()
        .flat_map(|pixel| {
            let [_, red, green, blue] = pixel.to_be_bytes();
            [red, green, blue]
        })
        .collect();
    let percent = cstring(&format!("{:.0}", quality.clamp(0.05, 1.0) * 100.0));
    let keys: [*const c_char; 2] = [c"quality".as_ptr(), std::ptr::null()];
    let values: [*const c_char; 2] = [percent.as_ptr(), std::ptr::null()];
    let (width, height, stride) = (int(bitmap.width), int(bitmap.height), int(bitmap.width * 3));
    let (mut buffer, mut size) = (std::ptr::null_mut(), 0);
    let mut error: *mut GError = std::ptr::null_mut();
    unsafe {
        let null = std::ptr::null_mut();
        let pixbuf = gdk_pixbuf_new_from_data(rgb.as_ptr(), 0, FALSE, 8, width, height, stride, null, null);
        if pixbuf.is_null() {
            return Err("the image could not be read".to_string());
        }
        let kind = c"jpeg".as_ptr();
        let saved = gdk_pixbuf_save_to_bufferv(pixbuf, &mut buffer, &mut size, kind, keys.as_ptr(), values.as_ptr(), &mut error);
        g_object_unref(pixbuf);
        if saved == FALSE {
            return Err(format!("the image could not be encoded as JPEG: {}", take_error(error)));
        }
        let bytes = std::slice::from_raw_parts(buffer, size).to_vec();
        g_free(buffer.cast());
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slices::env::{HighlightBox, Ripple};

    const PAGE: u32 = 0xff20_8040;

    fn bitmap(width: usize, height: usize, color: u32) -> Bitmap {
        Bitmap { width, height, pixels: vec![color; width * height] }
    }

    fn drawn(overlay: &Overlay) -> Bitmap {
        crate::linux::ffi::load().unwrap();
        load().unwrap();
        let mut target = bitmap(400, 340, 0);
        compose(&mut target, &mut bitmap(200, 150, PAGE), overlay).unwrap();
        target
    }

    fn at(bitmap: &Bitmap, x: usize, y: usize) -> u32 {
        bitmap.pixels[y * bitmap.width + x]
    }

    fn changed(bitmap: &Bitmap, rows: std::ops::Range<usize>) -> bool {
        bitmap.pixels[rows.start * bitmap.width..rows.end * bitmap.width].iter().any(|pixel| *pixel != PAGE)
    }

    #[test]
    fn the_page_fills_the_frame_below_the_bar() {
        let plain = drawn(&Overlay { viewport: (400.0, 340.0), ..Overlay::default() });
        assert!(plain.pixels.iter().all(|pixel| *pixel == PAGE));
        let framed =
            drawn(&Overlay { viewport: (400.0, 300.0), bar: BarStyle::Minimal, url: "https://example.com".into(), ..Overlay::default() });
        assert_eq!(at(&framed, 2, 2), 0xff19_191c);
        assert_eq!(at(&framed, 2, 45), PAGE);
        assert!(!changed(&framed, 41..340));
    }

    #[test]
    fn each_overlay_part_lands_where_it_points() {
        let base = Overlay { viewport: (400.0, 340.0), ..Overlay::default() };
        let cursor = drawn(&Overlay { cursor: Some((100.0, 100.0)), ..base.clone() });
        assert_eq!(at(&cursor, 103, 108), 0xffff_ffff);
        assert!(!changed(&cursor, 0..97) && !changed(&cursor, 124..340));
        let ripples = drawn(&Overlay { ripples: vec![Ripple { x: 200.0, y: 200.0, progress: 0.5 }], ..base.clone() });
        assert_ne!(at(&ripples, 200, 200), PAGE);
        assert!(!changed(&ripples, 0..170) && !changed(&ripples, 230..340));
        let bottom = drawn(&Overlay { caption: Some("Signing up".into()), ..base.clone() });
        assert!(changed(&bottom, 250..308) && !changed(&bottom, 0..240) && !changed(&bottom, 309..340));
        let top = drawn(&Overlay { caption: Some("Signing up".into()), caption_top: true, ..base.clone() });
        assert!(changed(&top, 32..80) && !changed(&top, 100..340));
        let keys = drawn(&Overlay { keys: Some("Enter".into()), ..base.clone() });
        assert!(changed(&keys, 280..316) && !changed(&keys, 0..270) && !changed(&keys, 317..340));
        let rect = Rect::new(50.0, 100.0, 80.0, 40.0);
        let highlight = drawn(&Overlay { highlight: Some(HighlightBox { rect, label: Some("Save".into()) }), ..base });
        assert_eq!(at(&highlight, 90, 100), 0xff81_8cf8);
        assert!(changed(&highlight, 65..94) && !changed(&highlight, 142..340));
    }

    #[test]
    fn broken_overlay_numbers_still_draw_the_page() {
        let rect = Rect::new(f64::NAN, 0.0, f64::INFINITY, -1.0);
        let overlay =
            Overlay { viewport: (400.0, 340.0), highlight: Some(HighlightBox { rect, label: Some("Save".into()) }), ..Overlay::default() };
        assert!(!changed(&drawn(&overlay), 0..340));
    }

    #[test]
    fn long_text_is_shortened() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("a long caption", 9), "a long...");
    }

    #[test]
    fn images_become_jpegs() {
        crate::linux::ffi::load().unwrap();
        load().unwrap();
        let bytes = jpeg(&bitmap(40, 30, PAGE), 0.8).unwrap();
        assert!(bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9]));
        assert!(jpeg(&bitmap(0, 0, 0), 0.8).is_err());
    }
}
