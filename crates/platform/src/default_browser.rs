pub const APP_ID: &str = "page.pulkit.orbweave";
pub const APP_NAME: &str = "Orbweave";
pub const APP_SUMMARY: &str = "Agent-first browser with Spaces";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handler {
    pub kind: &'static str,
    pub app: Option<String>,
    pub ours: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub registered: bool,
    pub handlers: Vec<Handler>,
}

impl Status {
    pub fn is_default(&self) -> bool {
        ["http", "https"].iter().all(|kind| self.handlers.iter().any(|handler| handler.kind == *kind && handler.ours))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    Applied,
    AskedInSettings,
}

#[cfg(target_os = "linux")]
pub use crate::linux::default_browser::{choose, refresh, remove, status};
#[cfg(target_os = "macos")]
pub use crate::macos::default_browser::{choose, refresh, remove, status};
#[cfg(target_os = "windows")]
pub use crate::windows::default_browser::{choose, refresh, remove, status};

#[cfg(test)]
mod tests {
    use super::*;

    fn handler(kind: &'static str, ours: bool) -> Handler {
        Handler { kind, app: None, ours }
    }

    #[test]
    fn the_default_browser_opens_both_web_schemes() {
        let mut status = Status { registered: true, handlers: vec![handler("http", true), handler("https", true), handler("pdf", false)] };
        assert!(status.is_default());
        status.handlers[1].ours = false;
        assert!(!status.is_default());
        assert!(!Status::default().is_default());
    }
}
