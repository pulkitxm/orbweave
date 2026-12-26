use std::path::{Path, PathBuf};

use crate::types::{Rect, WebViewId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfRefusal {
    NoText,
    NeedsPassword,
    UnknownEncryption,
}

pub fn pdf_text(path: &Path) -> Result<String, PdfRefusal> {
    #[cfg(target_os = "macos")]
    let text = crate::macos::pdf_text(path);
    #[cfg(target_os = "linux")]
    let text = crate::linux::pdf_text(path);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let text = crate::pdf_text::text(path);
    text.filter(|text| !text.trim().is_empty()).ok_or_else(|| crate::pdf_text::refusal(path))
}

#[derive(Debug)]
pub enum EnvEvent {
    DocumentResponse { webview: WebViewId, response: DocumentResponse },
    DangerousSite { webview: WebViewId, url: String },
    BadCertificate { webview: WebViewId, url: String, faults: Vec<crate::CertificateFault> },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DocumentResponse {
    pub url: String,
    pub status: u16,
    pub mime: String,
    pub headers: Vec<(String, String)>,
    pub length: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFormat {
    Mp4,
    Webm,
    Gif,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecorderOptions {
    pub path: PathBuf,
    pub format: VideoFormat,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarStyle {
    #[default]
    None,
    Minimal,
    Window,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ripple {
    pub x: f64,
    pub y: f64,
    pub progress: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HighlightBox {
    pub rect: Rect,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overlay {
    pub viewport: (f64, f64),
    pub cursor: Option<(f64, f64)>,
    pub ripples: Vec<Ripple>,
    pub caption: Option<String>,
    pub caption_top: bool,
    pub keys: Option<String>,
    pub highlight: Option<HighlightBox>,
    pub bar: BarStyle,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordingSummary {
    pub frames: u64,
    pub bytes: u64,
    pub poster: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NativeEmulation {
    pub dark: Option<bool>,
    pub reduced_motion: Option<bool>,
    pub reset_appearance: bool,
    pub user_agent: Option<String>,
    pub print: Option<bool>,
    pub device_scale: Option<f64>,
    pub javascript: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieKey {
    pub name: String,
    pub domain: String,
    pub path: String,
}
