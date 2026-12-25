use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
    ICoreWebView2, ICoreWebView2_13,
};
use windows::core::Interface;

use super::window;

pub(crate) fn apply(webview: &ICoreWebView2) {
    let scheme = match window::chosen_mode() {
        Some(true) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
        Some(false) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
        None => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
    };
    if let Ok(webview) = webview.cast::<ICoreWebView2_13>()
        && let Ok(profile) = unsafe { webview.Profile() }
    {
        let _ = unsafe { profile.SetPreferredColorScheme(scheme) };
    }
}

impl super::App {
    pub fn set_color_mode(&mut self, dark: Option<bool>) {
        window::choose_mode(dark);
        self.live_webviews().for_each(apply);
    }
}
