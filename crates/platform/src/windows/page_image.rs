use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA,
    GUID_WICPixelFormat32bppPBGRA, GUID_WICPixelFormat32bppRGBA, IWICBitmapFrameEncode, IWICBitmapSource, IWICImagingFactory,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IStream};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Interface, PWSTR, Result as WinResult};

use super::capture::read_stream;
use super::strings::{error_text, wide};
use crate::page_rules::{check_pixels, check_size, scaled_size};
use crate::slices::page::{ImageFormat, Rgba};

fn factory() -> WinResult<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn first_frame(factory: &IWICImagingFactory, bytes: &[u8]) -> Option<(IWICBitmapSource, u32, u32)> {
    let (mut width, mut height) = (0u32, 0u32);
    unsafe {
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame: IWICBitmapSource = decoder.GetFrame(0).ok()?.cast().ok()?;
        frame.GetSize(&mut width, &mut height).ok()?;
        Some((frame, width, height))
    }
}

fn scaled(factory: &IWICImagingFactory, source: &IWICBitmapSource, width: u32, height: u32) -> WinResult<IWICBitmapSource> {
    unsafe {
        let premultiplied = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, source)?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&premultiplied, width, height, WICBitmapInterpolationModeFant)?;
        scaler.cast()
    }
}

fn read_rgba(source: &IWICBitmapSource, width: u32, height: u32) -> WinResult<Rgba> {
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    unsafe { WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, source)?.CopyPixels(std::ptr::null(), width * 4, &mut pixels)? };
    Ok(Rgba { width, height, pixels })
}

pub(crate) fn decode(bytes: &[u8], width: Option<u32>) -> Result<Rgba, String> {
    let factory = factory().map_err(|error| error_text(&error))?;
    let (frame, source_width, source_height) = first_frame(&factory, bytes).ok_or_else(|| "the image could not be decoded".to_string())?;
    let (width, height) = scaled_size(source_width, source_height, width);
    check_size(width, height)?;
    let source = if (width, height) == (source_width, source_height) { Ok(frame) } else { scaled(&factory, &frame, width, height) };
    source
        .and_then(|source| read_rgba(&source, width, height))
        .map_err(|error| format!("the image could not be drawn: {}", error_text(&error)))
}

fn set_quality(options: &IPropertyBag2, quality: f64) -> WinResult<()> {
    let mut name = wide("ImageQuality");
    let option = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..PROPBAG2::default() };
    unsafe { options.Write(1, &option, &VARIANT::from(quality.clamp(0.0, 1.0) as f32)) }
}

fn write(image: &Rgba, format: ImageFormat, quality: f64, stream: &IStream) -> WinResult<()> {
    let factory = factory()?;
    let (container, mut pixel_format) = match format {
        ImageFormat::Png => (GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA),
        ImageFormat::Jpeg => (GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR),
    };
    unsafe {
        let bitmap =
            factory.CreateBitmapFromMemory(image.width, image.height, &GUID_WICPixelFormat32bppRGBA, image.width * 4, &image.pixels)?;
        let encoder = factory.CreateEncoder(&container, std::ptr::null())?;
        encoder.Initialize(stream, WICBitmapEncoderNoCache)?;
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        if let (ImageFormat::Jpeg, Some(options)) = (format, &options) {
            set_quality(options, quality)?;
        }
        frame.Initialize(options.as_ref())?;
        frame.SetSize(image.width, image.height)?;
        frame.SetPixelFormat(&mut pixel_format)?;
        frame.WriteSource(&WICConvertBitmapSource(&pixel_format, &bitmap)?, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    }
}

pub(crate) fn encode(image: &Rgba, format: ImageFormat, quality: f64) -> Result<Vec<u8>, String> {
    check_pixels(image)?;
    let stream = unsafe { SHCreateMemStream(None) }.ok_or_else(|| "the bitmap could not be allocated".to_string())?;
    write(image, format, quality, &stream).map_err(|error| format!("the image could not be encoded: {}", error_text(&error)))?;
    read_stream(&stream)
}
