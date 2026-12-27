#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub path: &'static str,
    pub mime: &'static str,
    pub body: &'static str,
}

const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

macro_rules! asset {
    ($path:literal, $mime:expr) => {
        Asset { path: $path, mime: $mime, body: include_str!(concat!("../assets/", $path)) }
    };
}

pub const ASSETS: &[Asset] = &[
    asset!("index.html", HTML),
    asset!("settings.html", HTML),
    asset!("library.html", HTML),
    asset!("start.html", HTML),
    asset!("tasks.html", HTML),
    asset!("import.html", HTML),
    asset!("stopped.html", HTML),
    asset!("warning.html", HTML),
    asset!("certificate.html", HTML),
    asset!("tokens.css", CSS),
    asset!("ui.css", CSS),
    asset!("pages.css", CSS),
    asset!("settings.css", CSS),
    asset!("library.css", CSS),
    asset!("start.css", CSS),
    asset!("tasks.css", CSS),
    asset!("import.css", CSS),
    asset!("warning.css", CSS),
    asset!("bridge.js", JS),
    asset!("icons.js", JS),
    asset!("theme.js", JS),
    asset!("format.js", JS),
    asset!("layout.js", JS),
    asset!("diff.js", JS),
    asset!("tree.js", JS),
    asset!("palette.js", JS),
    asset!("gesture.js", JS),
    asset!("agents.js", JS),
    asset!("privacy.js", JS),
    asset!("settings-fields.js", JS),
    asset!("settings-model.js", JS),
    asset!("ui.js", JS),
    asset!("settings.js", JS),
    asset!("library.js", JS),
    asset!("start.js", JS),
    asset!("tasks.js", JS),
    asset!("import.js", JS),
    asset!("stopped.js", JS),
    asset!("warning.js", JS),
    asset!("certificate.js", JS),
];
