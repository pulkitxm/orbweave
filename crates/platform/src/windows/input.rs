use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use super::cdp;
use crate::devtools::{insert_text_params, key_params, mouse_button, mouse_params, wheel_params};
use crate::types::{Key, Modifiers};
use crate::vkeys::{char_press, key_press, modifier_mask};

pub(crate) fn click(webview: &ICoreWebView2, x: f64, y: f64, button: u8, count: u8) {
    let (name, mask) = mouse_button(button);
    cdp::fire(webview, "Input.dispatchMouseEvent", &mouse_params("mouseMoved", x, y, "none", 0, 0));
    for clicks in 1..=count.max(1) {
        cdp::fire(webview, "Input.dispatchMouseEvent", &mouse_params("mousePressed", x, y, name, mask, clicks));
        cdp::fire(webview, "Input.dispatchMouseEvent", &mouse_params("mouseReleased", x, y, name, 0, clicks));
    }
}

pub(crate) fn key(webview: &ICoreWebView2, key: Key, modifiers: Modifiers) {
    let Some(press) = key_press(key, modifiers) else {
        return;
    };
    let mask = modifier_mask(modifiers, press.shift);
    let down = if press.text.is_some() { "keyDown" } else { "rawKeyDown" };
    cdp::fire(webview, "Input.dispatchKeyEvent", &key_params(down, &press, mask));
    cdp::fire(webview, "Input.dispatchKeyEvent", &key_params("keyUp", &press, mask));
}

pub(crate) fn text(webview: &ICoreWebView2, text: &str) {
    for c in text.chars() {
        if char_press(c).is_some() {
            key(webview, Key::Char(c), Modifiers::default());
        } else {
            cdp::fire(webview, "Input.insertText", &insert_text_params(&c.to_string()));
        }
    }
}

pub(crate) fn scroll(webview: &ICoreWebView2, x: f64, y: f64, dx: f64, dy: f64) {
    cdp::fire(webview, "Input.dispatchMouseEvent", &wheel_params(x, y, dx, dy));
}
