use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, ICoreWebView2, ICoreWebView2_16, ICoreWebView2_28, ICoreWebView2Environment15,
    ICoreWebView2Find,
};
use webview2_com::{
    CapturePreviewCompletedHandler, ExecuteScriptCompletedHandler, FindMatchCountChangedEventHandler, FindStartCompletedHandler,
    PrintToPdfStreamCompletedHandler,
};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::Interface;

use super::cdp;
use super::dispatch::{self, Pending};
use super::strings::{error_text, hstring};
use crate::devtools::{screenshot_data, screenshot_params, viewport};
use crate::formats::png_size;
use crate::script::js_string_literal;
use crate::types::{Image, Rect};

const FIND_SETTLE: Duration = Duration::from_millis(1000);

pub(crate) fn read_stream(stream: &IStream) -> Result<Vec<u8>, String> {
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None) }.map_err(|error| error_text(&error))?;
    let mut bytes = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        let status = unsafe { stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)) };
        if status.is_err() {
            return Err(error_text(&windows::core::Error::from(status)));
        }
        if read == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&buffer[..read as usize]);
    }
}

fn image(png: Vec<u8>) -> Result<Image, String> {
    let (width, height) = png_size(&png).ok_or_else(|| "snapshot is not a PNG".to_string())?;
    Ok(Image { width, height, png })
}

fn preview(webview: &ICoreWebView2, pending: Pending<Image>) {
    let Some(stream) = (unsafe { SHCreateMemStream(None) }) else {
        pending.settle(Err("could not allocate a snapshot buffer".to_string()));
        return;
    };
    let target = stream.clone();
    let settle = pending.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        let outcome = match result {
            Ok(()) => read_stream(&target).and_then(image),
            Err(error) => Err(error_text(&error)),
        };
        settle.settle(outcome);
        Ok(())
    }));
    if let Err(error) = unsafe { webview.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) } {
        pending.settle(Err(error_text(&error)));
    }
}

fn clipped(webview: &ICoreWebView2, rect: Rect, view_width: f64, pending: Pending<Image>) {
    let capture = webview.clone();
    cdp::call(webview, "Page.getLayoutMetrics", &serde_json::json!({}), move |metrics| {
        let port = match metrics.map(|json| viewport(&json)) {
            Ok(Some(port)) => port,
            Ok(None) => {
                pending.settle(Err("layout metrics missing".to_string()));
                return;
            }
            Err(error) => {
                pending.settle(Err(error));
                return;
            }
        };
        let ratio = if view_width > 0.0 { port.client_width / view_width } else { 1.0 };
        let params = screenshot_params(port.page_x + rect.x * ratio, port.page_y + rect.y * ratio, rect.width * ratio, rect.height * ratio);
        cdp::call(&capture, "Page.captureScreenshot", &params, move |response| {
            let outcome = response.and_then(|json| {
                let data = screenshot_data(&json).ok_or_else(|| "screenshot has no data".to_string())?;
                let png = orbweave_sys::base64::decode(&data).map_err(|error| format!("screenshot data: {error:?}"))?;
                image(png)
            });
            pending.settle(outcome);
        });
    });
}

pub(crate) fn snapshot(webview: &ICoreWebView2, rect: Option<Rect>, view_width: f64, pending: Pending<Image>) {
    match rect {
        Some(rect) => clipped(webview, rect, view_width, pending),
        None => preview(webview, pending),
    }
}

pub(crate) fn pdf(webview: &ICoreWebView2, pending: Pending<Vec<u8>>) {
    let webview = match webview.cast::<ICoreWebView2_16>() {
        Ok(webview) => webview,
        Err(error) => {
            pending.settle(Err(error_text(&error)));
            return;
        }
    };
    let settle = pending.clone();
    let handler = PrintToPdfStreamCompletedHandler::create(Box::new(move |result, stream| {
        let outcome = match (result, stream) {
            (Ok(()), Some(stream)) => read_stream(&stream),
            (Ok(()), None) => Err("PDF export returned no data".to_string()),
            (Err(error), _) => Err(error_text(&error)),
        };
        settle.settle(outcome);
        Ok(())
    }));
    if let Err(error) = unsafe { webview.PrintToPdfStream(None, &handler) } {
        pending.settle(Err(error_text(&error)));
    }
}

fn match_count(find: &ICoreWebView2Find) -> i32 {
    let mut count = 0;
    let _ = unsafe { find.MatchCount(&mut count) };
    count
}

fn window_find(webview: &ICoreWebView2, text: &str, backwards: bool, pending: Pending<bool>) {
    let script = format!("window.find({}, false, {backwards}, true)", js_string_literal(text));
    let settle = pending.clone();
    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, json| {
        settle.settle(result.map(|()| json == "true").map_err(|error| error_text(&error)));
        Ok(())
    }));
    if let Err(error) = unsafe { webview.ExecuteScript(&hstring(&script), &handler) } {
        pending.settle(Err(error_text(&error)));
    }
}

fn find_session(webview: &ICoreWebView2) -> Option<(ICoreWebView2Find, ICoreWebView2Environment15)> {
    let find = unsafe { webview.cast::<ICoreWebView2_28>().ok()?.Find().ok()? };
    let environment = unsafe { webview.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2>().ok()?.Environment().ok()? };
    Some((find, environment.cast::<ICoreWebView2Environment15>().ok()?))
}

pub(crate) fn end_find(webview: &ICoreWebView2) {
    if let Some((find, _)) = find_session(webview) {
        let _ = unsafe { find.Stop() };
    }
}

pub(crate) fn find(webview: &ICoreWebView2, text: &str, backwards: bool, continuing: bool, pending: Pending<bool>) {
    let Some((find, environment)) = find_session(webview) else {
        window_find(webview, text, backwards, pending);
        return;
    };
    if continuing {
        let moved = unsafe { if backwards { find.FindPrevious() } else { find.FindNext() } };
        match moved {
            Ok(()) => pending.settle(Ok(match_count(&find) > 0)),
            Err(error) => pending.settle(Err(error_text(&error))),
        }
        return;
    }
    let options = match unsafe { environment.CreateFindOptions() } {
        Ok(options) => options,
        Err(_) => {
            window_find(webview, text, backwards, pending);
            return;
        }
    };
    let configured = unsafe {
        options
            .SetFindTerm(&hstring(text))
            .and_then(|()| options.SetIsCaseSensitive(false))
            .and_then(|()| options.SetShouldMatchWord(false))
            .and_then(|()| options.SetSuppressDefaultFindDialog(true))
            .and_then(|()| options.SetShouldHighlightAllMatches(true))
    };
    if let Err(error) = configured {
        pending.settle(Err(error_text(&error)));
        return;
    }
    let _ = unsafe { find.Stop() };
    let token = Rc::new(Cell::new(None::<i64>));
    let watcher = pending.clone();
    let watched_token = Rc::clone(&token);
    let changed = FindMatchCountChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(sender) = sender
            && match_count(&sender) > 0
        {
            watcher.settle(Ok(true));
            if let Some(value) = watched_token.take() {
                let _ = unsafe { sender.remove_MatchCountChanged(value) };
            }
        }
        Ok(())
    }));
    let mut registered = 0i64;
    if unsafe { find.add_MatchCountChanged(&changed, &mut registered) }.is_ok() {
        token.set(Some(registered));
    }
    let started_find = find.clone();
    let started = pending.clone();
    let handler = FindStartCompletedHandler::create(Box::new(move |result| {
        if let Err(error) = result {
            started.settle(Err(error_text(&error)));
            return Ok(());
        }
        if backwards {
            let _ = unsafe { started_find.FindPrevious() };
        }
        let late = started.clone();
        let late_find = started_find.clone();
        let late_token = Rc::clone(&token);
        dispatch::after(FIND_SETTLE, move || {
            if let Some(value) = late_token.take() {
                let _ = unsafe { late_find.remove_MatchCountChanged(value) };
            }
            late.settle(Ok(match_count(&late_find) > 0));
        });
        Ok(())
    }));
    if let Err(error) = unsafe { find.Start(&options, &handler) } {
        pending.settle(Err(error_text(&error)));
    }
}
