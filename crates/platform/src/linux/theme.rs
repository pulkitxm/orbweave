use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int};

use super::app::{call_function, function_answer};
use super::ffi::{
    FALSE, GError, GValue, GdkRgba, Ptr, borrowed, connect, cstring, g_dbus_connection_call, g_dbus_connection_call_finish,
    g_dbus_connection_signal_subscribe, g_error_free, g_object_class_find_property, g_object_get_property, g_object_ref,
    g_object_set_property, g_value_get_boolean, g_value_get_enum, g_value_get_string, g_value_init, g_value_set_boolean, g_value_set_enum,
    g_value_set_string, g_value_unset, g_variant_get_child_value, g_variant_get_string, g_variant_get_uint32, g_variant_get_variant,
    g_variant_is_of_type, g_variant_new_string, g_variant_new_tuple, g_variant_unref, gtk_settings_get_default,
    gtk_settings_reset_property, webkit_web_view_set_background_color,
};
use super::{layout, registry, runtime, session_bus};
use crate::types::{Event, WebViewId, World};

const COLOR_SCHEME: &CStr = c"gtk-interface-color-scheme";
const PREFER_DARK: &CStr = c"gtk-application-prefer-dark-theme";
const THEME_NAME: &CStr = c"gtk-theme-name";
const SCHEME_DARK: c_int = 2;
const SCHEME_LIGHT: c_int = 3;

const PORTAL_TIMEOUT_MS: c_int = 3000;
const PORTAL_NAME: &CStr = c"org.freedesktop.portal.Desktop";
const PORTAL_PATH: &CStr = c"/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &CStr = c"org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";
const PORTAL_DARK: u32 = 1;
const PORTAL_LIGHT: u32 = 2;
const BLANK_DARK: [u8; 3] = [17, 17, 19];
const BLANK_LIGHT: [u8; 3] = [255; 3];
const BEHIND_PAGE_IS_DARK: &str = r#"
const root = document.documentElement;
const paints = (element) => {
  const { backgroundColor, backgroundImage } = getComputedStyle(element);
  return backgroundColor !== "rgba(0, 0, 0, 0)" || backgroundImage !== "none";
};
const filled = () => document.readyState !== "loading" || (document.body && document.body.childNodes.length > 0);
await new Promise((decided) => {
  let frames = 0;
  const covered = () => [root, document.body].some((element) => element && paints(element));
  const settled = () => (covered() ? frames >= 30 : frames >= 2 || document.readyState === "complete");
  const look = () => (settled() ? decided() : requestAnimationFrame(drawn));
  const drawn = () => {
    frames += filled() ? 1 : 0;
    look();
  };
  addEventListener("load", () => settled() && decided(), { once: true });
  look();
});
const own = root ? getComputedStyle(root).colorScheme : "normal";
const meta = document.querySelector('meta[name="color-scheme" i]');
const schemes = (own === "normal" && meta ? meta.content : own).toLowerCase().split(/\s+/);
return schemes.includes("dark") && (!schemes.includes("light") || matchMedia("(prefers-color-scheme: dark)").matches);
"#;

thread_local! {
    static CHOSEN: Cell<Option<bool>> = const { Cell::new(None) };
    static DARK: Cell<Option<bool>> = const { Cell::new(None) };
    static PORTAL: Cell<Option<u32>> = const { Cell::new(None) };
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

pub(crate) fn decide(portal: Option<u32>, scheme: Option<c_int>, prefer_dark: bool, theme: &str) -> bool {
    match (portal, scheme) {
        (Some(PORTAL_DARK), _) => true,
        (Some(PORTAL_LIGHT), _) => false,
        (_, Some(SCHEME_DARK)) => true,
        (_, Some(SCHEME_LIGHT)) => false,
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
    decide(PORTAL.get(), scheme, prefer_dark, &theme)
}

fn take_uint(mut value: Ptr) -> Option<u32> {
    while !value.is_null() && unsafe { g_variant_is_of_type(value, c"v".as_ptr()) } != FALSE {
        let inner = unsafe { g_variant_get_variant(value) };
        unsafe { g_variant_unref(value) };
        value = inner;
    }
    if value.is_null() {
        return None;
    }
    let number = (unsafe { g_variant_is_of_type(value, c"u".as_ptr()) } != FALSE).then(|| unsafe { g_variant_get_uint32(value) });
    unsafe { g_variant_unref(value) };
    number
}

fn child_text(tuple: Ptr, index: usize) -> String {
    let child = unsafe { g_variant_get_child_value(tuple, index) };
    if child.is_null() {
        return String::new();
    }
    let text = if unsafe { g_variant_is_of_type(child, c"s".as_ptr()) } != FALSE {
        borrowed(unsafe { g_variant_get_string(child, std::ptr::null_mut()) })
    } else {
        String::new()
    };
    unsafe { g_variant_unref(child) };
    text
}

fn set_portal(value: Option<u32>) {
    if let Some(value) = value {
        PORTAL.set(Some(value));
        report();
    }
}

unsafe extern "C" fn on_portal_read(source: Ptr, result: Ptr, _data: Ptr) {
    let mut error: *mut GError = std::ptr::null_mut();
    let reply = unsafe { g_dbus_connection_call_finish(source, result, &mut error) };
    if !error.is_null() {
        unsafe { g_error_free(error) };
    }
    if reply.is_null() {
        return;
    }
    let value = (unsafe { g_variant_is_of_type(reply, c"(v)".as_ptr()) } != FALSE)
        .then(|| take_uint(unsafe { g_variant_get_child_value(reply, 0) }))
        .flatten();
    unsafe { g_variant_unref(reply) };
    set_portal(value);
}

unsafe extern "C" fn on_portal_changed(
    _connection: Ptr,
    _sender: *const c_char,
    _path: *const c_char,
    _interface: *const c_char,
    _signal: *const c_char,
    parameters: Ptr,
    _data: Ptr,
) {
    if parameters.is_null() || unsafe { g_variant_is_of_type(parameters, c"(ssv)".as_ptr()) } == FALSE {
        return;
    }
    if child_text(parameters, 0) != APPEARANCE || child_text(parameters, 1) != COLOR_SCHEME_KEY {
        return;
    }
    set_portal(take_uint(unsafe { g_variant_get_child_value(parameters, 2) }));
}

fn watch_portal(bus: Ptr) {
    if bus.is_null() {
        return;
    }
    let (namespace, key) = (cstring(APPEARANCE), cstring(COLOR_SCHEME_KEY));
    let null = std::ptr::null_mut();
    unsafe {
        g_object_ref(bus);
        g_dbus_connection_signal_subscribe(
            bus,
            PORTAL_NAME.as_ptr(),
            PORTAL_SETTINGS.as_ptr(),
            c"SettingChanged".as_ptr(),
            PORTAL_PATH.as_ptr(),
            namespace.as_ptr(),
            0,
            on_portal_changed,
            null,
            null,
        );
        let children = [g_variant_new_string(namespace.as_ptr()), g_variant_new_string(key.as_ptr())];
        g_dbus_connection_call(
            bus,
            PORTAL_NAME.as_ptr(),
            PORTAL_PATH.as_ptr(),
            PORTAL_SETTINGS.as_ptr(),
            c"Read".as_ptr(),
            g_variant_new_tuple(children.as_ptr(), children.len()),
            null,
            0,
            PORTAL_TIMEOUT_MS,
            null,
            Some(on_portal_read),
            null,
        );
    }
}

pub(crate) fn report() {
    let settings = unsafe { gtk_settings_get_default() };
    if settings.is_null() {
        return;
    }
    let dark = CHOSEN.get().unwrap_or_else(|| is_dark(settings));
    if DARK.replace(Some(dark)) != Some(dark) {
        registry::blank_views().into_iter().for_each(|view| color_blank(view, dark));
        runtime::emit(Event::ThemeChanged { dark });
    }
}

fn color_blank(view: Ptr, dark: bool) {
    paint(view, if dark { BLANK_DARK } else { BLANK_LIGHT });
}

fn paint(view: Ptr, color: [u8; 3]) {
    layout::set_backdrop(view, color);
    let [red, green, blue] = color.map(|part| f32::from(part) / 255.0);
    unsafe { webkit_web_view_set_background_color(view, &GdkRgba { red, green, blue, alpha: 1.0 }) };
}

pub(crate) fn color_new(view: Ptr) {
    color_blank(view, DARK.get() == Some(true));
}

pub(crate) fn color_shown(view: Ptr) {
    call_function(view, World::Agent, BEHIND_PAGE_IS_DARK, on_page_scheme, std::ptr::null_mut());
}

unsafe extern "C" fn on_page_scheme(view: Ptr, result: Ptr, _data: Ptr) {
    if function_answer(view, result).as_deref() == Ok("false") && registry::id_for(view).is_some_and(registry::stops_being_tinted) {
        color_blank(view, false);
    }
}

fn write(settings: Ptr, name: &CStr, setting: Setting) {
    let class = unsafe { *settings.cast::<Ptr>() };
    let spec = unsafe { g_object_class_find_property(class, name.as_ptr()) };
    if spec.is_null() {
        return;
    }
    let mut value = GValue::zeroed();
    unsafe { g_value_init(&mut value, (*spec).value_type) };
    match setting {
        Setting::Enum(number) => unsafe { g_value_set_enum(&mut value, number) },
        Setting::Flag(on) => unsafe { g_value_set_boolean(&mut value, c_int::from(on)) },
        Setting::Text(text) => unsafe { g_value_set_string(&mut value, cstring(&text).as_ptr()) },
    }
    unsafe {
        g_object_set_property(settings, name.as_ptr(), &value);
        g_value_unset(&mut value);
    }
}

pub(crate) fn light_name(theme: &str) -> Option<&str> {
    let lower = theme.to_ascii_lowercase();
    (lower.ends_with("-dark") || lower.ends_with(":dark")).then(|| &theme[..theme.len() - "-dark".len()])
}

pub(crate) fn choose(dark: Option<bool>) {
    if CHOSEN.replace(dark) == dark {
        return;
    }
    let settings = unsafe { gtk_settings_get_default() };
    if settings.is_null() {
        return;
    }
    let class = unsafe { *settings.cast::<Ptr>() };
    for name in [COLOR_SCHEME, PREFER_DARK, THEME_NAME] {
        if !unsafe { g_object_class_find_property(class, name.as_ptr()) }.is_null() {
            unsafe { gtk_settings_reset_property(settings, name.as_ptr()) };
        }
    }
    if let Some(dark) = dark {
        write(settings, COLOR_SCHEME, Setting::Enum(if dark { SCHEME_DARK } else { SCHEME_LIGHT }));
        write(settings, PREFER_DARK, Setting::Flag(dark));
        if let Some(Setting::Text(theme)) = read(settings, THEME_NAME)
            && let Some(light) = light_name(&theme).filter(|_| !dark)
        {
            write(settings, THEME_NAME, Setting::Text(light.to_owned()));
        }
    }
    report();
}

impl super::App {
    pub fn set_color_mode(&mut self, dark: Option<bool>) {
        choose(dark);
    }

    pub fn set_waiting_color(&mut self, id: WebViewId, color: [u8; 3]) {
        if let Some(view) = self.view(id) {
            paint(view, color);
        }
    }
}

unsafe extern "C" fn on_setting_changed(_settings: Ptr, _spec: Ptr, _data: Ptr) {
    report();
}

pub(crate) fn watch() {
    session_bus::with(watch_portal);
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
    use super::{decide, light_name};

    #[test]
    fn dark_theme_names_have_a_light_counterpart() {
        assert_eq!(light_name("Adwaita-dark"), Some("Adwaita"));
        assert_eq!(light_name("Yaru:dark"), Some("Yaru"));
        assert_eq!(light_name("Adwaita"), None);
    }

    #[test]
    fn explicit_schemes_win_over_theme_names() {
        assert!(decide(None, Some(2), false, "Adwaita"));
        assert!(!decide(None, Some(3), true, "Adwaita-dark"));
        assert!(decide(None, Some(1), false, "Adwaita-dark"));
        assert!(decide(None, None, true, "Adwaita"));
        assert!(!decide(None, None, false, "Adwaita"));
        assert!(decide(None, None, false, "Yaru:dark"));
    }

    #[test]
    fn the_desktop_portal_preference_wins_when_it_is_set() {
        assert!(decide(Some(1), Some(3), false, "Adwaita"));
        assert!(!decide(Some(2), None, true, "Adwaita-dark"));
        assert!(decide(Some(0), None, false, "Adwaita-dark"));
        assert!(!decide(Some(0), None, false, "Adwaita"));
    }
}
