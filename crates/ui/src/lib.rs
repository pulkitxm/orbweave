mod assets;

pub use assets::{ASSETS, Asset};

pub const CHROME_PAGE: &str = "index.html";
pub const SETTINGS_PAGE: &str = "settings.html";
pub const LIBRARY_PAGE: &str = "library.html";
pub const START_PAGE: &str = "start.html";
pub const TASKS_PAGE: &str = "tasks.html";
pub const IMPORT_PAGE: &str = "import.html";
pub const SCHEME: &str = "orbweave";

pub fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    let name = normalize(path)?;
    ASSETS.iter().find(|a| a.path == name).map(|a| (a.mime, a.body.as_bytes()))
}

pub fn asset_for_url(url: &str) -> Option<(&'static str, &'static [u8])> {
    let rest = url.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let rest = strip_query(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if path.is_empty() { page_for_host(host).and_then(asset) } else { asset(path) }
}

pub fn settings_fields() -> &'static str {
    let body = asset("settings-fields.js").and_then(|(_, body)| std::str::from_utf8(body).ok()).unwrap_or_default();
    body.split_once('=').map(|(_, json)| json.trim().trim_end_matches(';')).unwrap_or_default()
}

pub fn paths() -> impl Iterator<Item = &'static str> {
    ASSETS.iter().map(|a| a.path)
}

fn page_for_host(host: &str) -> Option<&'static str> {
    match host {
        "" | "chrome" => Some(CHROME_PAGE),
        "settings" => Some(SETTINGS_PAGE),
        "library" => Some(LIBRARY_PAGE),
        "start" => Some(START_PAGE),
        "tasks" => Some(TASKS_PAGE),
        "import" => Some(IMPORT_PAGE),
        _ => None,
    }
}

fn strip_query(path: &str) -> &str {
    let end = path.find(['?', '#']).unwrap_or(path.len());
    &path[..end]
}

fn normalize(path: &str) -> Option<&str> {
    let path = strip_query(path).trim_start_matches('/');
    if path.split('/').any(|segment| segment == "..") {
        return None;
    }
    Some(match path {
        "" | "chrome" => CHROME_PAGE,
        "settings" => SETTINGS_PAGE,
        "library" => LIBRARY_PAGE,
        "start" => START_PAGE,
        "tasks" => TASKS_PAGE,
        "import" => IMPORT_PAGE,
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_and_page_aliases_resolve() {
        assert_eq!(asset("").map(|a| a.0), Some("text/html; charset=utf-8"));
        assert_eq!(asset("/index.html"), asset(""));
        assert_eq!(asset("settings"), asset("settings.html"));
        assert_eq!(asset("ui.css?v=3"), asset("ui.css"));
    }

    #[test]
    fn urls_on_the_scheme_resolve() {
        assert_eq!(asset_for_url("orbweave://settings"), asset(SETTINGS_PAGE));
        assert_eq!(asset_for_url("orbweave://library#history"), asset(LIBRARY_PAGE));
        assert_eq!(asset_for_url("orbweave://start"), asset(START_PAGE));
        assert_eq!(asset_for_url("orbweave://tasks"), asset(TASKS_PAGE));
        assert_eq!(asset_for_url("orbweave://import"), asset(IMPORT_PAGE));
        assert_eq!(asset_for_url("orbweave://settings/settings.js"), asset("settings.js"));
        assert_eq!(asset_for_url("orbweave://chrome/"), asset(CHROME_PAGE));
        assert_eq!(asset_for_url("orbweave://chrome/ui.js#x"), asset("ui.js"));
        assert!(asset_for_url("orbweave://nowhere").is_none());
        assert!(asset_for_url("https://settings").is_none());
    }

    #[test]
    fn unknown_and_escaping_paths_are_rejected() {
        assert!(asset("missing.js").is_none());
        assert!(asset("../Cargo.toml").is_none());
        assert!(asset("a/../ui.js").is_none());
    }
}
