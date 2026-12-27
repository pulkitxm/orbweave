mod browse;
mod support;

use browse::{Pages, Session, downloaded, eventually, user_tabs};
use serde_json::{Value, json};
use support::{OwnTime, TempDir};

fn set(session: &Session, key: &str, value: Value) {
    session.ok("settings.set", json!({ "key": key, "value": value }));
}

fn page_value(session: &Session, tab: &str, code: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": code }))["value"].clone()
}

fn dark(session: &Session, tab: &str) -> bool {
    page_value(session, tab, "matchMedia('(prefers-color-scheme: dark)').matches") == json!(true)
}

#[test]
fn colors_boosts_and_downloads_change_in_open_tabs() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/first"));
    for (mode, wanted) in [("dark", true), ("light", false), ("dark", true)] {
        set(&session, "appearance.mode", json!(mode));
        eventually("the page to change colors", || (dark(&session, &tab) == wanted).then_some(()));
    }

    let boost = json!([{ "id": "x1", "name": "Quiet", "domain": "127.0.0.1", "css": "h1 { display: none }", "js": "", "enabled": true }]);
    let display = "getComputedStyle(document.querySelector('h1')).display";
    set(&session, "boosts", boost);
    eventually("the Boost to apply", || (page_value(&session, &tab, display) == json!("none")).then_some(()));
    session.ok("settings.reset", json!({ "key": "boosts" }));
    eventually("the Boost to go", || (page_value(&session, &tab, display) == json!("block")).then_some(()));

    let folder = session.scratch("picked");
    std::fs::create_dir_all(&folder).expect("create the folder");
    set(&session, "general.downloads_dir", json!("~/picked"));
    page_value(&session, &tab, &format!("location.href = '{}'", pages.url("/report.txt")));
    let done = downloaded(&session, "report.txt");
    assert!(folder.join("report.txt").exists(), "the download landed elsewhere: {done}");
}

#[test]
fn the_http_server_follows_the_agent_settings() {
    let session = Session::launch();
    let url = || session.ok("capabilities", json!({}))["http"].as_str().map(str::to_owned);
    let first = url().expect("the HTTP server runs");
    set(&session, "agents.enabled", json!(false));
    assert_eq!(url(), None);
    assert!(std::net::TcpStream::connect(first.trim_start_matches("http://")).is_err(), "{first} still answers");
    set(&session, "agents.enabled", json!(true));
    let again = url().expect("the HTTP server runs again");
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr()).expect("a free port").port();
    set(&session, "agents.port", json!(port));
    assert_ne!(url(), Some(again));
    assert_eq!(url(), Some(format!("http://127.0.0.1:{port}")));
}

#[test]
fn one_setting_opens_in_the_settings_page() {
    let session = Session::launch();
    session.ok("settings.show", json!({ "setting": "appearance.mode" }));
    let shown = |end: &str| user_tabs(&session).iter().any(|tab| tab["url"].as_str().unwrap_or_default().ends_with(end));
    eventually("the settings page at one setting", || shown("#appearance.mode").then_some(()));
    session.fails("settings.show", json!({ "setting": "appearance.nope" }));
}

#[test]
fn a_tab_moves_between_sites_and_built_in_pages_at_once() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/first"));
    let moves = OwnTime::of(session.process());
    for (url, title) in [("orbweave://settings", "Settings"), ("orbweave://library", "Library")] {
        let page = session.ok("navigate", json!({ "tab": tab, "url": url }));
        assert_eq!(page["title"], json!(title), "{page}");
        assert!(page["snapshot"].is_null(), "{page}");
    }
    let back = session.ok("navigate", json!({ "tab": tab, "url": pages.url("/page/second") }));
    assert!(back["snapshot"].is_string(), "{back}");
    let taken = moves.elapsed();
    assert!(taken < std::time::Duration::from_secs(9), "three moves took {taken:?}");
}

#[test]
fn launch_and_quit_settings_are_followed() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let pinned = session.open(&pages.url("/page/pinned"));
    session.ok("tab.pin", json!({ "tab": pinned }));
    let today = session.open(&pages.url("/page/today"));
    let visits = |session: &Session| session.ok("history.search", json!({ "query": "page" }))["entries"].as_array().map_or(0, Vec::len);
    eventually("the visits to be recorded", || (visits(&session) > 0).then_some(()));
    set(&session, "tabs.lazy_restore", json!(false));
    session.relaunch();
    eventually("both tabs to load", || {
        let tabs = user_tabs(&session);
        (tabs.len() >= 2 && tabs.iter().all(|tab| tab["sleeping"] == json!(false))).then_some(())
    });
    set(&session, "general.restore_session", json!(false));
    set(&session, "tabs.lazy_restore", json!(true));
    set(&session, "privacy.clear_history_on_exit", json!(true));
    session.relaunch();
    let ids: Vec<Value> = user_tabs(&session).iter().map(|tab| tab["tab"].clone()).collect();
    assert!(ids.contains(&json!(pinned)) && !ids.contains(&json!(today)), "{ids:?}");
    let kept = session.ok("history.search", json!({ "query": "today" }));
    assert!(!kept.to_string().contains("/page/today"), "{kept}");
}

#[test]
fn what_is_cleared_at_the_end_leaves_no_copy_on_disk() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let stays = session.open(&pages.url("/page/stays"));
    let closed = session.open(&pages.url("/page/private"));
    session.ok("tab.close", json!({ "tab": closed }));
    session.ok("navigate", json!({ "tab": stays, "url": pages.url("/report.txt"), "snapshot": false }));
    let files =
        ["state.json", "state.previous.json", "history.jsonl", "history.previous.jsonl", "downloads.json", "downloads.previous.json"];
    let holds = |session: &Session, name: &str, words: &str| {
        std::fs::read_to_string(session.data_file(name)).is_ok_and(|text| text.contains(words))
    };
    let on_disk = |session: &Session, words: &str| files.into_iter().filter(|name| holds(session, name, words)).count();
    eventually("the closed tab to be saved", || (on_disk(&session, "/page/private") > 0).then_some(()));
    eventually("the download to be saved", || (on_disk(&session, "\"done\"") > 0).then_some(()));
    set(&session, "privacy.clear_history_on_exit", json!(true));
    session.relaunch();
    for name in ["state.json", "state.previous.json"] {
        let text = std::fs::read_to_string(session.data_file(name)).expect(name);
        let state: Value = serde_json::from_str(&text).expect(name);
        assert_eq!(state["closed"].as_array().map_or(0, Vec::len), 0, "{name}: {}", state["closed"]);
    }
    let left: Vec<&str> =
        files.into_iter().skip(2).filter(|name| ["/page/private", "report.txt"].iter().any(|words| holds(&session, name, words))).collect();
    assert_eq!(left, [] as [&str; 0]);
}

struct Dialogs {
    folder: TempDir,
    session: Session,
}

impl Dialogs {
    fn launch() -> Dialogs {
        let folder = TempDir::new("dialog-answers");
        let session = Session::launch_with(&[("ORBWEAVE_TEST_PICK", &folder.path().to_string_lossy())], |_| {});
        Dialogs { folder, session }
    }

    fn asked(&self) -> Value {
        let read = || serde_json::from_slice(&std::fs::read(self.folder.path().join("asked.json")).ok()?).ok();
        eventually("the dialog", read)
    }

    fn answer(&self, paths: &[&str]) {
        let draft = self.folder.path().join("draft.json");
        std::fs::write(&draft, json!(paths).to_string()).expect("write the answer");
        std::fs::rename(draft, self.folder.path().join("answer.json")).expect("give the answer");
    }

    fn during(&self, key: &str, act: impl FnOnce(Value)) -> Result<Value, Value> {
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| self.session.call("settings.choose", json!({ "key": key })));
            act(self.asked());
            waiting.join().expect("the command answers")
        })
    }

    fn choose(&self, key: &str, paths: &[&str]) -> (Value, Value) {
        let mut asked = Value::Null;
        let reply = self.during(key, |request| {
            asked = request;
            self.answer(paths);
        });
        (asked, reply.unwrap_or_else(|error| panic!("{key}: {error}")))
    }

    fn setting(&self, key: &str) -> Value {
        self.session.ok("settings.get", json!({ "key": key }))["value"].clone()
    }
}

#[test]
fn a_chosen_folder_is_stored_in_its_setting() {
    let dialogs = Dialogs::launch();
    let folder = dialogs.session.scratch("chosen");
    std::fs::create_dir_all(&folder).expect("create the folder");
    let folder = folder.to_str().expect("a text path");
    for key in ["general.downloads_dir", "env.downloads_dir", "env.recordings_dir"] {
        let (asked, reply) = dialogs.choose(key, &[folder]);
        assert_eq!(asked, json!({ "pick": "folder", "start": null }), "{key}");
        assert_eq!(reply, json!({ "key": key, "path": folder }));
        assert_eq!(dialogs.setting(key), json!(folder));
        assert_eq!(dialogs.choose(key, &[]), (json!({ "pick": "folder", "start": folder }), json!({ "key": key })));
        assert_eq!(dialogs.setting(key), json!(folder), "closing the dialog changed {key}");
    }
    dialogs.choose("page.upload_roots", &[folder]);
    dialogs.choose("page.upload_roots", &["/srv/shared"]);
    dialogs.choose("page.upload_roots", &[folder]);
    assert_eq!(dialogs.setting("page.upload_roots"), json!([folder, "/srv/shared"]));
    dialogs.choose("backup.target", &[folder]);
    assert_eq!(dialogs.setting("backup.target"), json!({ "kind": "folder", "path": folder }));
}

#[test]
fn files_are_chosen_but_not_stored() {
    let dialogs = Dialogs::launch();
    let before = dialogs.setting("");
    let (asked, reply) = dialogs.choose("passwords.import", &["/tmp/in.csv"]);
    assert_eq!(asked, json!({ "pick": "files", "multiple": false, "types": ["csv"] }));
    assert_eq!(reply["path"], json!("/tmp/in.csv"));
    let (asked, reply) = dialogs.choose("bookmarks.import", &["/tmp/Bookmarks"]);
    assert_eq!(asked, json!({ "pick": "files", "multiple": false, "types": [] }));
    assert_eq!(reply["path"], json!("/tmp/Bookmarks"));
    let target = dialogs.session.scratch("out.csv");
    let target = target.to_str().expect("a text path");
    let (asked, reply) = dialogs.choose("passwords.export", &[target]);
    assert_eq!((&asked["pick"], &asked["types"]), (&json!("save"), &json!(["csv"])));
    assert_eq!(reply["path"], json!(target));
    assert_eq!(dialogs.setting(""), before);
    std::fs::write(target, "kept").expect("write the file");
    let refused = dialogs.during("passwords.export", |_| dialogs.answer(&[target])).expect_err("the file exists");
    assert!(refused["message"].as_str().is_some_and(|message| message.contains("already exists")), "{refused}");
}

#[test]
fn one_dialog_opens_at_a_time_and_closes_with_its_window() {
    let dialogs = Dialogs::launch();
    let key = "general.downloads_dir";
    let reply = dialogs.during(key, |_| {
        let second = dialogs.session.fails("settings.choose", json!({ "key": "env.recordings_dir" }));
        assert_eq!(second["code"], json!("dialog_open"), "{second}");
        dialogs.session.ok("tabs.list", json!({}));
        dialogs.session.ok("window.close", json!({}));
    });
    assert_eq!(reply, Ok(json!({ "key": key })));
    assert_eq!(dialogs.setting(key), Value::Null);
    let refused = dialogs.session.fails("settings.choose", json!({ "key": key }));
    assert!(refused["message"].as_str().is_some_and(|message| message.contains("needs an open window")), "{refused}");
    dialogs.session.ok("window.new", json!({}));
    dialogs.choose(key, &["/srv/web"]);
    assert_eq!(dialogs.setting(key), json!("/srv/web"));
}

#[test]
fn only_people_choose_and_only_known_places_are_shown() {
    let session = Session::launch();
    let refused = session.agent("settings.choose", json!({ "key": "general.downloads_dir" })).expect_err("agents are refused");
    assert_eq!(refused["code"], json!("denied_by_policy"), "{refused}");
    let hidden = session.fails("settings.choose", json!({ "key": "general.downloads_dir" }));
    assert!(hidden["message"].as_str().is_some_and(|message| message.contains("needs a visible window")), "{hidden}");
    session.fails("settings.choose", json!({ "key": "appearance.mode" }));
    session.fails("settings.choose", json!({ "key": "passwords.import", "reveal": true }));
    let reveal = json!({ "key": "general.downloads_dir", "reveal": true });
    assert_eq!(session.fails("settings.choose", reveal.clone())["code"], json!("not_found"));
    set(&session, "general.downloads_dir", json!("~/not-there"));
    assert_eq!(session.fails("settings.choose", reveal)["code"], json!("not_found"));
}

#[test]
fn a_changed_setting_is_put_back_from_the_page() {
    let session = Session::launch();
    set(&session, "tabs.sleep_after_minutes", json!(30));
    let tab = session.open("orbweave://settings#tabs");
    let look = |code: &str| {
        let reply = session.call("evaluate", json!({ "tab": tab, "js": code, "world": "page" }));
        reply.map(|value| value["value"].clone()).unwrap_or_default()
    };
    let button = "document.querySelector('[aria-label=\"Reset Sleep after\"]')";
    let seen = "checkVisibility({ visibilityProperty: true })";
    eventually("the way back", || (look(&format!("{button}?.{seen}")) == json!(true)).then_some(()));
    assert_eq!(look(&format!("document.querySelector('[aria-label=\"Reset Maximum awake tabs\"]').{seen}")), json!(false));
    look(&format!("{button}.focus(); {button}.click(); return 1;"));
    let after = format!("[{button}.{seen},document.activeElement.value, document.activeElement.ariaLabel]");
    eventually("the default to be back", || (look(&after) == json!([false, "15", "Sleep after"])).then_some(()));
    assert_eq!(session.ok("settings.get", json!({ "key": "tabs.sleep_after_minutes" }))["value"], json!(15));
}
