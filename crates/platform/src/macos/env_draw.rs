use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use super::ffi::*;
use crate::macos::strings::ns;
use crate::slices::env::{BarStyle, Overlay};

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

pub const BAR_HEIGHT: f64 = 40.0;

const CURSOR: [(f64, f64); 7] = [(0.0, 0.0), (0.0, 17.0), (4.2, 13.1), (7.2, 20.0), (10.0, 18.8), (7.1, 12.2), (12.4, 12.2)];

fn fill(context: CGContextRef, color: Rgba) {
    unsafe { CGContextSetRGBFillColor(context, color.0, color.1, color.2, color.3) };
}

fn stroke(context: CGContextRef, color: Rgba) {
    unsafe { CGContextSetRGBStrokeColor(context, color.0, color.1, color.2, color.3) };
}

pub(crate) fn drawable(rect: &CGRect) -> bool {
    [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height].iter().all(|value| value.is_finite())
        && rect.size.width > 0.0
        && rect.size.height > 0.0
}

fn round_rect(context: CGContextRef, rect: CGRect, radius: f64, color: Rgba) {
    if !drawable(&rect) {
        return;
    }
    let radius = if radius.is_finite() { radius.min(rect.size.width / 2.0).min(rect.size.height / 2.0).max(0.0) } else { 0.0 };
    unsafe {
        let path = CGPathCreateWithRoundedRect(rect, radius, radius, std::ptr::null());
        if path.is_null() {
            return;
        }
        fill(context, color);
        CGContextBeginPath(context);
        CGContextAddPath(context, path);
        CGContextFillPath(context);
        CGPathRelease(path);
    }
}

pub struct Line {
    line: CTLineRef,
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
}

impl Line {
    pub fn new(text: &str, size: f64, bold: bool) -> Option<Line> {
        let kind = if bold { CT_FONT_EMPHASIZED_SYSTEM } else { CT_FONT_SYSTEM };
        let font = unsafe { CTFontCreateUIFontForLanguage(kind, size, std::ptr::null()) };
        if font.is_null() {
            return None;
        }
        let from_context = NSNumber::new_bool(true);
        let font_key: &NSString = unsafe { &*kCTFontAttributeName.cast::<NSString>() };
        let color_key: &NSString = unsafe { &*kCTForegroundColorFromContextAttributeName.cast::<NSString>() };
        let font_object: &AnyObject = unsafe { &*font.cast::<AnyObject>() };
        let attributes = NSDictionary::from_slices(&[font_key, color_key], &[font_object, &*from_context as &AnyObject]);
        let string = ns(text);
        let line = unsafe {
            let attributed = CFAttributedStringCreate(std::ptr::null(), as_cf(&*string), as_cf(&*attributes));
            CFRelease(font.cast_const());
            if attributed.is_null() {
                return None;
            }
            let line = CTLineCreateWithAttributedString(attributed);
            CFRelease(attributed);
            line
        };
        if line.is_null() {
            return None;
        }
        let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
        let width = unsafe { CTLineGetTypographicBounds(line, &raw mut ascent, &raw mut descent, &raw mut leading) };
        Some(Line { line, width, ascent, descent })
    }

    fn draw(&self, context: CGContextRef, x: f64, baseline: f64, color: Rgba) {
        fill(context, color);
        unsafe {
            CGContextSetTextPosition(context, x, baseline);
            CTLineDraw(self.line, context);
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        unsafe { CFRelease(self.line.cast_const()) };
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

fn pill_text(context: CGContextRef, text: &str, size: f64, anchor: (f64, f64), pad: (f64, f64), max_width: f64, background: Rgba) {
    let (center_x, bottom) = anchor;
    let mut text = truncate(text, 120);
    let mut line = Line::new(&text, size, false);
    while let Some(current) = &line {
        if current.width + pad.0 * 2.0 <= max_width || text.chars().count() < 8 {
            break;
        }
        let keep = text.chars().count() * 9 / 10;
        text = truncate(&text, keep);
        line = Line::new(&text, size, false);
    }
    let Some(line) = line else {
        return;
    };
    let height = line.ascent + line.descent + pad.1 * 2.0;
    let width = line.width + pad.0 * 2.0;
    let rect = CGRect::new(center_x - width / 2.0, bottom, width, height);
    round_rect(context, rect, (height / 2.0).min(12.0 * size / 18.0 + 4.0), background);
    line.draw(context, rect.origin.x + pad.0, bottom + pad.1 + line.descent, TEXT);
}

pub fn cursor(context: CGContextRef, x: f64, y: f64, scale: f64) {
    unsafe {
        CGContextSaveGState(context);
        CGContextBeginPath(context);
        for (index, (dx, dy)) in CURSOR.iter().enumerate() {
            let (px, py) = (x + dx * scale, y - dy * scale);
            if index == 0 {
                CGContextMoveToPoint(context, px, py);
            } else {
                CGContextAddLineToPoint(context, px, py);
            }
        }
        CGContextClosePath(context);
        fill(context, WHITE);
        stroke(context, BLACK);
        CGContextSetLineWidth(context, 1.3 * scale);
        CGContextSetLineJoin(context, 1);
        CGContextDrawPath(context, PATH_FILL_STROKE);
        CGContextRestoreGState(context);
    }
}

pub fn ripple(context: CGContextRef, x: f64, y: f64, progress: f64, scale: f64) {
    let progress = progress.clamp(0.0, 1.0);
    let radius = (8.0 + 26.0 * progress) * scale;
    let alpha = (1.0 - progress) * 0.85;
    unsafe {
        CGContextSaveGState(context);
        stroke(context, Rgba(RING.0, RING.1, RING.2, alpha));
        CGContextSetLineWidth(context, 3.0 * scale);
        CGContextStrokeEllipseInRect(context, CGRect::new(x - radius, y - radius, radius * 2.0, radius * 2.0));
        fill(context, Rgba(ACCENT.0, ACCENT.1, ACCENT.2, alpha * 0.25));
        CGContextFillEllipseInRect(context, CGRect::new(x - radius, y - radius, radius * 2.0, radius * 2.0));
        CGContextRestoreGState(context);
    }
}

fn bar(context: CGContextRef, width: f64, height: f64, style: BarStyle, url: &str, scale: f64) {
    let bar_height = BAR_HEIGHT * scale;
    let top = height - bar_height;
    unsafe { CGContextSaveGState(context) };
    fill(context, SURFACE);
    unsafe { CGContextFillRect(context, CGRect::new(0.0, top, width, bar_height)) };
    let mut left = 12.0 * scale;
    if style == BarStyle::Window {
        for color in LIGHTS {
            let size = 12.0 * scale;
            fill(context, color);
            unsafe { CGContextFillEllipseInRect(context, CGRect::new(left, top + (bar_height - size) / 2.0, size, size)) };
            left += size + 8.0 * scale;
        }
        left += 8.0 * scale;
    }
    let pill_height = 26.0 * scale;
    let pill_width = (width - left * 2.0).min(720.0 * scale).max(80.0 * scale);
    let pill_x = ((width - pill_width) / 2.0).max(left);
    round_rect(context, CGRect::new(pill_x, top + (bar_height - pill_height) / 2.0, pill_width, pill_height), pill_height / 2.0, RAISED);
    if let Some(line) = Line::new(&truncate(url, 90), 13.0 * scale, false) {
        let x = pill_x + ((pill_width - line.width) / 2.0).max(12.0 * scale);
        let baseline = top + (bar_height - (line.ascent - line.descent)) / 2.0;
        line.draw(context, x, baseline, TEXT_SECONDARY);
    }
    unsafe { CGContextRestoreGState(context) };
}

pub fn page_area(height: f64, overlay: &Overlay, scale: f64) -> f64 {
    if overlay.bar == BarStyle::None { height } else { (height - BAR_HEIGHT * scale).max(1.0) }
}

pub fn compose(context: CGContextRef, width: f64, height: f64, page: CGImageRef, overlay: &Overlay) {
    let (view_width, view_height) = if overlay.viewport.0 > 0.0 && overlay.viewport.1 > 0.0 { overlay.viewport } else { (width, height) };
    let scale = (width / view_width).max(0.1);
    let page_height = page_area(height, overlay, scale);
    unsafe {
        fill(context, SURFACE);
        CGContextFillRect(context, CGRect::new(0.0, 0.0, width, height));
        CGContextSetInterpolationQuality(context, 3);
        if !page.is_null() {
            CGContextDrawImage(context, CGRect::new(0.0, 0.0, width, page_height), page);
        }
    }
    if overlay.bar != BarStyle::None {
        bar(context, width, height, overlay.bar, &overlay.url, scale);
    }
    let sy = page_height / view_height;
    let point = |x: f64, y: f64| (x * scale, page_height - y * sy);
    if let Some(highlight) = &overlay.highlight {
        let (x, y) = point(highlight.rect.x, highlight.rect.y);
        let rect = CGRect::new(x, y - highlight.rect.height * sy, highlight.rect.width * scale, highlight.rect.height * sy);
        stroke(context, RING);
        unsafe { CGContextStrokeRectWithWidth(context, rect, 3.0 * scale) };
        if let Some(label) = &highlight.label {
            pill_text(
                context,
                label,
                13.0 * scale,
                (rect.origin.x + rect.size.width / 2.0, y + 6.0 * scale),
                (10.0 * scale, 5.0 * scale),
                width,
                ACCENT,
            );
        }
    }
    for ripple_at in &overlay.ripples {
        let (x, y) = point(ripple_at.x, ripple_at.y);
        ripple(context, x, y, ripple_at.progress, scale);
    }
    if let Some((x, y)) = overlay.cursor {
        let (x, y) = point(x, y);
        cursor(context, x, y, scale.max(1.0));
    }
    if let Some(keys) = &overlay.keys {
        let size = 15.0 * scale;
        if let Some(line) = Line::new(keys, size, true) {
            let pad = 10.0 * scale;
            let w = line.width + pad * 2.0;
            let h = line.ascent + line.descent + pad;
            let rect = CGRect::new(width - w - 24.0 * scale, 24.0 * scale, w, h);
            round_rect(context, rect, 8.0 * scale, CAPTION);
            line.draw(context, rect.origin.x + pad, rect.origin.y + pad / 2.0 + line.descent, TEXT);
        }
    }
    if let Some(caption) = &overlay.caption {
        let size = 20.0 * scale;
        let pad = (18.0 * scale, 10.0 * scale);
        let bottom = if overlay.caption_top { page_height - 32.0 * scale - (size * 1.3 + pad.1 * 2.0) } else { 32.0 * scale };
        pill_text(context, caption, size, (width / 2.0, bottom), pad, width - 48.0 * scale, CAPTION);
    }
}
