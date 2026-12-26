mod browse;
mod support;

use std::path::PathBuf;

use browse::{Session, eventually, user_tabs};
use orbweave::catalogue::Catalogue;
use serde_json::{Value, json};
use support::TempDir;

fn in_page(session: &Session, tab: &str, js: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone()
}

fn shows(session: &Session, tab: &str, what: &str, js: &str) {
    eventually(what, || (in_page(session, tab, js) == json!(true)).then_some(()));
}

fn press(session: &Session, tab: &str, label: &str) {
    let found =
        format!("Array.from(document.querySelectorAll('button, a.btn')).find((node) => node.textContent.trim() === {})", json!(label));
    shows(session, tab, label, &format!("!!{found}"));
    in_page(session, tab, &format!("setTimeout(() => {found}.click(), 0); return true;"));
}

fn heading(session: &Session, tab: &str, text: &str) {
    shows(
        session,
        tab,
        text,
        &format!("document.activeElement.id === 'step-title' && document.activeElement.textContent === {}", json!(text)),
    );
}

fn space_names(session: &Session) -> Vec<String> {
    let listed = session.ok("spaces.list", json!({}));
    listed["spaces"].as_array().expect("spaces").iter().filter_map(|space| space["name"].as_str().map(str::to_owned)).collect()
}

fn bookmarks() -> String {
    json!({ "roots": {
        "bookmark_bar": { "type": "folder", "name": "Bookmarks bar", "children": [
            { "type": "url", "name": "Example", "url": "https://example.com/" },
            { "type": "folder", "name": "Docs", "children": [{ "type": "url", "name": "Docs", "url": "https://docs.example.com/" }] }
        ]},
        "other": { "type": "folder", "name": "Other", "children": [] }
    }})
    .to_string()
}

fn chrome_file(home: &TempDir) -> PathBuf {
    let root = if cfg!(target_os = "macos") {
        "Library/Application Support/Google/Chrome"
    } else if cfg!(windows) {
        "AppData/Local/Google/Chrome/User Data"
    } else {
        ".config/google-chrome"
    };
    home.path().join(root).join("Default").join("Bookmarks")
}

fn launch(home: &TempDir) -> Session {
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    let (root, config, local) =
        (text(home.path().to_owned()), text(home.path().join(".config")), text(home.path().join("AppData").join("Local")));
    Session::launch_with(&[("HOME", &root), ("USERPROFILE", &root), ("XDG_CONFIG_HOME", &config), ("LOCALAPPDATA", &local)], |_| {})
}

fn write_bookmarks(path: &PathBuf) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("create the profile");
    std::fs::write(path, bookmarks()).expect("write bookmarks");
}

fn import_page(session: &Session) -> String {
    session.ok("import.show", json!({}))["tab"].as_str().expect("the import tab").to_owned()
}

#[test]
fn a_person_previews_then_imports_and_goes_to_the_new_space() {
    let home = TempDir::new("import-home");
    write_bookmarks(&chrome_file(&home));
    let session = launch(&home);
    let page = import_page(&session);
    assert_eq!(import_page(&session), page, "the import page opens once");

    shows(&session, &page, "the Chrome card", "document.querySelectorAll('.source[data-browser=\"chrome\"]').length === 1");
    in_page(&session, &page, "setTimeout(() => document.querySelector('.source[data-browser=\"chrome\"]').click(), 0); return true;");
    heading(&session, &page, "What comes over from Chrome");
    let row = in_page(&session, &page, "document.querySelector('[data-space=\"Chrome\"]').textContent");
    let row = row.as_str().expect("the preview row");
    assert!(row.contains("2 pinned tabs, 1 folder") && row.contains("New Space"), "{row}");
    assert!(!space_names(&session).contains(&"Chrome".to_owned()), "a preview changes nothing");

    press(&session, &page, "Back");
    heading(&session, &page, "Found on this computer");
    in_page(&session, &page, "setTimeout(() => document.querySelector('.source[data-browser=\"chrome\"]').click(), 0); return true;");
    press(&session, &page, "Import 2 links");
    heading(&session, &page, "2 links imported from Chrome");
    assert!(space_names(&session).contains(&"Chrome".to_owned()));

    press(&session, &page, "Go to Chrome");
    eventually("the new Space to be active", || {
        let listed = session.ok("spaces.list", json!({}));
        let spaces = listed["spaces"].as_array().cloned().unwrap_or_default();
        spaces.iter().any(|space| space["name"] == json!("Chrome") && space["active"] == json!(true)).then_some(())
    });
    let again = session.ok("import.chrome", json!({ "dryRun": true }));
    assert_eq!(again["links"], json!(0), "{again}");
}

#[test]
fn an_empty_computer_can_still_import_a_file_and_errors_say_what_to_do() {
    let home = TempDir::new("import-home");
    let session = launch(&home);
    let page = import_page(&session);
    if !cfg!(target_os = "macos") {
        shows(&session, &page, "the empty state", "document.querySelector('#found').textContent.includes('No other browsers found')");
    }
    let choose = |path: &str| {
        shows(&session, &page, "the file form", "!!document.querySelector('#file-path')");
        let js = format!(
            "const field = document.querySelector('#file-path'); field.value = {}; setTimeout(() => field.form.requestSubmit(), 0); return true;",
            json!(path)
        );
        in_page(&session, &page, &js);
    };
    let says = |text: &str| {
        let js =
            format!("Array.from(document.querySelectorAll('[role=\"alert\"]')).some((node) => node.textContent.includes({}))", json!(text));
        shows(&session, &page, text, &js);
    };

    choose("Bookmarks");
    says("Enter the full path");
    let missing = home.path().join("nowhere").to_string_lossy().into_owned();
    choose(&missing);
    says("There is no file at this path");
    let broken = home.path().join("broken");
    std::fs::write(&broken, "{}").expect("write a broken file");
    choose(&broken.to_string_lossy());
    says("This file could not be read as Chrome bookmarks");
    assert!(!space_names(&session).contains(&"Chrome".to_owned()));

    let file = home.path().join("exported").join("Bookmarks");
    write_bookmarks(&file);
    choose(&file.to_string_lossy());
    press(&session, &page, "Import 2 links");
    heading(&session, &page, "2 links imported from Chrome");
}

#[test]
fn the_start_page_and_settings_lead_to_the_import_page() {
    let home = TempDir::new("import-home");
    let session = launch(&home);
    let at_import = |tab: &str| {
        user_tabs(&session)
            .iter()
            .any(|entry| entry["tab"] == json!(tab) && entry["url"].as_str().is_some_and(|url| url.contains("import")))
    };
    let start = eventually("the first tab", || user_tabs(&session).first().and_then(|tab| tab["tab"].as_str().map(str::to_owned)));
    press(&session, &start, "Import from another browser");
    eventually("the import page in the same tab", || at_import(&start).then_some(()));
    session.ok("tab.close", json!({ "tab": start }));

    let settings = session.ok("settings.show", json!({}))["tab"].as_str().expect("the settings tab").to_owned();
    press(&session, &settings, "Choose browser");
    eventually("the import page from settings", || {
        user_tabs(&session).iter().any(|tab| tab["url"].as_str().is_some_and(|url| url.contains("import"))).then_some(())
    });

    let catalogue = Catalogue::load();
    let command = catalogue.registry.get("import.show").expect("the command");
    assert!(command.surfaces.palette && command.title == "Import from another browser", "the command bar lists it");

    session.ok("favorite.add", json!({ "url": "https://example.com/" }));
    let start = session.ok("window.new", json!({}))["tab"].as_str().expect("a new tab").to_owned();
    shows(&session, &start, "the favorite", "!!document.querySelector('#favorites')");
    assert_eq!(in_page(&session, &start, "!!document.querySelector('#import')"), json!(false), "the offer goes once something is saved");
}

#[test]
fn agents_cannot_open_the_import_page_or_press_import() {
    let home = TempDir::new("import-home");
    write_bookmarks(&chrome_file(&home));
    let session = launch(&home);
    session.ok("settings.set", json!({ "key": "agents.confirm_sensitive", "value": false }));
    session.ok("settings.set", json!({ "key": "page.page_world_eval", "value": true }));
    let refused = |id: &str, args: Value| match session.agent(id, args.clone()) {
        Ok(value) => panic!("an agent ran {id} {args}: {value}"),
        Err(error) => assert_eq!(error["code"], json!("denied_by_policy"), "{id} {args}: {error}"),
    };

    refused("import.show", json!({}));
    refused("import.chrome", json!({}));
    refused("import.chrome", json!({ "dryRun": true }));
    let own = session.agent("tab.open", json!({ "url": "about:blank" })).expect("an agent tab")["tab"].clone();
    for url in ["orbweave://import", "orbweave://import/", "orbweave://import.html", "orbweave://chrome/import.html", "orbweave://import#x"]
    {
        refused("tab.open", json!({ "url": url }));
        refused("navigate", json!({ "url": url, "tab": own }));
    }

    let shown = import_page(&session);
    shows(&session, &shown, "the Chrome card", "!!document.querySelector('.source')");
    in_page(&session, &shown, "setTimeout(() => document.querySelector('.source').click(), 0); return true;");
    shows(&session, &shown, "the preview", "!!document.querySelector('.btn.primary')");
    let hidden = session.ok("tab.open", json!({ "url": "orbweave://import", "background": true }))["tab"].as_str().expect("tab").to_owned();
    let start = session.agent("tab.open", json!({ "url": "orbweave://start" })).expect("an agent start page")["tab"]
        .as_str()
        .expect("tab")
        .to_owned();
    let script = "document.querySelector('.btn.primary').click()";
    for tab in [&shown, &hidden, &start] {
        refused("evaluate", json!({ "tab": tab, "js": script }));
        refused("evaluate", json!({ "tab": tab, "js": script, "world": "page" }));
        refused("wait.for", json!({ "tab": tab, "js": script, "timeout": 500 }));
        refused("click", json!({ "tab": tab, "target": "Import 2 links" }));
        refused("act", json!({ "tab": tab, "action": "click", "target": "Import 2 links" }));
        refused("press", json!({ "tab": tab, "keys": "Enter" }));
        refused("mouse.click", json!({ "tab": tab, "x": 40, "y": 300 }));
        refused("keyboard.type", json!({ "tab": tab, "text": "x" }));
        refused("snapshot", json!({ "tab": tab }));
    }
    let batch = session.agent("run", json!({ "tab": start, "steps": [{ "tool": "evaluate", "js": script }] }));
    let said = batch.unwrap_or_else(|error| error).to_string();
    assert!(said.contains("page commands cannot use"), "{said}");

    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!space_names(&session).contains(&"Chrome".to_owned()), "nothing was imported");
    let listed = session.mcp(
        &["--profile", "full"],
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "probe", "version": "1" } } }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        ],
    );
    let tools = listed[1]["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|tool| tool["name"] == json!("import_list")));
    assert!(!tools.iter().any(|tool| tool["name"] == json!("import_show") || tool["name"] == json!("import_chrome")));
}
