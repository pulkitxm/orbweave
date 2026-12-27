use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_COLOR, ICoreWebView2Controller2, ICoreWebView2ControllerOptions, ICoreWebView2ControllerOptions3,
};
use windows::core::Interface;

use super::dispatch::Pending;
use super::scripting;
use super::webview::WebViewEntry;
use super::window;
use crate::types::{Parent, WebViewId, WebViewOptions, World};

const PAGE_IS_DARK: &str = include_str!("page_scheme.js");
const LOOK_LIMIT: Duration = Duration::from_secs(30);
const DARK: [u8; 3] = [17, 17, 19];
const LIGHT: [u8; 3] = [255; 3];

pub(crate) struct Waiting {
    plain: bool,
    blank: bool,
    tinted: bool,
}

impl Waiting {
    pub(crate) fn new(options: &WebViewOptions) -> Self {
        let plain = !options.transparent && !options.content.is_interface();
        Self { plain, blank: true, tinted: plain && matches!(options.parent, Parent::Window(_)) }
    }

    pub(crate) fn starts_tinted(&self) -> bool {
        self.tinted
    }
}

pub(crate) fn theme_color() -> [u8; 3] {
    if window::is_dark() { DARK } else { LIGHT }
}

fn opaque([red, green, blue]: [u8; 3]) -> COREWEBVIEW2_COLOR {
    COREWEBVIEW2_COLOR { A: 255, R: red, G: green, B: blue }
}

pub(crate) fn color_before_creation(options: &ICoreWebView2ControllerOptions) {
    if let Ok(options) = options.cast::<ICoreWebView2ControllerOptions3>() {
        let _ = unsafe { options.SetDefaultBackgroundColor(opaque(theme_color())) };
    }
}

pub(crate) fn paint(entry: &WebViewEntry) {
    if !entry.waiting.plain {
        return;
    }
    let color = window::backdrop(entry.view).unwrap_or_else(|| if entry.waiting.tinted { theme_color() } else { LIGHT });
    if let Some(controller) = entry.live.as_ref().and_then(|live| live.controller.cast::<ICoreWebView2Controller2>().ok()) {
        let _ = unsafe { controller.SetDefaultBackgroundColor(opaque(color)) };
    }
}

pub(crate) fn theme_changed(entry: &WebViewEntry) {
    if entry.waiting.blank && entry.waiting.tinted {
        window::set_backdrop(entry.view, None);
        paint(entry);
    }
}

impl super::App {
    pub fn set_waiting_color(&mut self, id: WebViewId, color: [u8; 3]) {
        if let Some(entry) = self.webviews.get(&id).filter(|entry| entry.waiting.tinted) {
            window::set_backdrop(entry.view, Some(color));
            paint(entry);
        }
    }

    pub(crate) fn page_arrived(&mut self, id: WebViewId, url: &str) {
        let Some(entry) = self.webviews.get_mut(&id).filter(|_| url != "about:blank") else {
            return;
        };
        entry.waiting.blank = false;
        let Some(live) = entry.live.as_ref().filter(|_| entry.waiting.tinted) else {
            return;
        };
        let seen = Pending::new(
            Box::new(move |app: &mut Self, dark: Result<String, String>| {
                if dark.as_deref() == Ok("false") {
                    app.stop_tint(id);
                }
            }),
            LOOK_LIMIT,
        );
        scripting::evaluate(&live.webview, World::Agent, &self.world, PAGE_IS_DARK, seen);
    }

    fn stop_tint(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get_mut(&id)
            && std::mem::take(&mut entry.waiting.tinted)
        {
            window::set_backdrop(entry.view, None);
            paint(entry);
        }
    }
}
