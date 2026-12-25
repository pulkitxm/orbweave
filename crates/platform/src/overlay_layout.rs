use crate::slices::env::{BarStyle, HighlightBox, Overlay, Ripple};
use crate::types::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rgba(pub f64, pub f64, pub f64, pub f64);

impl Rgba {
    const fn bytes(red: u8, green: u8, blue: u8) -> Rgba {
        Rgba(red as f64 / 255.0, green as f64 / 255.0, blue as f64 / 255.0, 1.0)
    }

    const fn alpha(self, alpha: f64) -> Rgba {
        Rgba(self.0, self.1, self.2, alpha)
    }
}

const SURFACE: Rgba = Rgba::bytes(25, 25, 28);
const RAISED: Rgba = Rgba::bytes(35, 35, 39);
const CAPTION: Rgba = Rgba::bytes(17, 17, 19).alpha(0.88);
const TEXT: Rgba = Rgba::bytes(237, 237, 239);
const TEXT_SECONDARY: Rgba = Rgba::bytes(161, 161, 170);
const ACCENT: Rgba = Rgba::bytes(91, 84, 232);
const RING: Rgba = Rgba::bytes(129, 140, 248);
const WHITE: Rgba = Rgba::bytes(255, 255, 255);
const BLACK: Rgba = Rgba::bytes(0, 0, 0);
const LIGHTS: [Rgba; 3] = [Rgba::bytes(255, 95, 87), Rgba::bytes(255, 189, 46), Rgba::bytes(40, 200, 64)];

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
}

pub(crate) fn even(value: u32) -> usize {
    let value = usize::try_from(value.max(16)).unwrap_or(16);
    value - value % 2
}

pub(crate) fn fit_width(width: usize, height: usize, max_width: u32) -> (usize, usize) {
    let fitted = width.min(usize::try_from(max_width).unwrap_or(usize::MAX).max(1));
    if fitted == width { (width, height) } else { (fitted, (height * fitted).div_ceil(width)) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LineSize {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
}

impl LineSize {
    fn height(&self) -> f64 {
        self.ascent + self.descent
    }
}

pub(crate) trait Painter {
    type Line;

    fn line(&self, text: &str, size: f64, bold: bool) -> (Self::Line, LineSize);
    fn draw_line(&self, line: &Self::Line, x: f64, baseline: f64, color: Rgba);
    fn draw_page(&mut self, area: Rect);
    fn fill_rect(&self, rect: Rect, color: Rgba);
    fn stroke_rect(&self, rect: Rect, width: f64, color: Rgba);
    fn fill_round_rect(&self, rect: Rect, radius: f64, color: Rgba);
    fn fill_circle(&self, center: (f64, f64), radius: f64, color: Rgba);
    fn stroke_circle(&self, center: (f64, f64), radius: f64, width: f64, color: Rgba);
    fn outlined_polygon(&self, points: &[(f64, f64)], fill: Rgba, width: f64, outline: Rgba);
}

fn drawable(rect: &Rect) -> bool {
    [rect.x, rect.y, rect.width, rect.height].iter().all(|value| value.is_finite()) && rect.width > 0.0 && rect.height > 0.0
}

fn round_rect(painter: &impl Painter, rect: Rect, radius: f64, color: Rgba) {
    if !drawable(&rect) {
        return;
    }
    let radius = if radius.is_finite() { radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0) } else { 0.0 };
    painter.fill_round_rect(rect, radius, color);
}

fn write_line<P: Painter>(painter: &P, line: &P::Line, x: f64, baseline: f64, color: Rgba) {
    if x.is_finite() && baseline.is_finite() {
        painter.draw_line(line, x, baseline, color);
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

struct Frame {
    width: f64,
    height: f64,
    scale: f64,
    page_top: f64,
    page_height: f64,
    page_scale: f64,
}

impl Frame {
    fn new(width: f64, height: f64, overlay: &Overlay) -> Frame {
        let (view_width, view_height) =
            if overlay.viewport.0 > 0.0 && overlay.viewport.1 > 0.0 { overlay.viewport } else { (width, height) };
        let scale = (width / view_width).max(0.1);
        let page_height = if overlay.bar == BarStyle::None { height } else { (height - BAR_HEIGHT * scale).max(1.0) };
        Frame { width, height, scale, page_top: height - page_height, page_height, page_scale: page_height / view_height }
    }

    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (x * self.scale, self.page_top + y * self.page_scale)
    }

    fn bar(&self, painter: &impl Painter, style: BarStyle, url: &str) {
        let scale = self.scale;
        let bar_height = BAR_HEIGHT * scale;
        let mut left = 12.0 * scale;
        if style == BarStyle::Window {
            let size = 12.0 * scale;
            for color in LIGHTS {
                painter.fill_circle((left + size / 2.0, bar_height / 2.0), size / 2.0, color);
                left += size + 8.0 * scale;
            }
            left += 8.0 * scale;
        }
        let pill_height = 26.0 * scale;
        let pill_width = (self.width - left * 2.0).min(720.0 * scale).max(80.0 * scale);
        let pill_x = ((self.width - pill_width) / 2.0).max(left);
        round_rect(painter, Rect::new(pill_x, (bar_height - pill_height) / 2.0, pill_width, pill_height), pill_height / 2.0, RAISED);
        let (line, size) = painter.line(&truncate(url, 90), 13.0 * scale, false);
        let x = pill_x + ((pill_width - size.width) / 2.0).max(12.0 * scale);
        write_line(painter, &line, x, (bar_height + size.ascent - size.descent) / 2.0, TEXT_SECONDARY);
    }

    fn highlight(&self, painter: &impl Painter, highlight: &HighlightBox) {
        let scale = self.scale;
        let (x, y) = self.point(highlight.rect.x, highlight.rect.y);
        let rect = Rect::new(x, y, highlight.rect.width * scale, highlight.rect.height * self.page_scale);
        if drawable(&rect) {
            painter.stroke_rect(rect, 3.0 * scale, RING);
        }
        if let Some(label) = &highlight.label {
            let anchor = (rect.x + rect.width / 2.0, y - 6.0 * scale);
            pill_text(painter, label, 13.0 * scale, anchor, (10.0 * scale, 5.0 * scale), self.width, ACCENT);
        }
    }

    fn ripple(&self, painter: &impl Painter, wave: &Ripple) {
        let center = self.point(wave.x, wave.y);
        let progress = wave.progress.clamp(0.0, 1.0);
        let alpha = (1.0 - progress) * 0.85;
        let radius = (8.0 + 26.0 * progress) * self.scale;
        painter.stroke_circle(center, radius, 3.0 * self.scale, RING.alpha(alpha));
        painter.fill_circle(center, radius, ACCENT.alpha(alpha * 0.25));
    }

    fn cursor(&self, painter: &impl Painter, x: f64, y: f64) {
        let (x, y) = self.point(x, y);
        let scale = self.scale.max(1.0);
        painter.outlined_polygon(&CURSOR.map(|(dx, dy)| (x + dx * scale, y + dy * scale)), WHITE, 1.3 * scale, BLACK);
    }

    fn keys(&self, painter: &impl Painter, keys: &str) {
        let scale = self.scale;
        let (line, size) = painter.line(keys, 15.0 * scale, true);
        let pad = 10.0 * scale;
        let (chip_width, chip_height) = (size.width + pad * 2.0, size.height() + pad);
        let margin = 24.0 * scale;
        let rect = Rect::new(self.width - chip_width - margin, self.height - margin - chip_height, chip_width, chip_height);
        round_rect(painter, rect, 8.0 * scale, CAPTION);
        write_line(painter, &line, rect.x + pad, rect.y + pad / 2.0 + size.ascent, TEXT);
    }

    fn caption(&self, painter: &impl Painter, caption: &str, top: bool) {
        let scale = self.scale;
        let size = 20.0 * scale;
        let pad = (18.0 * scale, 10.0 * scale);
        let margin = 32.0 * scale;
        let bottom = if top { self.page_top + margin + size * 1.3 + pad.1 * 2.0 } else { self.height - margin };
        pill_text(painter, caption, size, (self.width / 2.0, bottom), pad, self.width - 48.0 * scale, CAPTION);
    }
}

fn pill_text(painter: &impl Painter, text: &str, font_size: f64, anchor: (f64, f64), pad: (f64, f64), max_width: f64, background: Rgba) {
    let (center_x, bottom) = anchor;
    let mut text = truncate(text, 120);
    let (mut line, mut size) = painter.line(&text, font_size, false);
    while size.width + pad.0 * 2.0 > max_width && text.chars().count() >= 8 {
        text = truncate(&text, text.chars().count() * 9 / 10);
        (line, size) = painter.line(&text, font_size, false);
    }
    let height = size.height() + pad.1 * 2.0;
    let width = size.width + pad.0 * 2.0;
    let rect = Rect::new(center_x - width / 2.0, bottom - height, width, height);
    round_rect(painter, rect, (height / 2.0).min(12.0 * font_size / 18.0 + 4.0), background);
    write_line(painter, &line, rect.x + pad.0, bottom - pad.1 - size.descent, TEXT);
}

pub(crate) fn paint(painter: &mut impl Painter, width: usize, height: usize, overlay: &Overlay) {
    let frame = Frame::new(width as f64, height as f64, overlay);
    painter.fill_rect(Rect::new(0.0, 0.0, frame.width, frame.height), SURFACE);
    painter.draw_page(Rect::new(0.0, frame.page_top, frame.width, frame.page_height));
    if overlay.bar != BarStyle::None {
        frame.bar(painter, overlay.bar, &overlay.url);
    }
    if let Some(highlight) = &overlay.highlight {
        frame.highlight(painter, highlight);
    }
    for wave in &overlay.ripples {
        frame.ripple(painter, wave);
    }
    if let Some((x, y)) = overlay.cursor {
        frame.cursor(painter, x, y);
    }
    if let Some(keys) = &overlay.keys {
        frame.keys(painter, keys);
    }
    if let Some(caption) = &overlay.caption {
        frame.caption(painter, caption, overlay.caption_top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Clone, Debug, PartialEq)]
    enum Mark {
        Page(Rect),
        Fill(Rect, Rgba),
        Outline(Rect, f64),
        Pill(Rect, f64, Rgba),
        Text(String, f64, f64),
        Disc((f64, f64), f64),
        Ring((f64, f64), f64),
        Shape(Vec<(f64, f64)>, f64),
    }

    #[derive(Default)]
    struct Marks(RefCell<Vec<Mark>>);

    impl Marks {
        fn add(&self, mark: Mark) {
            self.0.borrow_mut().push(mark);
        }
    }

    impl Painter for Marks {
        type Line = String;

        fn line(&self, text: &str, size: f64, _bold: bool) -> (String, LineSize) {
            (text.to_string(), LineSize { width: text.chars().count() as f64 * size / 2.0, ascent: size, descent: size / 4.0 })
        }

        fn draw_line(&self, line: &String, x: f64, baseline: f64, _color: Rgba) {
            self.add(Mark::Text(line.clone(), x, baseline));
        }

        fn draw_page(&mut self, area: Rect) {
            self.add(Mark::Page(area));
        }

        fn fill_rect(&self, rect: Rect, color: Rgba) {
            self.add(Mark::Fill(rect, color));
        }

        fn stroke_rect(&self, rect: Rect, width: f64, _color: Rgba) {
            self.add(Mark::Outline(rect, width));
        }

        fn fill_round_rect(&self, rect: Rect, radius: f64, color: Rgba) {
            self.add(Mark::Pill(rect, radius, color));
        }

        fn fill_circle(&self, center: (f64, f64), radius: f64, _color: Rgba) {
            self.add(Mark::Disc(center, radius));
        }

        fn stroke_circle(&self, center: (f64, f64), radius: f64, _width: f64, _color: Rgba) {
            self.add(Mark::Ring(center, radius));
        }

        fn outlined_polygon(&self, points: &[(f64, f64)], _fill: Rgba, width: f64, _outline: Rgba) {
            self.add(Mark::Shape(points.to_vec(), width));
        }
    }

    fn marks(overlay: &Overlay) -> Vec<Mark> {
        let mut painter = Marks::default();
        paint(&mut painter, 800, 640, overlay);
        painter.0.into_inner().split_off(2)
    }

    #[test]
    fn the_page_sits_below_the_bar_at_the_viewport_scale() {
        let mut painter = Marks::default();
        paint(&mut painter, 800, 640, &Overlay { viewport: (400.0, 280.0), bar: BarStyle::Minimal, ..Overlay::default() });
        let marks = painter.0.into_inner();
        assert_eq!(marks[0], Mark::Fill(Rect::new(0.0, 0.0, 800.0, 640.0), SURFACE));
        assert_eq!(marks[1], Mark::Page(Rect::new(0.0, 80.0, 800.0, 560.0)));
        assert_eq!(marks[2], Mark::Pill(Rect::new(24.0, 14.0, 752.0, 52.0), 26.0, RAISED));
    }

    #[test]
    fn an_empty_overlay_draws_only_the_page() {
        assert!(marks(&Overlay::default()).is_empty());
    }

    #[test]
    fn the_window_bar_has_three_lights_and_a_centered_address() {
        let overlay = Overlay { viewport: (800.0, 600.0), bar: BarStyle::Window, url: "x".repeat(200), ..Overlay::default() };
        let marks = marks(&overlay);
        let lights = [(18.0, 20.0), (38.0, 20.0), (58.0, 20.0)].map(|center| Mark::Disc(center, 6.0));
        assert_eq!(marks[..3], lights);
        let Mark::Text(text, ..) = &marks[4] else { panic!("{marks:?}") };
        assert!(text.chars().count() == 90 && text.ends_with("..."));
    }

    #[test]
    fn pointers_follow_the_page_scale() {
        let ripple = Ripple { x: 100.0, y: 50.0, progress: 0.5 };
        let overlay = Overlay {
            viewport: (400.0, 280.0),
            bar: BarStyle::Minimal,
            cursor: Some((10.0, 20.0)),
            ripples: vec![ripple],
            ..Overlay::default()
        };
        let marks = marks(&overlay);
        assert_eq!(marks[2..4], [Mark::Ring((200.0, 180.0), 42.0), Mark::Disc((200.0, 180.0), 42.0)]);
        let Mark::Shape(points, width) = &marks[4] else { panic!("{marks:?}") };
        assert_eq!((points[0], points[1], *width), ((20.0, 120.0), (20.0, 154.0), 2.6));
    }

    #[test]
    fn the_cursor_never_shrinks_below_its_real_size() {
        let marks = marks(&Overlay { viewport: (1600.0, 1280.0), cursor: Some((100.0, 100.0)), ..Overlay::default() });
        let Mark::Shape(points, _) = &marks[0] else { panic!("{marks:?}") };
        assert_eq!(points[..2], [(50.0, 50.0), (50.0, 67.0)]);
    }

    #[test]
    fn captions_shrink_until_they_fit() {
        let base = Overlay { viewport: (800.0, 640.0), ..Overlay::default() };
        let short = marks(&Overlay { caption: Some("Sign up".into()), ..base.clone() });
        assert_eq!(short[0], Mark::Pill(Rect::new(347.0, 563.0, 106.0, 45.0), 12.0 * 20.0 / 18.0 + 4.0, CAPTION));
        assert_eq!(short[1], Mark::Text("Sign up".into(), 365.0, 593.0));
        let long = marks(&Overlay { caption: Some("word ".repeat(40)), caption_top: true, ..base });
        let Mark::Pill(rect, ..) = &long[0] else { panic!("{long:?}") };
        assert!(rect.width <= 752.0 && rect.y + rect.height == 78.0, "{rect:?}");
    }

    #[test]
    fn highlights_and_keys_have_their_own_places() {
        let rect = Rect::new(50.0, 100.0, 80.0, 40.0);
        let overlay = Overlay {
            viewport: (800.0, 640.0),
            highlight: Some(HighlightBox { rect, label: Some("Save".into()) }),
            keys: Some("Enter".into()),
            ..Overlay::default()
        };
        let marks = marks(&overlay);
        assert_eq!(marks[0], Mark::Outline(rect, 3.0));
        let Mark::Pill(label, ..) = &marks[1] else { panic!("{marks:?}") };
        assert_eq!((label.x + label.width / 2.0, label.y + label.height), (90.0, 94.0));
        let Mark::Pill(chip, ..) = &marks[3] else { panic!("{marks:?}") };
        assert_eq!((chip.x + chip.width, chip.y + chip.height), (776.0, 616.0));
    }

    #[test]
    fn broken_numbers_draw_nothing() {
        let rect = Rect::new(f64::NAN, 0.0, f64::INFINITY, -1.0);
        let highlight = Some(HighlightBox { rect, label: Some("Save".into()) });
        assert!(marks(&Overlay { highlight, ..Overlay::default() }).is_empty());
    }

    #[test]
    fn long_text_is_shortened() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("a long caption", 9), "a long...");
    }

    #[test]
    fn sizes_are_even_and_keep_their_shape() {
        assert_eq!([even(0), even(17), even(641)], [16, 16, 640]);
        assert_eq!(fit_width(800, 600, 1000), (800, 600));
        assert_eq!(fit_width(1280, 801, 320), (320, 201));
        assert_eq!(fit_width(100, 50, 0), (1, 1));
        assert_eq!(fit_width(0, 0, 320), (0, 0));
    }
}
