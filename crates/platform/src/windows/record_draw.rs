use std::cell::RefCell;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR,
    GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICBitmapSource, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeFant, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Interface, PWSTR, Result as WinResult, w};

use super::super::capture::read_stream;
use super::super::strings::{error_text, wide};
use crate::overlay_layout::{Bitmap, LineSize, Painter, Rgba, fit_width, paint};
use crate::record_plan::single_line;
use crate::slices::env::Overlay;
use crate::types::Rect;

const DPI: f32 = 96.0;
const TEXT_LIMIT: f32 = 65_536.0;

pub(crate) struct Com(());

impl Com {
    pub(crate) fn enter() -> Result<Com, String> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().map(|()| Com(())).map_err(|error| error_text(&error))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn unreadable(error: windows::core::Error) -> String {
    format!("the page image could not be read: {}", error_text(&error))
}

fn undrawn(error: windows::core::Error) -> String {
    format!("the frame could not be drawn: {}", error_text(&error))
}

fn unencoded(error: windows::core::Error) -> String {
    format!("the image could not be encoded as JPEG: {}", error_text(&error))
}

fn side(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

pub(crate) struct Images(IWICImagingFactory);

impl Images {
    pub(crate) fn new() -> Result<Images, String> {
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map(Images)
            .map_err(|error| format!("Windows imaging is not available: {}", error_text(&error)))
    }

    fn decode(&self, png: &[u8]) -> Result<IWICBitmapSource, String> {
        let stream = unsafe { SHCreateMemStream(Some(png)) }.ok_or("no memory for the page image")?;
        unsafe {
            self.0
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
                .and_then(|decoder| decoder.GetFrame(0))
                .and_then(|frame| WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &frame))
                .map_err(unreadable)
        }
    }

    pub(crate) fn page_jpeg(&self, png: &[u8], max_width: u32, quality: f64) -> Result<Vec<u8>, String> {
        let page = self.decode(png)?;
        let (mut width, mut height) = (0, 0);
        unsafe { page.GetSize(&mut width, &mut height) }.map_err(unreadable)?;
        let full = (width as usize, height as usize);
        let fitted = fit_width(full.0, full.1, max_width);
        if fitted == full {
            return self.encode(&page, fitted, quality);
        }
        let scaled = unsafe {
            self.0.CreateBitmapScaler().and_then(|scaler| {
                scaler.Initialize(&page, side(fitted.0), side(fitted.1), WICBitmapInterpolationModeFant)?;
                scaler.cast::<IWICBitmapSource>()
            })
        };
        self.encode(&scaled.map_err(unreadable)?, fitted, quality)
    }

    pub(crate) fn jpeg(&self, bitmap: &Bitmap, quality: f64) -> Result<Vec<u8>, String> {
        if bitmap.pixels.is_empty() {
            return Err("the image is empty".to_string());
        }
        let (width, height) = (side(bitmap.width), side(bitmap.height));
        let bytes = unsafe { std::slice::from_raw_parts(bitmap.pixels.as_ptr().cast(), bitmap.pixels.len() * 4) };
        let source = unsafe { self.0.CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat32bppBGR, width * 4, bytes) };
        let source = source.and_then(|bitmap| bitmap.cast::<IWICBitmapSource>()).map_err(unencoded)?;
        self.encode(&source, (bitmap.width, bitmap.height), quality)
    }

    fn encode(&self, source: &IWICBitmapSource, size: (usize, usize), quality: f64) -> Result<Vec<u8>, String> {
        let stream = unsafe { SHCreateMemStream(None) }.ok_or("no memory for the JPEG")?;
        let mut name = wide("ImageQuality");
        let option = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
        let quality = VARIANT::from(quality.clamp(0.05, 1.0) as f32);
        let write = || -> WinResult<()> {
            let (mut frame, mut options) = (None, None);
            let mut format = GUID_WICPixelFormat24bppBGR;
            unsafe {
                let encoder = self.0.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
                encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
                encoder.CreateNewFrame(&mut frame, &mut options)?;
                let frame = frame.ok_or_else(windows::core::Error::empty)?;
                if let Some(options) = &options {
                    options.Write(1, &option, &quality)?;
                }
                frame.Initialize(options.as_ref())?;
                frame.SetSize(side(size.0), side(size.1))?;
                frame.SetPixelFormat(&mut format)?;
                frame.WriteSource(&WICConvertBitmapSource(&format, source)?, std::ptr::null())?;
                frame.Commit()?;
                encoder.Commit()
            }
        };
        write().map_err(unencoded)?;
        read_stream(&stream)
    }
}

pub(crate) struct Artist {
    images: Images,
    shapes: ID2D1Factory,
    letters: IDWriteFactory,
    round: ID2D1StrokeStyle,
    surface: IWICBitmap,
    target: ID2D1RenderTarget,
    width: usize,
    height: usize,
}

impl Artist {
    pub(crate) fn new(width: usize, height: usize) -> Result<Artist, String> {
        let images = Images::new()?;
        let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
        let properties = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: format,
            dpiX: DPI,
            dpiY: DPI,
            ..Default::default()
        };
        let joined = D2D1_STROKE_STYLE_PROPERTIES { lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
        let build = |images: Images| -> WinResult<Artist> {
            unsafe {
                let shapes: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                let letters: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                let round = shapes.CreateStrokeStyle(&joined, None)?;
                let surface = images.0.CreateBitmap(side(width), side(height), &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
                let target = shapes.CreateWicBitmapRenderTarget(&surface, &properties)?;
                target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                Ok(Artist { images, shapes, letters, round, surface, target, width, height })
            }
        };
        build(images).map_err(undrawn)
    }

    pub(crate) fn images(&self) -> &Images {
        &self.images
    }

    pub(crate) fn compose(&self, out: &mut Bitmap, png: &[u8], overlay: &Overlay) -> Result<(), String> {
        let page = self.images.decode(png)?;
        let page = unsafe { self.target.CreateBitmapFromWicBitmap(&page, None) }.map_err(unreadable)?;
        let mut canvas = Canvas { artist: self, page, failure: RefCell::new(None) };
        unsafe { self.target.BeginDraw() };
        paint(&mut canvas, self.width, self.height, overlay);
        let drawn = unsafe { self.target.EndDraw(None, None) };
        drawn.and(canvas.failure.into_inner().map_or(Ok(()), Err)).map_err(undrawn)?;
        out.resize(self.width, self.height);
        let bytes = unsafe { std::slice::from_raw_parts_mut(out.pixels.as_mut_ptr().cast::<u8>(), out.pixels.len() * 4) };
        unsafe { self.surface.CopyPixels(std::ptr::null(), side(self.width * 4), bytes) }.map_err(undrawn)
    }
}

struct Canvas<'a> {
    artist: &'a Artist,
    page: ID2D1Bitmap,
    failure: RefCell<Option<windows::core::Error>>,
}

fn edges(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: rect.x as f32, top: rect.y as f32, right: (rect.x + rect.width) as f32, bottom: (rect.y + rect.height) as f32 }
}

fn ellipse(center: (f64, f64), radius: f64) -> D2D1_ELLIPSE {
    let mut ellipse = D2D1_ELLIPSE { radiusX: radius as f32, radiusY: radius as f32, ..Default::default() };
    ellipse.point.X = center.0 as f32;
    ellipse.point.Y = center.1 as f32;
    ellipse
}

impl Canvas<'_> {
    fn keep<T>(&self, result: WinResult<T>) -> Option<T> {
        result.map_err(|error| self.failure.borrow_mut().get_or_insert(error).code()).ok()
    }

    fn brush(&self, color: Rgba) -> Option<ID2D1SolidColorBrush> {
        let color = D2D1_COLOR_F { r: color.0 as f32, g: color.1 as f32, b: color.2 as f32, a: color.3 as f32 };
        self.keep(unsafe { self.artist.target.CreateSolidColorBrush(&color, None) })
    }

    fn lay_out(&self, text: &str, size: f64, bold: bool) -> WinResult<(IDWriteTextLayout, LineSize)> {
        let text: Vec<u16> = single_line(text).encode_utf16().collect();
        let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let mut lines = [DWRITE_LINE_METRICS::default()];
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let mut count = 0;
        unsafe {
            let format = self.artist.letters.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
                w!("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout = self.artist.letters.CreateTextLayout(&text, &format, TEXT_LIMIT, TEXT_LIMIT)?;
            layout.GetMetrics(&mut metrics)?;
            layout.GetLineMetrics(Some(&mut lines), &mut count)?;
            let ascent = f64::from(lines[0].baseline);
            let descent = f64::from(lines[0].height) - ascent;
            Ok((layout, LineSize { width: f64::from(metrics.widthIncludingTrailingWhitespace), ascent, descent }))
        }
    }

    fn shape(&self, points: &[(f64, f64)]) -> WinResult<ID2D1PathGeometry> {
        let points: Vec<_> = points.iter().map(|point| ellipse(*point, 0.0).point).collect();
        unsafe {
            let shape = self.artist.shapes.CreatePathGeometry()?;
            let sink = shape.Open()?;
            sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&points[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(shape)
        }
    }
}

pub(crate) struct Line(Option<(IDWriteTextLayout, f64)>);

impl Painter for Canvas<'_> {
    type Line = Line;

    fn line(&self, text: &str, size: f64, bold: bool) -> (Line, LineSize) {
        match self.keep(self.lay_out(text, size, bold)) {
            Some((layout, size)) => (Line(Some((layout, size.ascent))), size),
            None => (Line(None), LineSize::default()),
        }
    }

    fn draw_line(&self, line: &Line, x: f64, baseline: f64, color: Rgba) {
        if let (Some((layout, ascent)), Some(brush)) = (&line.0, self.brush(color)) {
            let origin = ellipse((x, baseline - ascent), 0.0).point;
            unsafe { self.artist.target.DrawTextLayout(origin, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
        }
    }

    fn draw_page(&mut self, area: Rect) {
        let area = edges(area);
        unsafe { self.artist.target.DrawBitmap(&self.page, Some(&area), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
    }

    fn fill_rect(&self, rect: Rect, color: Rgba) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.artist.target.FillRectangle(&edges(rect), &brush) };
        }
    }

    fn stroke_rect(&self, rect: Rect, width: f64, color: Rgba) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.artist.target.DrawRectangle(&edges(rect), &brush, width as f32, None) };
        }
    }

    fn fill_round_rect(&self, rect: Rect, radius: f64, color: Rgba) {
        if let Some(brush) = self.brush(color) {
            let rounded = D2D1_ROUNDED_RECT { rect: edges(rect), radiusX: radius as f32, radiusY: radius as f32 };
            unsafe { self.artist.target.FillRoundedRectangle(&rounded, &brush) };
        }
    }

    fn fill_circle(&self, center: (f64, f64), radius: f64, color: Rgba) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.artist.target.FillEllipse(&ellipse(center, radius), &brush) };
        }
    }

    fn stroke_circle(&self, center: (f64, f64), radius: f64, width: f64, color: Rgba) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.artist.target.DrawEllipse(&ellipse(center, radius), &brush, width as f32, None) };
        }
    }

    fn outlined_polygon(&self, points: &[(f64, f64)], fill: Rgba, width: f64, outline: Rgba) {
        if let (Some(shape), Some(fill), Some(outline)) = (self.keep(self.shape(points)), self.brush(fill), self.brush(outline)) {
            unsafe {
                self.artist.target.FillGeometry(&shape, &fill, None);
                self.artist.target.DrawGeometry(&shape, &outline, width as f32, &self.artist.round);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slices::env::{BarStyle, HighlightBox, Ripple};

    const TOP: u32 = 0xff20_8040;
    const BOTTOM: u32 = 0xff80_2040;

    fn page_image(images: &Images) -> Vec<u8> {
        let pixels = [vec![TOP; 200 * 80], vec![BOTTOM; 200 * 80]].concat();
        images.jpeg(&Bitmap { width: 200, height: 160, pixels }, 1.0).unwrap()
    }

    fn near(pixel: u32, wanted: u32) -> bool {
        pixel.to_be_bytes().iter().zip(wanted.to_be_bytes()).all(|(channel, wanted)| channel.abs_diff(wanted) <= 6)
    }

    fn drawn(overlay: &Overlay) -> Bitmap {
        let artist = Artist::new(400, 340).unwrap();
        let mut out = Bitmap::default();
        artist.compose(&mut out, &page_image(artist.images()), overlay).unwrap();
        out
    }

    fn at(bitmap: &Bitmap, x: usize, y: usize) -> u32 {
        bitmap.pixels[y * bitmap.width + x]
    }

    fn changed(bitmap: &Bitmap, rows: std::ops::Range<usize>) -> bool {
        let plain = |row: usize| if row < 170 { TOP } else { BOTTOM };
        rows.into_iter().any(|row| !(168..=172).contains(&row) && (0..bitmap.width).any(|x| !near(at(bitmap, x, row), plain(row))))
    }

    #[test]
    fn the_page_fills_the_frame_below_the_bar() {
        let _com = Com::enter().unwrap();
        assert!(!changed(&drawn(&Overlay { viewport: (400.0, 340.0), ..Overlay::default() }), 0..340));
        let framed =
            drawn(&Overlay { viewport: (400.0, 300.0), bar: BarStyle::Window, url: "https://example.com".into(), ..Overlay::default() });
        assert_eq!(at(&framed, 2, 2), 0xff19_191c);
        assert_eq!(at(&framed, 18, 20), 0xffff_5f57);
        assert!(near(at(&framed, 2, 45), TOP) && near(at(&framed, 2, 330), BOTTOM));
    }

    #[test]
    fn each_overlay_part_lands_where_it_points() {
        let _com = Com::enter().unwrap();
        let base = Overlay { viewport: (400.0, 340.0), ..Overlay::default() };
        let cursor = drawn(&Overlay { cursor: Some((100.0, 100.0)), ..base.clone() });
        assert_eq!(at(&cursor, 103, 108), 0xffff_ffff);
        assert!(!changed(&cursor, 0..97) && !changed(&cursor, 124..340));
        let ripples = drawn(&Overlay { ripples: vec![Ripple { x: 200.0, y: 220.0, progress: 0.5 }], ..base.clone() });
        assert!(changed(&ripples, 198..242) && !changed(&ripples, 0..195) && !changed(&ripples, 245..340));
        let caption = drawn(&Overlay { caption: Some("Signing up".into()), ..base.clone() });
        assert!(changed(&caption, 250..308) && !changed(&caption, 0..240) && !changed(&caption, 309..340));
        let keys = drawn(&Overlay { keys: Some("Enter".into()), ..base.clone() });
        assert!(changed(&keys, 280..316) && !changed(&keys, 0..270) && !changed(&keys, 317..340));
        let bright = |pixel: &u32| pixel.to_be_bytes()[1..].iter().all(|channel| *channel > 0xb0);
        assert!(caption.pixels.iter().any(bright) && keys.pixels.iter().any(bright));
        let rect = Rect::new(50.0, 100.0, 80.0, 40.0);
        let highlight = drawn(&Overlay { highlight: Some(HighlightBox { rect, label: Some("Save".into()) }), ..base });
        assert_eq!(at(&highlight, 90, 100), 0xff81_8cf8);
        assert!(changed(&highlight, 65..94) && !changed(&highlight, 142..340));
    }

    #[test]
    fn the_same_frame_is_drawn_the_same_way_twice() {
        let _com = Com::enter().unwrap();
        let overlay = Overlay { caption: Some("Signing up".into()), cursor: Some((40.0, 40.0)), ..Overlay::default() };
        assert!(drawn(&overlay).pixels == drawn(&overlay).pixels);
    }

    #[test]
    fn page_images_are_scaled_into_jpegs() {
        let _com = Com::enter().unwrap();
        let images = Images::new().unwrap();
        let page = page_image(&images);
        assert!(page.starts_with(&[0xff, 0xd8, 0xff]) && page.ends_with(&[0xff, 0xd9]));
        let size = |bytes: &[u8]| {
            let (mut width, mut height) = (0, 0);
            unsafe { images.decode(bytes).unwrap().GetSize(&mut width, &mut height) }.unwrap();
            (width, height)
        };
        assert_eq!(size(&images.page_jpeg(&page, 100, 0.6).unwrap()), (100, 80));
        assert_eq!(size(&images.page_jpeg(&page, 900, 0.6).unwrap()), (200, 160));
        let noise = Bitmap { width: 64, height: 64, pixels: (0..64 * 64u32).map(|at| at.wrapping_mul(2_654_435_761)).collect() };
        assert!(images.jpeg(&noise, 0.1).unwrap().len() < images.jpeg(&noise, 0.9).unwrap().len());
        assert!(images.page_jpeg(b"not an image", 100, 0.6).is_err() && images.jpeg(&Bitmap::default(), 0.6).is_err());
    }
}
