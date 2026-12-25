use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::ffi::{c_char, c_int};

use super::super::ffi::{FALSE, GError, Ptr, TRUE, cstring, g_free, g_object_unref, take_error};
use super::ffi::canvas::*;
use super::ffi::{EXTEND_PAD, FORMAT_ARGB32, LINE_JOIN_ROUND, PANGO_SCALE, PANGO_WEIGHT_SEMIBOLD, STATUS_SUCCESS};
use crate::overlay_layout::{Bitmap, LineSize, Painter, Rgba, paint};
use crate::slices::env::Overlay;
use crate::types::Rect;

struct Line(Ptr);

impl Drop for Line {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0) };
    }
}

struct Canvas<'a> {
    surface: Ptr,
    context: Ptr,
    page: &'a mut Bitmap,
}

impl<'a> Canvas<'a> {
    fn over(target: &mut Bitmap, page: &'a mut Bitmap) -> Self {
        let surface = image_surface(target);
        Canvas { surface, context: unsafe { cairo_create(surface) }, page }
    }

    fn finish(&self) -> Result<(), String> {
        unsafe { cairo_surface_flush(self.surface) };
        if unsafe { cairo_status(self.context) } == STATUS_SUCCESS { Ok(()) } else { Err("the frame could not be drawn".to_string()) }
    }

    fn source(&self, color: Rgba) {
        unsafe { cairo_set_source_rgba(self.context, color.0, color.1, color.2, color.3) };
    }

    fn circle(&self, (x, y): (f64, f64), radius: f64) {
        unsafe {
            cairo_new_path(self.context);
            cairo_arc(self.context, x, y, radius, 0.0, TAU);
        }
    }
}

impl Drop for Canvas<'_> {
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

pub(crate) fn stride(bitmap: &Bitmap) -> usize {
    bitmap.width * 4
}

fn image_surface(bitmap: &mut Bitmap) -> Ptr {
    let (width, height, stride) = (int(bitmap.width), int(bitmap.height), int(stride(bitmap)));
    unsafe { cairo_image_surface_create_for_data(bitmap.pixels.as_mut_ptr().cast(), FORMAT_ARGB32, width, height, stride) }
}

impl Painter for Canvas<'_> {
    type Line = Line;

    fn line(&self, text: &str, size: f64, bold: bool) -> (Line, LineSize) {
        let text = cstring(text);
        let (mut width, mut height) = (0, 0);
        unsafe {
            let layout = pango_cairo_create_layout(self.context);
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
            let descent = f64::from(height) / PANGO_SCALE - ascent;
            (Line(layout), LineSize { width: f64::from(width) / PANGO_SCALE, ascent, descent })
        }
    }

    fn draw_line(&self, line: &Line, x: f64, baseline: f64, color: Rgba) {
        self.source(color);
        unsafe {
            cairo_move_to(self.context, x, baseline);
            pango_cairo_show_layout_line(self.context, pango_layout_get_line_readonly(line.0, 0));
            cairo_new_path(self.context);
        }
    }

    fn draw_page(&mut self, area: Rect) {
        let (width, height) = (self.page.width as f64, self.page.height as f64);
        if self.page.pixels.is_empty() {
            return;
        }
        let context = self.context;
        unsafe {
            let surface = image_surface(self.page);
            cairo_save(context);
            cairo_translate(context, area.x, area.y);
            cairo_scale(context, area.width / width, area.height / height);
            cairo_set_source_surface(context, surface, 0.0, 0.0);
            cairo_pattern_set_extend(cairo_get_source(context), EXTEND_PAD);
            cairo_rectangle(context, 0.0, 0.0, width, height);
            cairo_fill(context);
            cairo_restore(context);
            cairo_surface_destroy(surface);
        }
    }

    fn fill_rect(&self, rect: Rect, color: Rgba) {
        self.source(color);
        unsafe {
            cairo_rectangle(self.context, rect.x, rect.y, rect.width, rect.height);
            cairo_fill(self.context);
        }
    }

    fn stroke_rect(&self, rect: Rect, width: f64, color: Rgba) {
        self.source(color);
        unsafe {
            cairo_rectangle(self.context, rect.x, rect.y, rect.width, rect.height);
            cairo_set_line_width(self.context, width);
            cairo_stroke(self.context);
        }
    }

    fn fill_round_rect(&self, rect: Rect, radius: f64, color: Rgba) {
        let context = self.context;
        let (left, top) = (rect.x + radius, rect.y + radius);
        let (right, bottom) = (rect.x + rect.width - radius, rect.y + rect.height - radius);
        self.source(color);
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

    fn fill_circle(&self, center: (f64, f64), radius: f64, color: Rgba) {
        self.circle(center, radius);
        self.source(color);
        unsafe { cairo_fill(self.context) };
    }

    fn stroke_circle(&self, center: (f64, f64), radius: f64, width: f64, color: Rgba) {
        self.circle(center, radius);
        self.source(color);
        unsafe {
            cairo_set_line_width(self.context, width);
            cairo_stroke(self.context);
        }
    }

    fn outlined_polygon(&self, points: &[(f64, f64)], fill: Rgba, width: f64, outline: Rgba) {
        let context = self.context;
        unsafe {
            cairo_new_path(context);
            for (x, y) in points {
                cairo_line_to(context, *x, *y);
            }
            cairo_close_path(context);
            self.source(fill);
            cairo_fill_preserve(context);
            self.source(outline);
            cairo_set_line_width(context, width);
            cairo_set_line_join(context, LINE_JOIN_ROUND);
            cairo_stroke(context);
        }
    }
}

pub(crate) fn compose(target: &mut Bitmap, page: &mut Bitmap, overlay: &Overlay) -> Result<(), String> {
    let (width, height) = (target.width, target.height);
    let mut canvas = Canvas::over(target, page);
    paint(&mut canvas, width, height, overlay);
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
    use crate::slices::env::{BarStyle, HighlightBox, Ripple};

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
    fn images_become_jpegs() {
        crate::linux::ffi::load().unwrap();
        load().unwrap();
        let bytes = jpeg(&bitmap(40, 30, PAGE), 0.8).unwrap();
        assert!(bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9]));
        assert!(jpeg(&bitmap(0, 0, 0), 0.8).is_err());
    }
}
