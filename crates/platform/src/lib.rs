#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
mod chrome_url;
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
mod cookie_fields;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod devtools;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod files;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod formats;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod history;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod keymap;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod launch;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod script;
pub mod slices;
mod types;
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
mod uuid;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod vkeys;

mod hidden;
mod link_cleaning;
mod protections;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
use crate::windows as backend;
#[cfg(target_os = "linux")]
use linux as backend;
#[cfg(target_os = "macos")]
use macos as backend;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
use unsupported as backend;

pub use backend::{App, Proxy, run, set_chrome_resolver};
pub use chrome_url::{CHROME_HOST, CHROME_SCHEME, chrome_url};
pub use hidden::{is_hidden, set_hidden};
pub use link_cleaning::{TRACKING_PARAMETERS, TRACKING_PREFIXES, TRACKING_REDIRECTORS, clean_url, link_cleaning, set_link_cleaning};
pub use protections::{LAX_POLICIES, Protections, TRIMMED_POLICY, protections, set_protections};
pub use types::{
    ChromeResolver, Content, Cookie, DialogKind, Event, HostId, Image, Key, Menu, MenuEntry, MenuItem, Modifiers, Parent, Rect, Reply,
    Shortcut, StandardItem, Store, UserScript, WebViewId, WebViewOptions, WindowId, WindowOptions, World,
};
