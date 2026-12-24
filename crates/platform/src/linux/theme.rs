use std::cell::Cell;
use std::ffi::{CStr, c_int};

use super::ffi::{
    FALSE, GValue, Ptr, borrowed, connect, g_object_class_find_property, g_object_get_property, g_value_get_boolean, g_value_get_enum,
    g_value_get_string, g_value_init, g_value_unset, gtk_settings_get_default,
};
use super::runtime;
use crate::types::Event;

const COLOR_SCHEME: &CStr = c"gtk-interface-color-scheme";
const PREFER_DARK: &CStr = c"gtk-application-prefer-dark-theme";
const THEME_NAME: &CStr = c"gtk-theme-name";
const SCHEME_DARK: c_int = 2;
const SCHEME_LIGHT: c_int = 3;

thread_local! {
    static DARK: Cell<Option<bool>> = const { Cell::new(None) };
}

enum Setting {
    Enum(c_int),
    Flag(bool),
    Text(String),
}

fn read(settings: Ptr, name: &CStr) -> Option<Setting> {
    let class = unsafe { *settings.cast::<Ptr>() };
    let spec = unsafe { g_object_class_find_property(class, name.as_ptr()) };
    if spec.is_null() {
        return None;
    }
    let kind = unsafe { (*spec).value_type };
    let mut value = GValue::zeroed();
    unsafe {
        g_value_init(&mut value, kind);
        g_object_get_property(settings, name.as_ptr(), &mut value);
    }
    let setting = if name == COLOR_SCHEME {
        Setting::Enum(unsafe { g_value_get_enum(&value) })
    } else if name == PREFER_DARK {
        Setting::Flag(unsafe { g_value_get_boolean(&value) } != FALSE)
    } else {
        Setting::Text(borrowed(unsafe { g_value_get_string(&value) }))
    };
    unsafe { g_value_unset(&mut value) };
    Some(setting)
}

pub(crate) fn decide(scheme: Option<c_int>, prefer_dark: bool, theme: &str) -> bool {
    match scheme {
        Some(SCHEME_DARK) => true,
        Some(SCHEME_LIGHT) => false,
        _ => prefer_dark || theme.to_ascii_lowercase().ends_with("-dark") || theme.to_ascii_lowercase().ends_with(":dark"),
    }
}

fn is_dark(settings: Ptr) -> bool {
    let scheme = match read(settings, COLOR_SCHEME) {
        Some(Setting::Enum(value)) => Some(value),
        _ => None,
    };
    let prefer_dark = matches!(read(settings, PREFER_DARK), Some(Setting::Flag(true)));
    let theme = match read(settings, THEME_NAME) {
        Some(Setting::Text(name)) => name,
        _ => String::new(),
    };
    decide(scheme, prefer_dark, &theme)
}

pub(crate) fn report() {
    let settings = unsafe { gtk_settings_get_default() };
    if settings.is_null() {
        return;
    }
    let dark = is_dark(settings);
    if DARK.replace(Some(dark)) != Some(dark) {
        runtime::emit(Event::ThemeChanged { dark });
    }
}

unsafe extern "C" fn on_setting_changed(_settings: Ptr, _spec: Ptr, _data: Ptr) {
    report();
}

pub(crate) fn watch() {
    let settings = unsafe { gtk_settings_get_default() };
    if settings.is_null() {
        return;
    }
    let class = unsafe { *settings.cast::<Ptr>() };
    for (name, signal) in [
        (COLOR_SCHEME, c"notify::gtk-interface-color-scheme"),
        (PREFER_DARK, c"notify::gtk-application-prefer-dark-theme"),
        (THEME_NAME, c"notify::gtk-theme-name"),
    ] {
        if !unsafe { g_object_class_find_property(class, name.as_ptr()) }.is_null() {
            connect(settings, signal, on_setting_changed as Ptr, std::ptr::null_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decide;

    #[test]
    fn explicit_schemes_win_over_theme_names() {
        assert!(decide(Some(2), false, "Adwaita"));
        assert!(!decide(Some(3), true, "Adwaita-dark"));
        assert!(decide(Some(1), false, "Adwaita-dark"));
        assert!(decide(None, true, "Adwaita"));
        assert!(!decide(None, false, "Adwaita"));
        assert!(decide(None, false, "Yaru:dark"));
    }
}
