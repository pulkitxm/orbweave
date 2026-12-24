use std::time::Duration;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_foundation::{NSData, NSDictionary, NSError};
use objc2_web_kit::{WKFindConfiguration, WKFindResult, WKSnapshotConfiguration, WKWebView};

use super::dispatch::Pending;
use super::strings::{error_message, ns};
use super::webview::view_rect;
use crate::types::{Image, Rect, Reply};

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);

fn png_image(image: &NSImage) -> Result<Image, String> {
    let tiff = image.TIFFRepresentation().ok_or_else(|| "snapshot has no bitmap data".to_string())?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff).ok_or_else(|| "snapshot bitmap could not be decoded".to_string())?;
    let png = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }
        .ok_or_else(|| "snapshot could not be encoded as PNG".to_string())?;
    Ok(Image {
        width: u32::try_from(bitmap.pixelsWide()).unwrap_or(0),
        height: u32::try_from(bitmap.pixelsHigh()).unwrap_or(0),
        png: png.to_vec(),
    })
}

pub(crate) fn snapshot(mtm: MainThreadMarker, view: &WKWebView, rect: Option<Rect>, reply: Reply<Image>) {
    let pending = Pending::new(mtm, reply, CAPTURE_TIMEOUT);
    let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
    if let Some(rect) = rect {
        unsafe { configuration.setRect(view_rect(rect)) };
    }
    let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let result = match (unsafe { image.as_ref() }, unsafe { error.as_ref() }) {
            (_, Some(error)) => Err(error_message(error)),
            (Some(image), None) => png_image(image),
            (None, None) => Err("snapshot returned no image".to_string()),
        };
        pending.settle(result);
    });
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &block) };
}

pub(crate) fn pdf(mtm: MainThreadMarker, view: &WKWebView, reply: Reply<Vec<u8>>) {
    let pending = Pending::new(mtm, reply, CAPTURE_TIMEOUT);
    let block = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
        let result = match (unsafe { data.as_ref() }, unsafe { error.as_ref() }) {
            (_, Some(error)) => Err(error_message(error)),
            (Some(data), None) => Ok(data.to_vec()),
            (None, None) => Err("PDF export returned no data".to_string()),
        };
        pending.settle(result);
    });
    unsafe { view.createPDFWithConfiguration_completionHandler(None, &block) };
}

pub(crate) fn find(mtm: MainThreadMarker, view: &WKWebView, text: &str, backwards: bool, reply: Reply<bool>) {
    let pending = Pending::new(mtm, reply, CAPTURE_TIMEOUT);
    let configuration = unsafe { WKFindConfiguration::new(mtm) };
    unsafe {
        configuration.setBackwards(backwards);
        configuration.setWraps(true);
        configuration.setCaseSensitive(false);
    }
    let block = RcBlock::new(move |result: std::ptr::NonNull<WKFindResult>| {
        let found = unsafe { result.as_ref().matchFound() };
        pending.settle(Ok(found));
    });
    unsafe { view.findString_withConfiguration_completionHandler(&ns(text), Some(&configuration), &block) };
}
