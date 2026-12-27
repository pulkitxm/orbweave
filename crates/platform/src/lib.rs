#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
mod certificates;
mod chrome_url;
#[cfg(any(target_os = "windows", test))]
mod content_rules;
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
mod cookie_fields;
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
mod dangerous_sites;
#[cfg(any(target_os = "linux", test))]
#[path = "linux/default_apps.rs"]
mod default_apps;
pub mod default_browser;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod devtools;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/env_plan.rs"]
mod env_plan;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/env_sites.rs"]
mod env_sites;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod failure;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod files;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod formats;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod gif;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod history;
#[cfg(test)]
mod hostile;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod https_upgrade;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/kept_history.rs"]
mod kept_history;
#[cfg(any(target_os = "windows", test))]
mod keyboard;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod keymap;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod launch;
pub use launch::file_url;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/link_plan.rs"]
mod link_plan;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod overlay_layout;
#[cfg(any(target_os = "macos", target_os = "windows", test))]
#[path = "windows/page_question.rs"]
mod page_question;
#[cfg(any(target_os = "windows", test))]
mod page_rules;
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod pdf_text;
mod pick;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/prompt_template.rs"]
mod prompt_template;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/record_plan.rs"]
mod record_plan;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/registration.rs"]
mod registration;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod script;
pub mod slices;
#[cfg(any(target_os = "macos", target_os = "windows", test))]
#[path = "windows/stall.rs"]
mod stall;
#[cfg(any(target_os = "windows", test))]
#[path = "windows/taskbar_progress.rs"]
mod taskbar_progress;
mod translation;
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

#[cfg(target_os = "linux")]
pub fn find_video_encoder(args: &[String]) -> bool {
    linux::find_encoder_when_asked(args)
}
#[cfg(not(target_os = "linux"))]
pub fn find_video_encoder(_args: &[String]) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub fn watch_main_loop(report: fn(std::time::Duration)) {
    linux::watch_main_loop(report);
}
#[cfg(not(target_os = "linux"))]
pub fn watch_main_loop(_report: fn(std::time::Duration)) {}

pub use backend::{App, Proxy, run, set_chrome_resolver};
pub use certificates::CertificateFault;
pub use chrome_url::{CHROME_HOST, CHROME_SCHEME, chrome_url};
pub use dangerous_sites::{DangerousSites, allow_dangerous_site, opens_dangerous_site, set_dangerous_sites};
pub use hidden::{is_hidden, set_hidden};
pub use link_cleaning::{TRACKING_PARAMETERS, TRACKING_PREFIXES, TRACKING_REDIRECTORS, clean_url, link_cleaning, set_link_cleaning};
pub use pick::{FileType, Pick};
pub use protections::{Autoplay, LAX_POLICIES, Protections, TRIMMED_POLICY, protections, set_protections, set_unshielded_sites};
pub use translation::{TRANSLATES, Translated, TranslationFailure, TranslationJob, translate};
pub use types::{
    ChromeResolver, Content, Cookie, Corners, DialogKind, Event, HostId, Image, Key, Menu, MenuEntry, MenuItem, Modifiers, Parent, Rect,
    Reply, Shortcut, StandardItem, Store, UserScript, WebViewId, WebViewOptions, WindowId, WindowOptions, World,
};
