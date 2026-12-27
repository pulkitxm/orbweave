use std::collections::BTreeSet;
use std::path::Path;

fn asset_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
}

#[test]
fn every_asset_is_served_with_a_matching_mime() {
    for path in orbweave_ui::paths() {
        let (mime, body) = orbweave_ui::asset(path).unwrap_or_else(|| panic!("{path} not served"));
        assert!(!body.is_empty(), "{path} is empty");
        let expected = match path.rsplit('.').next() {
            Some("html") => "text/html",
            Some("css") => "text/css",
            Some("js") => "text/javascript",
            Some("svg") => "image/svg+xml",
            other => panic!("unexpected extension {other:?}"),
        };
        assert!(mime.starts_with(expected), "{path} served as {mime}");
    }
}

#[test]
fn asset_folder_and_registry_match() {
    let on_disk: BTreeSet<String> = std::fs::read_dir(asset_dir())
        .expect("assets folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    let served: BTreeSet<String> = orbweave_ui::paths().map(str::to_owned).collect();
    assert_eq!(on_disk, served);
}

fn external_references(body: &str) -> Vec<String> {
    const ALLOWED: [&str; 1] = ["http://www.w3.org/2000/svg"];
    let mut found = Vec::new();
    for needle in ["http://", "https://", "url(//", "src=\"//", "href=\"//", "@import"] {
        let mut from = 0;
        while let Some(at) = body[from..].find(needle) {
            let start = from + at;
            let rest = &body[start..];
            let names_a_host = rest[needle.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '[');
            let is_scheme_prefix = needle.starts_with("http") && !names_a_host;
            if !is_scheme_prefix && !ALLOWED.iter().any(|a| rest.starts_with(a)) {
                found.push(rest.chars().take(60).collect());
            }
            from = start + needle.len();
        }
    }
    found
}

#[test]
fn assets_reference_no_external_urls() {
    for path in orbweave_ui::paths() {
        let (_, body) = orbweave_ui::asset(path).expect("served");
        let text = std::str::from_utf8(body).expect("utf-8");
        let found = external_references(text);
        assert!(found.is_empty(), "{path} references external resources: {found:?}");
    }
}

#[test]
fn external_reference_scan_catches_urls() {
    assert_eq!(external_references("a https://cdn.example/x.js").len(), 1);
    assert_eq!(external_references("background: url(//cdn/x.png)").len(), 1);
    assert!(external_references("xmlns=\"http://www.w3.org/2000/svg\"").is_empty());
    assert!(external_references("const url = 'https://' + host;").is_empty());
    assert_eq!(external_references("fetch('http://[::1]/x')").len(), 1);
}

fn local_references(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for attr in ["src=\"", "href=\""] {
        let mut from = 0;
        while let Some(at) = html[from..].find(attr) {
            let start = from + at + attr.len();
            let end = html[start..].find('"').map_or(html.len(), |n| start + n);
            let value = &html[start..end];
            if !value.starts_with('#') && !value.is_empty() {
                out.push(value.to_owned());
            }
            from = end;
        }
    }
    out
}

#[test]
fn pages_only_reference_served_assets() {
    for page in [
        orbweave_ui::CHROME_PAGE,
        orbweave_ui::SETTINGS_PAGE,
        orbweave_ui::LIBRARY_PAGE,
        orbweave_ui::START_PAGE,
        orbweave_ui::TASKS_PAGE,
        orbweave_ui::IMPORT_PAGE,
        "stopped.html",
        "warning.html",
        "certificate.html",
    ] {
        let (_, body) = orbweave_ui::asset(page).expect("page served");
        let html = std::str::from_utf8(body).expect("utf-8");
        let refs = local_references(html);
        assert!(!refs.is_empty(), "{page} loads nothing");
        for r in refs {
            assert!(orbweave_ui::asset(&r).is_some(), "{page} references missing asset {r}");
        }
    }
}

#[test]
fn chrome_page_loads_logic_before_the_app() {
    let (_, body) = orbweave_ui::asset(orbweave_ui::CHROME_PAGE).expect("served");
    let html = std::str::from_utf8(body).expect("utf-8");
    let app = html.find("src=\"ui.js\"").expect("ui.js loaded");
    for module in [
        "bridge.js",
        "icons.js",
        "layout.js",
        "diff.js",
        "tree.js",
        "palette.js",
        "gesture.js",
        "agents.js",
        "privacy.js",
        "theme.js",
        "format.js",
    ] {
        let at = html.find(&format!("src=\"{module}\"")).unwrap_or_else(|| panic!("{module} not loaded"));
        assert!(at < app, "{module} must load before ui.js");
    }
}

#[test]
fn the_chrome_listens_to_every_message_the_browser_posts() {
    let (_, body) = orbweave_ui::asset("ui.js").expect("served");
    let script = std::str::from_utf8(body).expect("utf-8");
    for kind in ["state", "commands", "toast", "palette", "find", "downloads", "focus", "agents", "clear"] {
        assert!(script.contains(&format!("bridge.on('{kind}'")), "nothing happens on {kind}");
    }
}

fn labels(script: &str) -> Vec<String> {
    const BEFORE: [&str; 9] =
        ["label: '", "text: '", "title: '", "'aria-label': '", "placeholder: '", "toast('", "say('", "'aria-label', '", "summary: '"];
    let quoted = |rest: &str| rest.split('\'').next().unwrap_or_default().to_owned();
    let mut found: Vec<String> = BEFORE.iter().flat_map(|before| script.split(before).skip(1).map(quoted)).collect();
    found.extend(script.split("iconButton('").skip(1).filter_map(|rest| rest.split_once("', '")).map(|(_, rest)| quoted(rest)));
    found
}

#[test]
fn labels_are_in_sentence_case() {
    const NAMES: [&str; 17] = [
        "Space",
        "Spaces",
        "Boost",
        "Boosts",
        "Today",
        "Markdown",
        "Arc",
        "Brave",
        "Chrome",
        "Edge",
        "Firefox",
        "Safari",
        "GitHub",
        "Settings",
        "System",
        "Import",
        "Documents",
    ];
    let mut loud = Vec::new();
    for path in orbweave_ui::paths().filter(|path| path.ends_with(".js")) {
        let (_, body) = orbweave_ui::asset(path).expect("served");
        for label in labels(std::str::from_utf8(body).expect("utf-8")) {
            let label = label.replace("\\u2026", "").replace("Privacy & Security", "").replace("Full Disk Access", "");
            let words: Vec<&str> = label.split(' ').collect();
            let starts = |at: usize| at == 0 || words[at - 1].ends_with(['.', ':', '?']);
            let out_of_place = words.iter().enumerate().any(|(at, word)| {
                let plain = word.trim_matches(|c: char| !c.is_alphanumeric());
                let capital = plain.starts_with(char::is_uppercase) && plain.chars().any(char::is_lowercase);
                capital && !starts(at) && !NAMES.contains(&plain)
            });
            if out_of_place {
                loud.push(format!("{path}: {label}"));
            }
        }
    }
    assert!(loud.is_empty(), "{loud:#?}");
}

#[test]
fn one_thing_has_one_name() {
    const OTHER_WORDS: [&str; 16] = [
        "Toggle sidebar",
        "Go forward",
        "Reload page",
        "Open settings",
        "Next match",
        "Previous match",
        "Close find bar",
        "Copy as Markdown",
        "Put tab to sleep",
        "Put other tabs to sleep",
        "Archive every tab in Today",
        "Restore all shortcuts",
        "Switch to ",
        "Clear downloads",
        "Exit Reader",
        "Reader View",
    ];
    let mut found = Vec::new();
    for path in orbweave_ui::paths().filter(|path| path.ends_with(".js")) {
        let (_, body) = orbweave_ui::asset(path).expect("served");
        let script = std::str::from_utf8(body).expect("utf-8");
        found.extend(OTHER_WORDS.iter().filter(|words| script.contains(&format!("'{words}"))).map(|words| format!("{path}: {words}")));
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn assets_have_no_em_dash() {
    for path in orbweave_ui::paths() {
        let (_, body) = orbweave_ui::asset(path).expect("served");
        assert!(!std::str::from_utf8(body).expect("utf-8").contains('\u{2014}'), "{path}");
    }
}
