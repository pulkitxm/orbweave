use std::path::Path;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSImageCompressionFactor, NSImageInterpolation,
};
use objc2_foundation::{NSData, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};
use objc2_web_kit::{WKUserScript, WKUserScriptInjectionTime};

use super::dispatch::{self, Pending};
use super::strings::{error_message, ns};
use crate::slices::page::{ImageFormat, PrintOptions, Rgba};
use crate::types::{Reply, UserScript, WebViewId};

const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(60);
const PRINT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_PIXELS: u64 = 120_000_000;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSPrintJobSavingURL: &'static NSString;
    static NSPrintSaveJob: &'static NSString;
}

fn bitmap(width: u32, height: u32) -> Result<Retained<NSBitmapImageRep>, String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("image size {width}x{height} is out of range"));
    }
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            width as isize * 4,
            32,
        )
    };
    rep.ok_or_else(|| "the bitmap could not be allocated".to_string())
}

fn read_pixels(rep: &NSBitmapImageRep, width: u32, height: u32) -> Vec<u8> {
    let row = width as usize * 4;
    let stride = usize::try_from(rep.bytesPerRow()).unwrap_or(row);
    let data = rep.bitmapData();
    let mut pixels = Vec::with_capacity(row * height as usize);
    if data.is_null() {
        return vec![0; row * height as usize];
    }
    for y in 0..height as usize {
        let slice = unsafe { std::slice::from_raw_parts(data.add(y * stride), row) };
        pixels.extend_from_slice(slice);
    }
    pixels
}

fn scaled_size(width: u32, height: u32, target: Option<u32>) -> (u32, u32) {
    match target {
        Some(target) if target > 0 && target < width => {
            let scaled = (f64::from(height) * f64::from(target) / f64::from(width)).round().max(1.0);
            (target, scaled as u32)
        }
        _ => (width, height),
    }
}

struct MainOnly(Box<dyn FnOnce(bool)>);

unsafe impl Send for MainOnly {}

impl MainOnly {
    fn run(self, success: bool) {
        (self.0)(success);
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "OrbweavePrintDelegate"]
    #[ivars = std::sync::Mutex<Option<MainOnly>>]
    struct PrintDelegate;

    unsafe impl NSObjectProtocol for PrintDelegate {}

    impl PrintDelegate {
        #[unsafe(method(printOperationDidRun:success:contextInfo:))]
        fn did_run(&self, _operation: *mut AnyObject, success: Bool, _context: *mut std::ffi::c_void) {
            let done = self.ivars().lock().ok().and_then(|mut slot| slot.take());
            if let Some(done) = done {
                let success = success.as_bool();
                dispatch::Proxy::new().send(Box::new(move |_app| done.run(success)));
            }
        }
    }
);

impl PrintDelegate {
    fn new(done: Box<dyn FnOnce(bool)>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(std::sync::Mutex::new(Some(MainOnly(done))));
        unsafe { msg_send![super(this), init] }
    }
}

impl super::App {
    pub fn decode_image(&self, bytes: &[u8], width: Option<u32>) -> Result<Rgba, String> {
        let data = NSData::with_bytes(bytes);
        let source = NSBitmapImageRep::imageRepWithData(&data).ok_or_else(|| "the image could not be decoded".to_string())?;
        let source_width = u32::try_from(source.pixelsWide()).unwrap_or(0);
        let source_height = u32::try_from(source.pixelsHigh()).unwrap_or(0);
        let (target_width, target_height) = scaled_size(source_width, source_height, width);
        let target = bitmap(target_width, target_height)?;
        let context =
            NSGraphicsContext::graphicsContextWithBitmapImageRep(&target).ok_or_else(|| "the bitmap has no drawing context".to_string())?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        context.setImageInterpolation(NSImageInterpolation::High);
        let drawn = source.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(f64::from(target_width), f64::from(target_height))));
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        if !drawn {
            return Err("the image could not be drawn".into());
        }
        Ok(Rgba { width: target_width, height: target_height, pixels: read_pixels(&target, target_width, target_height) })
    }

    pub fn encode_image(&self, image: &Rgba, format: ImageFormat, quality: f64) -> Result<Vec<u8>, String> {
        let expected = image.width as usize * image.height as usize * 4;
        if image.pixels.len() != expected {
            return Err(format!("the pixel buffer holds {} bytes, expected {expected}", image.pixels.len()));
        }
        let rep = bitmap(image.width, image.height)?;
        let stride = usize::try_from(rep.bytesPerRow()).unwrap_or(image.width as usize * 4);
        let data = rep.bitmapData();
        if data.is_null() {
            return Err("the bitmap has no pixel storage".into());
        }
        let row = image.width as usize * 4;
        for y in 0..image.height as usize {
            unsafe { std::ptr::copy_nonoverlapping(image.pixels.as_ptr().add(y * row), data.add(y * stride), row) };
        }
        let encoded = match format {
            ImageFormat::Png => unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) },
            ImageFormat::Jpeg => {
                let factor = NSNumber::new_f64(quality.clamp(0.0, 1.0));
                let properties = NSDictionary::from_slices(&[unsafe { NSImageCompressionFactor }], &[&*factor as &AnyObject]);
                unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties) }
            }
        };
        encoded.map(|data| data.to_vec()).ok_or_else(|| "the image could not be encoded".to_string())
    }

    pub fn web_archive(&mut self, id: WebViewId, reply: Reply<Vec<u8>>) {
        let Some(entry) = self.web_view_entry(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let pending = Pending::new(self.main_thread(), reply, ARCHIVE_TIMEOUT);
        let block = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
            let result = match (unsafe { data.as_ref() }, unsafe { error.as_ref() }) {
                (_, Some(error)) => Err(error_message(error)),
                (Some(data), None) => Ok(data.to_vec()),
                (None, None) => Err("the web archive is empty".to_string()),
            };
            pending.settle(result);
        });
        unsafe { entry.view.createWebArchiveDataWithCompletionHandler(&block) };
    }

    pub fn print_to_pdf(&mut self, id: WebViewId, options: PrintOptions, path: &Path, reply: Reply<()>) {
        let mtm = self.main_thread();
        let Some(entry) = self.web_view_entry(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let view = entry.view.clone();
        let Some(window) = view.window() else {
            dispatch::fail_later(reply, "the web view has no window to print from");
            return;
        };
        let Some(class) = AnyClass::get(c"NSPrintInfo") else {
            dispatch::fail_later(reply, "NSPrintInfo is not available");
            return;
        };
        let pending = Pending::new(mtm, reply, PRINT_TIMEOUT);
        let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
        unsafe {
            let shared: *mut AnyObject = msg_send![class, sharedPrintInfo];
            let info: Retained<AnyObject> = msg_send![shared, copy];
            let _: () = msg_send![&*info, setJobDisposition: NSPrintSaveJob];
            let dictionary: *mut AnyObject = msg_send![&*info, dictionary];
            let _: () = msg_send![dictionary, setObject: &*url, forKey: NSPrintJobSavingURL];
            let _: () = msg_send![&*info, setPaperSize: NSSize::new(options.paper_width, options.paper_height)];
            let _: () = msg_send![&*info, setOrientation: isize::from(options.landscape)];
            let _: () = msg_send![&*info, setTopMargin: options.margins[0]];
            let _: () = msg_send![&*info, setRightMargin: options.margins[1]];
            let _: () = msg_send![&*info, setBottomMargin: options.margins[2]];
            let _: () = msg_send![&*info, setLeftMargin: options.margins[3]];
            let _: () = msg_send![&*info, setHorizontalPagination: 1isize];
            let _: () = msg_send![&*info, setVerticalPagination: 0isize];
            let _: () = msg_send![&*info, setHorizontallyCentered: false];
            let _: () = msg_send![&*info, setVerticallyCentered: false];
            let selector: Sel = sel!(printOperationWithPrintInfo:);
            if !view.respondsToSelector(selector) {
                pending.settle(Err("this WebKit cannot print".into()));
                return;
            }
            let operation: *mut AnyObject = msg_send![&*view, printOperationWithPrintInfo: &*info];
            if operation.is_null() {
                pending.settle(Err("the print operation could not be created".into()));
                return;
            }
            let _: () = msg_send![operation, setShowsPrintPanel: false];
            let _: () = msg_send![operation, setShowsProgressPanel: false];
            let printed: *mut AnyObject = msg_send![operation, view];
            if !printed.is_null() {
                let bounds = view.bounds();
                let _: () = msg_send![printed, setFrame: bounds];
            }
            let printing_backgrounds: *mut AnyObject = msg_send![&*info, printSettings];
            if !printing_backgrounds.is_null() {
                let flag = NSNumber::new_bool(options.background);
                let _: () =
                    msg_send![printing_backgrounds, setObject: &*flag, forKey: &*ns("com_apple_print_PrintSettings_PMPrintBackgrounds")];
            }
            let delegate = PrintDelegate::new(Box::new(move |success| {
                pending.settle(if success { Ok(()) } else { Err("printing to PDF failed".into()) });
            }));
            let _: () = msg_send![
                operation,
                runOperationModalForWindow: &*window,
                delegate: &*delegate,
                didRunSelector: sel!(printOperationDidRun:success:contextInfo:),
                contextInfo: std::ptr::null_mut::<std::ffi::c_void>()
            ];
            dispatch::after(mtm, PRINT_TIMEOUT, move || drop(delegate));
        }
    }

    pub fn show_inspector(&mut self, id: WebViewId, console: bool) -> Result<(), String> {
        let entry = self.web_view_entry(id).ok_or_else(|| "unknown web view".to_string())?;
        unsafe { entry.view.setInspectable(true) };
        let selector = sel!(_inspector);
        if !entry.view.respondsToSelector(selector) {
            return Err("this WebKit has no inspector entry point".into());
        }
        let inspector: *mut AnyObject = unsafe { msg_send![&*entry.view, _inspector] };
        let Some(inspector) = (unsafe { inspector.as_ref() }) else {
            return Err("the inspector is not available".into());
        };
        let action = if console { sel!(showConsole) } else { sel!(show) };
        let responds: bool = unsafe { msg_send![inspector, respondsToSelector: action] };
        if !responds {
            return Err("the inspector cannot be shown here".into());
        }
        unsafe {
            if console {
                let _: () = msg_send![inspector, showConsole];
            } else {
                let _: () = msg_send![inspector, show];
            }
        }
        Ok(())
    }

    pub fn add_user_script(&mut self, id: WebViewId, script: &UserScript) -> bool {
        let world = self.content_world(script.world);
        let mtm = self.main_thread();
        let Some(entry) = self.web_view_entry(id) else {
            return false;
        };
        let user_script = unsafe {
            WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(mtm),
                &ns(&script.source),
                WKUserScriptInjectionTime::AtDocumentStart,
                !script.all_frames,
                &world,
            )
        };
        unsafe { entry.controller.addUserScript(&user_script) };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::scaled_size;

    #[test]
    fn scaling_keeps_the_aspect_ratio_and_never_grows() {
        assert_eq!(scaled_size(2560, 1600, Some(1280)), (1280, 800));
        assert_eq!(scaled_size(800, 600, Some(1280)), (800, 600));
        assert_eq!(scaled_size(800, 600, None), (800, 600));
        assert_eq!(scaled_size(1000, 1, Some(10)), (10, 1));
    }
}
