#![allow(non_upper_case_globals, non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::path::Path;

use block2::RcBlock;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::{NSError, NSString};

use super::{class, file_url};
use crate::macos::strings::ns;

pub type CFTypeRef = *const c_void;
pub type CGContextRef = *mut c_void;
pub type CGImageRef = *mut c_void;
pub type CGColorSpaceRef = *mut c_void;
pub type CGPathRef = *mut c_void;
pub type CTFontRef = *mut c_void;
pub type CTLineRef = *mut c_void;
pub type CVPixelBufferRef = *mut c_void;
pub type CVPixelBufferPoolRef = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

impl CGRect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        CGRect { origin: CGPoint { x, y }, size: CGSize { width, height } }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CMTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

impl CMTime {
    pub fn millis(ms: u64) -> Self {
        CMTime { value: i64::try_from(ms).unwrap_or(i64::MAX), timescale: 1000, flags: 1, epoch: 0 }
    }
}

pub const BITMAP_PREMULTIPLIED_FIRST_LITTLE: u32 = 2 | (2 << 12);
pub const PIXEL_FORMAT_BGRA: u32 = u32::from_be_bytes(*b"BGRA");
pub const CT_FONT_SYSTEM: u32 = 2;
pub const CT_FONT_EMPHASIZED_SYSTEM: u32 = 3;
pub const PATH_FILL_STROKE: i32 = 3;
pub const WRITER_COMPLETED: isize = 2;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFAttributedStringCreate(alloc: CFTypeRef, text: CFTypeRef, attributes: CFTypeRef) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    pub fn CGColorSpaceRelease(space: CGColorSpaceRef);
    pub fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    pub fn CGBitmapContextCreateImage(context: CGContextRef) -> CGImageRef;
    pub fn CGBitmapContextGetData(context: CGContextRef) -> *mut c_void;
    pub fn CGBitmapContextGetBytesPerRow(context: CGContextRef) -> usize;
    pub fn CGContextRelease(context: CGContextRef);
    pub fn CGImageRelease(image: CGImageRef);
    pub fn CGContextDrawImage(context: CGContextRef, rect: CGRect, image: CGImageRef);
    pub fn CGContextSetInterpolationQuality(context: CGContextRef, quality: i32);
    pub fn CGContextSetRGBFillColor(context: CGContextRef, red: f64, green: f64, blue: f64, alpha: f64);
    pub fn CGContextSetRGBStrokeColor(context: CGContextRef, red: f64, green: f64, blue: f64, alpha: f64);
    pub fn CGContextFillRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextSetLineWidth(context: CGContextRef, width: f64);
    pub fn CGContextSetLineJoin(context: CGContextRef, join: i32);
    pub fn CGContextBeginPath(context: CGContextRef);
    pub fn CGContextMoveToPoint(context: CGContextRef, x: f64, y: f64);
    pub fn CGContextAddLineToPoint(context: CGContextRef, x: f64, y: f64);
    pub fn CGContextClosePath(context: CGContextRef);
    pub fn CGContextDrawPath(context: CGContextRef, mode: i32);
    pub fn CGContextFillPath(context: CGContextRef);
    pub fn CGContextStrokeEllipseInRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextFillEllipseInRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextStrokeRectWithWidth(context: CGContextRef, rect: CGRect, width: f64);
    pub fn CGContextAddPath(context: CGContextRef, path: CGPathRef);
    pub fn CGContextSaveGState(context: CGContextRef);
    pub fn CGContextRestoreGState(context: CGContextRef);
    pub fn CGContextSetTextPosition(context: CGContextRef, x: f64, y: f64);
    pub fn CGPathCreateWithRoundedRect(rect: CGRect, corner_width: f64, corner_height: f64, transform: *const c_void) -> CGPathRef;
    pub fn CGPathRelease(path: CGPathRef);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    pub static kCTFontAttributeName: CFTypeRef;
    pub static kCTForegroundColorFromContextAttributeName: CFTypeRef;
    pub fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: CFTypeRef) -> CTFontRef;
    pub fn CTLineCreateWithAttributedString(text: CFTypeRef) -> CTLineRef;
    pub fn CTLineGetTypographicBounds(line: CTLineRef, ascent: *mut f64, descent: *mut f64, leading: *mut f64) -> f64;
    pub fn CTLineDraw(line: CTLineRef, context: CGContextRef);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    pub static kCGImagePropertyGIFDictionary: CFTypeRef;
    pub static kCGImagePropertyGIFDelayTime: CFTypeRef;
    pub static kCGImagePropertyGIFUnclampedDelayTime: CFTypeRef;
    pub static kCGImagePropertyGIFLoopCount: CFTypeRef;
    pub static kCGImageDestinationLossyCompressionQuality: CFTypeRef;
    pub fn CGImageDestinationCreateWithURL(url: CFTypeRef, kind: CFTypeRef, count: usize, options: CFTypeRef) -> *mut c_void;
    pub fn CGImageDestinationSetProperties(destination: *mut c_void, properties: CFTypeRef);
    pub fn CGImageDestinationAddImage(destination: *mut c_void, image: CGImageRef, properties: CFTypeRef);
    pub fn CGImageDestinationFinalize(destination: *mut c_void) -> bool;
    pub fn CGImageSourceCreateWithURL(url: CFTypeRef, options: CFTypeRef) -> *mut c_void;
    pub fn CGImageSourceCreateImageAtIndex(source: *mut c_void, index: usize, options: CFTypeRef) -> CGImageRef;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    pub static kCVPixelBufferPixelFormatTypeKey: CFTypeRef;
    pub static kCVPixelBufferWidthKey: CFTypeRef;
    pub static kCVPixelBufferHeightKey: CFTypeRef;
    pub fn CVPixelBufferPoolCreatePixelBuffer(alloc: CFTypeRef, pool: CVPixelBufferPoolRef, out: *mut CVPixelBufferRef) -> i32;
    pub fn CVPixelBufferCreate(
        alloc: CFTypeRef,
        width: usize,
        height: usize,
        format: u32,
        attributes: CFTypeRef,
        out: *mut CVPixelBufferRef,
    ) -> i32;
    pub fn CVPixelBufferLockBaseAddress(buffer: CVPixelBufferRef, flags: u64) -> i32;
    pub fn CVPixelBufferUnlockBaseAddress(buffer: CVPixelBufferRef, flags: u64) -> i32;
    pub fn CVPixelBufferGetBaseAddress(buffer: CVPixelBufferRef) -> *mut c_void;
    pub fn CVPixelBufferGetBytesPerRow(buffer: CVPixelBufferRef) -> usize;
    pub fn CVPixelBufferRelease(buffer: CVPixelBufferRef);
    pub fn CVPixelBufferRetain(buffer: CVPixelBufferRef) -> CVPixelBufferRef;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    pub static kCMTimeZero: CMTime;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    pub static AVFileTypeMPEG4: &'static NSString;
    pub static AVMediaTypeVideo: &'static NSString;
    pub static AVVideoAllowFrameReorderingKey: &'static NSString;
    pub static AVVideoCodecKey: &'static NSString;
    pub static AVVideoCodecTypeH264: &'static NSString;
    pub static AVVideoCompressionPropertiesKey: &'static NSString;
    pub static AVVideoWidthKey: &'static NSString;
    pub static AVVideoHeightKey: &'static NSString;
}

#[link(name = "PDFKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
}

pub fn as_cf<T: objc2::Message>(object: &T) -> CFTypeRef {
    std::ptr::from_ref(object).cast()
}

pub unsafe fn send_time(receiver: &AnyObject, selector: Sel, time: CMTime) {
    let function: unsafe extern "C" fn(*const AnyObject, Sel, CMTime) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { function(receiver, selector, time) }
}

pub unsafe fn append_pixels(adaptor: &AnyObject, buffer: CVPixelBufferRef, time: CMTime) -> bool {
    let function: unsafe extern "C" fn(*const AnyObject, Sel, CVPixelBufferRef, CMTime) -> Bool =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { function(adaptor, sel!(appendPixelBuffer:withPresentationTime:), buffer, time) }.as_bool()
}

pub unsafe fn pixel_pool(adaptor: &AnyObject) -> CVPixelBufferPoolRef {
    let function: unsafe extern "C" fn(*const AnyObject, Sel) -> CVPixelBufferPoolRef =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { function(adaptor, sel!(pixelBufferPool)) }
}

pub unsafe fn cg_image_of(image: &AnyObject) -> CGImageRef {
    let function: unsafe extern "C" fn(*const AnyObject, Sel, *mut CGRect, *const AnyObject, *const AnyObject) -> CGImageRef =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { function(image, sel!(CGImageForProposedRect:context:hints:), std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) }
}

pub fn pdf_text(path: &Path) -> Option<String> {
    let class = class(c"PDFDocument")?;
    autoreleasepool(|_| {
        let url = file_url(path);
        let allocated: Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
        let document: Option<Retained<AnyObject>> = unsafe { msg_send![allocated, initWithURL: &*url] };
        let document = document?;
        let text: Option<Retained<NSString>> = unsafe { msg_send![&*document, string] };
        text.map(|text| text.to_string())
    })
}

pub fn notify(title: &str, body: &str) -> bool {
    let Some(bundle_class) = class(c"NSBundle") else {
        return false;
    };
    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![bundle_class, mainBundle] };
    let identifier: Option<Retained<NSString>> = bundle.and_then(|bundle| unsafe { msg_send![&*bundle, bundleIdentifier] });
    if identifier.is_none() {
        return false;
    }
    let (Some(center_class), Some(content_class), Some(request_class)) =
        (class(c"UNUserNotificationCenter"), class(c"UNMutableNotificationContent"), class(c"UNNotificationRequest"))
    else {
        return false;
    };
    let center: Option<Retained<AnyObject>> = unsafe { msg_send![center_class, currentNotificationCenter] };
    let Some(center) = center else {
        return false;
    };
    let content: Retained<AnyObject> = unsafe { msg_send![content_class, new] };
    unsafe {
        let _: () = msg_send![&*content, setTitle: &*ns(title)];
        let _: () = msg_send![&*content, setBody: &*ns(body)];
    }
    let identifier = ns(&format!("orbweave-{}", orbweave_sys::random_u64()));
    let request: Option<Retained<AnyObject>> = unsafe {
        msg_send![request_class, requestWithIdentifier: &*identifier, content: &*content, trigger: std::ptr::null::<AnyObject>()]
    };
    let Some(request) = request else {
        return false;
    };
    let granted = RcBlock::new(move |_granted: Bool, _error: *mut NSError| {});
    let added = RcBlock::new(move |_error: *mut NSError| {});
    let alert_and_sound: usize = (1 << 2) | (1 << 1);
    unsafe {
        let _: () = msg_send![&*center, requestAuthorizationWithOptions: alert_and_sound, completionHandler: &*granted];
        let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: &*added];
    }
    true
}
