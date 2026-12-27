mod support;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use orbweave::catalogue::{Catalogue, Slice};
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};
use support::{BINARY, Run, Seat, TempDir};

const QUIET_ENV: [(&str, &str); 3] = [
    ("ORBWEAVE_SCHEDULER", "off"),
    ("ORBWEAVE_UPDATE_BASE", "https://127.0.0.1:9/"),
    ("ORBWEAVE_KEYCHAIN_SERVICE", "orbweave.backup.e2e-never-created"),
];

struct Site {
    server: Server,
}

impl Site {
    fn start() -> Site {
        let router = Router::new()
            .get("/", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(200).header("Content-Type", "text/html").body(b"<title>home</title><h1>home</h1>".to_vec()))
            })
            .get("/slow", |_req: Request, ex: &mut Exchange<'_>| {
                std::thread::sleep(Duration::from_secs(3));
                ex.respond(Response::new(200))
            })
            .get("/login", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(
                    Response::new(200)
                        .header("Content-Type", "text/html")
                        .header("Set-Cookie", "session=signed-in; Path=/; Max-Age=86400")
                        .body(b"<title>signed in</title><h1>signed in</h1>".to_vec()),
                )
            });
        match Server::bind("127.0.0.1:0", ServerConfig::default(), router) {
            Ok(server) => Site { server },
            Err(error) => panic!("the fixture server did not start: {error}"),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

struct App {
    child: Option<Child>,
    data: TempDir,
    _seat: Seat,
}

fn quiet(data_dir: &Path) -> Command {
    let mut command = support::command(data_dir);
    for (key, value) in QUIET_ENV {
        command.env(key, value);
    }
    command
}

fn first_json(text: &str) -> Value {
    let start = text.find('{').unwrap_or_else(|| panic!("no JSON in {text:?}"));
    let end = text.rfind('}').unwrap_or_else(|| panic!("no JSON in {text:?}"));
    match serde_json::from_str(&text[start..=end]) {
        Ok(value) => value,
        Err(error) => panic!("output is not JSON ({error}): {text:?}"),
    }
}

impl App {
    fn launch() -> App {
        let seat = Seat::take();
        let data = TempDir::new("e2e-data");
        let child = support::start(&mut quiet(data.path()), data.path());
        App { child: Some(child), data, _seat: seat }
    }

    fn relaunch(mut previous: App) -> App {
        previous.stop();
        previous.child = Some(support::start(&mut quiet(previous.dir()), previous.dir()));
        previous
    }

    fn dir(&self) -> &Path {
        self.data.path()
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let run = RunDir::new(self.dir().join("run"));
        let started = Instant::now();
        while run.lock_is_held().unwrap_or(false) {
            assert!(started.elapsed() < Duration::from_secs(10), "the browser still holds its lock");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_saved(&self, file: &str, needle: &str) {
        let started = Instant::now();
        loop {
            let saved = std::fs::read_to_string(self.dir().join(file)).unwrap_or_default();
            if saved.replace([' ', '\n'], "").contains(needle) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "{file} never contained {needle}: {saved}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn agent(&self, args: &[&str]) -> Run {
        let output = quiet(self.dir()).args(args).arg("--no-launch").stdin(Stdio::null()).output();
        let output = output.unwrap_or_else(|error| panic!("cannot run {BINARY}: {error}"));
        Run {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn agent_json(&self, args: &[&str]) -> Value {
        let mut full = args.to_vec();
        full.push("--json");
        let run = self.agent(&full);
        assert!(run.ok(), "agent orbweave {} failed with {:?}: {}", args.join(" "), run.status, run.stderr);
        run.json()
    }

    fn human(&self, args: &[&str]) -> (bool, String) {
        let mut command = quiet(self.dir());
        command.args(args).arg("--no-launch").arg("--json");
        let run = support::person(&command);
        let ok = run.ok();
        let mut text = run.stdout;
        text.push_str(&run.stderr);
        (ok, text.replace('\r', ""))
    }

    fn human_json(&self, args: &[&str]) -> Value {
        let (ok, text) = self.human(args);
        assert!(ok, "human orbweave {} failed: {text}", args.join(" "));
        first_json(&text)
    }

    fn wait_cookie(&self, url: &str, name: &str) {
        let started = Instant::now();
        loop {
            let found = self.human_json(&["cookies", "get", "--url", url]);
            if found["cookies"].as_array().is_some_and(|cookies| cookies.iter().any(|cookie| cookie["name"] == json!(name))) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "{url} never set {name}: {found}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn eventually(&self, args: &[&str], test: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        loop {
            let value = self.agent_json(args);
            if test(&value) || started.elapsed() > Duration::from_secs(20) {
                return value;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn bundle_in(folder: &Path, name: &str) -> bool {
    let Ok(devices) = std::fs::read_dir(folder.join("devices")) else {
        return false;
    };
    devices.filter_map(Result::ok).any(|device| device.path().join("backups").join(name).is_file())
}

fn names(listed: &Value) -> Vec<String> {
    listed["spaces"].as_array().expect("spaces").iter().filter_map(|s| s["name"].as_str().map(str::to_owned)).collect()
}

fn space_id(listed: &Value, name: &str) -> String {
    listed["spaces"]
        .as_array()
        .expect("spaces")
        .iter()
        .find(|s| s["name"] == json!(name))
        .and_then(|s| s["space"].as_str())
        .unwrap_or_else(|| panic!("no Space {name} in {listed}"))
        .to_owned()
}

#[test]
fn the_data_slice_is_part_of_the_catalogue() {
    let catalogue = Catalogue::load();
    assert!(catalogue.owners.values().all(|slice| Slice::ALL.contains(slice)));
    assert_eq!(Slice::Data.name(), "data");
}

#[test]
fn spaces_are_created_themed_switched_and_guarded() {
    let app = App::launch();
    let first = app.agent_json(&["spaces", "list"]);
    let start = first["spaces"].as_array().map_or(0, Vec::len);
    assert!(start >= 1, "{first}");
    let home = first["spaces"].as_array().expect("spaces").iter().find(|s| s["active"] == json!(true)).expect("active")["space"]
        .as_str()
        .expect("space id")
        .to_owned();

    let scratch = app.agent_json(&["space", "create", "scratch"]);
    assert_eq!(scratch["ephemeral"], json!(true), "agents get ephemeral Spaces: {scratch}");
    let scratch_id = scratch["space"].as_str().expect("id").to_owned();

    let themed = app.agent_json(&["space", "set", "scratch", "--color", "#2f9e8f", "--accent", "#5ab0f0", "--name", "Scratch"]);
    assert_eq!(themed["color"], json!("#2f9e8f"));
    assert_eq!(themed["name"], json!("Scratch"));
    let bad = app.agent(&["space", "set", "Scratch", "--color", "teal"]);
    assert_eq!(bad.status, Some(2), "{}", bad.stderr);

    let order = app.agent_json(&["space", "reorder", "Scratch", "0"]);
    assert_eq!(order["order"][0], json!(scratch_id));
    let ids: Vec<String> = order["order"].as_array().expect("order").iter().filter_map(|id| id.as_str().map(str::to_owned)).collect();
    let at = ids.iter().position(|id| *id == home).expect("home in order");

    assert_eq!(app.agent_json(&["space", "switch", &home])["active"], json!(true));
    let next = app.agent_json(&["space", "next"]);
    assert_eq!(next["space"], json!(ids[(at + 1) % ids.len()]), "{next}");
    let back = app.agent_json(&["space", "previous"]);
    assert_eq!(back["space"], json!(home), "{back}");
    let before = app.agent_json(&["space", "previous"]);
    assert_eq!(before["space"], json!(ids[(at + ids.len() - 1) % ids.len()]), "{before}");

    let denied = app.agent(&["space", "access", &home, "off"]);
    assert!(!denied.ok());
    assert!(denied.stderr.starts_with("denied_by_policy"), "{}", denied.stderr);

    let work = app.human_json(&["space", "create", "Office"]);
    assert_eq!(work["ephemeral"], json!(false), "{work}");
    let refused = app.agent(&["space", "delete", "Office"]);
    assert!(refused.stderr.starts_with("approval_required"), "{}", refused.stderr);

    let hidden = app.human_json(&["space", "access", "Office", "off"]);
    assert_eq!(hidden["access"], json!("off"));
    let seen = app.agent_json(&["spaces", "list"]);
    assert!(!names(&seen).contains(&"Office".to_owned()), "{seen}");
    let missing = app.agent(&["space", "switch", "Office"]);
    assert!(missing.stderr.starts_with("not_found: no Space named Office"), "{}", missing.stderr);
    let unnamed = app.agent(&["space", "set", "Scratch", "--name", "   "]);
    assert_eq!(unnamed.status, Some(2), "{}", unnamed.stderr);
    let all = app.human_json(&["spaces", "list"]);
    assert!(names(&all).contains(&"Office".to_owned()), "{all}");

    let deleted = app.agent_json(&["space", "delete", "Scratch"]);
    assert_eq!(deleted["deleted"], json!(scratch_id));
    let removed = app.human_json(&["space", "delete", "Office"]);
    assert_eq!(removed["storeCleared"], json!(true), "{removed}");
    let left = app.agent_json(&["spaces", "list"]);
    assert_eq!(names(&left).len(), start, "{left}");
}

#[test]
fn agents_change_settings_with_approval_and_never_their_own_powers() {
    let app = App::launch();
    let read = app.agent_json(&["settings", "get", "tabs.sleep_after_minutes"]);
    assert_eq!(read["value"], json!(15));
    let held = app.agent(&["settings", "set", "appearance.show_url_bar", "false"]);
    assert!(held.stderr.starts_with("approval_required"), "{}", held.stderr);
    let id = held.stderr.split("(approval ").nth(1).and_then(|rest| rest.split(')').next()).expect("approval id").to_owned();
    app.human_json(&["approval", "respond", &id, "--decision", "allow_once"]);
    let approved = app.agent_json(&["settings", "set", "appearance.show_url_bar", "false"]);
    assert_eq!(approved["value"], json!(false), "{approved}");
    let again = app.agent(&["settings", "set", "tabs.sleep_after_minutes", "30"]);
    assert!(again.stderr.starts_with("approval_required"), "a different change needs its own approval: {}", again.stderr);
    for user_only in [
        &["settings", "set", "agents.default_access", "full"][..],
        &["settings", "set", "env.watch_commands", "{}"],
        &["settings", "reset"],
        &["backup", "code"],
    ] {
        let denied = app.agent(user_only);
        assert!(denied.stderr.starts_with("denied_by_policy"), "{user_only:?}: {}", denied.stderr);
    }

    let set = app.human_json(&["settings", "set", "tabs.sleep_after_minutes", "30"]);
    assert_eq!(set["value"], json!(30));
    assert_eq!(set["previous"], json!(15));
    assert_eq!(app.agent_json(&["settings", "get", "tabs.sleep_after_minutes"])["value"], json!(30));
    let (ok, text) = app.human(&["settings", "set", "tabs.sleep_after_minutes", "soon"]);
    assert!(!ok, "{text}");

    assert_eq!(app.agent_json(&["settings", "get", "appearance.motion"])["value"], json!("system"));
    assert_eq!(app.human_json(&["settings", "set", "appearance.motion", "off"])["value"], json!("off"));
    let (ok, text) = app.human(&["settings", "set", "appearance.motion", "fast"]);
    assert!(!ok, "{text}");

    let started = Instant::now();
    loop {
        let saved = std::fs::read_to_string(app.dir().join("settings.json")).unwrap_or_default();
        if saved.contains("\"sleep_after_minutes\": 30") || saved.contains("\"sleep_after_minutes\":30") {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "settings.json was not saved: {saved}");
        std::thread::sleep(Duration::from_millis(200));
    }

    let reset = app.human_json(&["settings", "reset", "tabs"]);
    assert_eq!(reset["value"]["sleep_after_minutes"], json!(15));
    let section = app.agent_json(&["settings", "get", "agents"]);
    assert_eq!(section["value"]["default_access"], json!("full"));
}

#[test]
fn site_permissions_and_site_data_are_cleared_per_space() {
    let site = Site::start();
    let app = App::launch();
    app.agent_json(&["tab", "open", &site.url("/login")]);
    let host = "127.0.0.1";

    let permissions = app.agent_json(&["site", "permissions", host]);
    assert_eq!(permissions["permissions"]["camera"], json!("ask"), "{permissions}");
    let reset = app.human_json(&["site", "permissions", "reset", host]);
    assert_eq!(reset["removed"], json!(0));

    let approval = app.agent(&["data", "clear", "--types", "cache"]);
    assert!(approval.stderr.starts_with("approval_required"), "{}", approval.stderr);

    let cleared = app.human_json(&["site", "data", "clear", host, "--types", "cookies"]);
    assert_eq!(cleared["types"], json!(["cookies"]), "{cleared}");
    let everything = app.human_json(&["data", "clear", "--types", "cache,permissions"]);
    assert_eq!(everything["types"], json!(["cache", "permissions"]), "{everything}");
    let wrong = app.human(&["data", "clear", "--types", "passwords"]);
    assert!(!wrong.0, "{}", wrong.1);
}

#[test]
fn an_agent_reads_kept_answers_and_never_changes_one() {
    let app = App::launch();
    let site = "https://meet.example.com";
    let args = |answer| ["site", "permissions", "set", site, "--permission", "camera", "--answer", answer];
    let set = app.human_json(&args("allow"));
    assert_eq!((&set["site"], &set["answer"]), (&json!(site), &json!("allow")), "{set}");

    let listed = app.agent_json(&["site", "permissions", "list"]);
    assert_eq!(listed["answers"][0]["permission"], json!("camera"), "{listed}");
    let elsewhere = app.agent_json(&["site", "permissions", "https://meet.example.com:8443"]);
    assert_eq!(elsewhere["permissions"]["camera"], json!("ask"), "{elsewhere}");

    for refused in [app.agent(&args("block")), app.agent(&["site", "permissions", "reset", site])] {
        assert!(refused.stderr.starts_with("denied_by_policy"), "{}", refused.stderr);
    }
    assert_eq!(app.agent_json(&["site", "permissions", site])["permissions"]["camera"], json!("allow"));
    let insecure = app.human(&["site", "permissions", "set", "http://meet.example.com", "--permission", "camera", "--answer", "allow"]);
    assert!(!insecure.0, "{}", insecure.1);

    assert!(app.agent(&["data", "clear", "show"]).stderr.starts_with("denied_by_policy"));
}

#[test]
fn imports_read_exported_bookmarks_into_a_new_space() {
    let app = App::launch();
    let file = app.dir().join("Bookmarks");
    let bookmarks = json!({ "roots": {
        "bookmark_bar": { "type": "folder", "name": "Bookmarks bar", "children": [
            { "type": "url", "name": "Example", "url": "https://example.com/" },
            { "type": "folder", "name": "Docs", "children": [{ "type": "url", "name": "Docs", "url": "https://docs.example.com/" }] }
        ]},
        "other": { "type": "folder", "name": "Other", "children": [] }
    }});
    std::fs::write(&file, bookmarks.to_string()).expect("write bookmarks");
    let path = file.to_string_lossy().into_owned();

    let sources = app.agent_json(&["import", "list"]);
    assert!(sources["sources"].is_array(), "{sources}");
    let denied = app.agent(&["import", "chrome", "--file", &path]);
    assert!(denied.stderr.starts_with("denied_by_policy"), "{}", denied.stderr);

    let preview = app.human_json(&["import", "chrome", "--file", &path, "--dry-run"]);
    assert_eq!(preview["links"], json!(2), "{preview}");
    let before = app.agent_json(&["spaces", "list"]);
    assert!(!names(&before).contains(&"Reading".to_owned()), "{before}");

    let imported = app.human_json(&["import", "chrome", "--file", &path, "--space-name", "Reading"]);
    assert_eq!(imported["spaces"][0]["created"], json!(true), "{imported}");
    let listed = app.agent_json(&["spaces", "list"]);
    assert!(names(&listed).contains(&"Reading".to_owned()), "{listed}");
    let tabs =
        listed["spaces"].as_array().expect("spaces").iter().find(|s| s["name"] == json!("Reading")).expect("Reading")["tabs"].clone();
    assert_eq!(tabs, json!(2), "{listed}");
}

#[test]
fn arc_imports_bring_looks_and_accept_both_files() {
    let app = App::launch();
    let color = |red: f64, green: f64, blue: f64| json!({ "red": red, "green": green, "blue": blue, "alpha": 1 });
    let gradient = json!({ "baseColors": [color(1.0, 0.5, 0.0), color(0.0, 0.2, 1.0)] });
    let sidebar = json!({ "sidebar": { "containers": [{ "global": {} }, {
        "spaces": ["A", {
            "id": "A",
            "title": "Research",
            "customInfo": {
                "iconType": { "icon": "star" },
                "windowTheme": { "background": { "single": { "_0": { "style": { "color": { "_0": { "blendedGradient": { "_0": gradient } } } } } } } }
            },
            "newContainerIDs": [{ "pinned": {} }, "P", { "unpinned": {} }, "U"]
        }],
        "items": [
            { "id": "P", "childrenIds": ["F"] },
            { "id": "F", "title": "Docs", "childrenIds": ["T1"] },
            { "id": "T1", "data": { "tab": { "savedURL": "https://docs.example.com/", "savedTitle": "Docs" } } },
            { "id": "U", "childrenIds": ["T2"] },
            { "id": "T2", "data": { "tab": { "savedURL": "https://today.example.com/", "savedTitle": "Today" } } }
        ]
    }] } });
    let json_file = app.dir().join("StorableSidebar.json");
    std::fs::write(&json_file, sidebar.to_string()).expect("write sidebar");
    let json_path = json_file.to_string_lossy().into_owned();
    let expected = json!({
        "name": "Research", "icon": "\u{2b50}", "color": "#ff8000", "accent": "#0033ff",
        "links": 2, "pinnedLinks": 1, "folders": 1, "todayLinks": 1, "created": true
    });
    for arguments in [vec!["import", "arc", "--file", &json_path, "--dry-run"], vec!["import", "arc", "--file", &json_path]] {
        let mut result = app.human_json(&arguments);
        let space = result["spaces"][0].as_object_mut().expect("space");
        assert!(space.remove("space").is_some());
        assert_eq!(result["spaces"][0], expected, "{result}");
    }
    let listed = app.agent_json(&["spaces", "list"]);
    let research = listed["spaces"].as_array().expect("spaces").iter().find(|s| s["name"] == json!("Research")).expect("Research").clone();
    assert_eq!((&research["color"], &research["icon"]), (&json!("#ff8000"), &json!("\u{2b50}")), "{listed}");

    let export = app.dir().join("Arc Data Export.md");
    let text = "# Travel\n\n## Favorites\n- https://maps.example.com/\n\n## Trips\n- https://trips.example.com/\n\n### 2026\n- https://trips.example.com/2026\n";
    std::fs::write(&export, text).expect("write export");
    let export_path = export.to_string_lossy().into_owned();
    let travel = app.human_json(&["import", "arc", "--file", &export_path]);
    let space = &travel["spaces"][0];
    assert_eq!((&space["name"], &space["pinnedLinks"], &space["folders"]), (&json!("Travel"), &json!(3), &json!(2)), "{travel}");

    std::fs::write(&export, "nothing to see").expect("write junk");
    let refused = app.human(&["import", "arc", "--file", &export_path]);
    assert!(!refused.0, "{}", refused.1);
}

#[test]
fn backups_run_verify_restore_and_schedule_with_sessions_sealed() {
    let site = Site::start();
    let app = App::launch();
    app.human_json(&["tab", "open", &site.url("/login")]);
    app.eventually(&["history", "search", "login"], |found| found["entries"].as_array().is_some_and(|entries| !entries.is_empty()));
    app.wait_cookie(&site.url("/"), "session");
    let folder = app.dir().join("bundles");
    let folder_text = folder.to_string_lossy().into_owned();

    let added = app.human_json(&["backup", "target", "add", "folder", &folder_text, "--id", "nas"]);
    assert_eq!(added["id"], json!("nas"), "{added}");
    let targets = app.agent_json(&["backup", "targets"]);
    assert!(targets["targets"].as_array().expect("targets").iter().any(|t| t["id"] == json!("nas")), "{targets}");

    let run = app.human_json(&["backup", "run", "--target", "nas", "--password", "correct horse"]);
    assert_eq!(run["sealed"], json!(true), "{run}");
    assert_eq!(run["key"], json!("password"));
    assert!(run["cookies"].as_u64().unwrap_or(0) >= 1, "the login cookie was not backed up: {run}");
    let visited = || app.agent_json(&["history", "search", "login"])["entries"].as_array().map_or(0, Vec::len);
    assert_eq!(visited(), 1, "the page is in the history");
    let name = run["name"].as_str().expect("bundle name").to_owned();
    assert!(bundle_in(&folder, &name), "{name} is not in this device's folder");
    let everywhere = app.agent_json(&["backup", "list", "--target", "nas", "--all-devices"]);
    assert_eq!(everywhere["bundles"][0]["device"], json!("this device"), "{everywhere}");

    let listed = app.agent_json(&["backup", "list", "--target", "nas"]);
    assert_eq!(listed["bundles"][0]["name"], json!(name), "{listed}");
    let verified = app.human_json(&["backup", "verify", "latest", "--target", "nas", "--password", "correct horse"]);
    assert_eq!(verified["ok"], json!(true), "{verified}");
    assert_eq!(verified["sealed"], json!(true));
    let wrong = app.human(&["backup", "verify", "latest", "--target", "nas", "--password", "wrong"]);
    assert!(!wrong.0, "{}", wrong.1);

    let guessing = app.agent(&["backup", "verify", "latest", "--target", "nas", "--password", "correct horse"]);
    assert!(guessing.stderr.starts_with("denied_by_policy"), "agents never pass backup passwords: {}", guessing.stderr);
    let exfiltrate = app.dir().join("agent-copy").to_string_lossy().into_owned();
    let elsewhere = app.agent(&["backup", "run", "--target", &format!("folder:{exfiltrate}")]);
    assert!(elsewhere.stderr.starts_with("denied_by_policy"), "{}", elsewhere.stderr);
    assert!(!app.dir().join("agent-copy").exists(), "an agent wrote a bundle outside the user's targets");
    let own_password = app.agent(&["backup", "run", "--target", "nas", "--password", "agent knows this"]);
    assert!(own_password.stderr.starts_with("denied_by_policy"), "{}", own_password.stderr);
    let no_key = app.agent(&["backup", "run", "--target", "nas"]);
    assert!(no_key.stderr.starts_with("needs_human"), "agents never create the keychain key: {}", no_key.stderr);
    assert!(!no_key.stdout.contains("recovery"), "{}", no_key.stdout);

    let approval = app.agent(&["backup", "restore", "latest", "--target", "nas", "--password", "correct horse"]);
    assert!(approval.stderr.starts_with("approval_required"), "{}", approval.stderr);

    app.human_json(&["space", "create", "Later"]);
    let preview = app.human_json(&["backup", "restore", "latest", "--target", "nas", "--password", "correct horse", "--dry-run"]);
    assert_eq!(preview["dryRun"], json!(true));
    assert!(!preview["spaces"].as_array().expect("spaces").contains(&json!("Later")), "{preview}");
    assert!(names(&app.agent_json(&["spaces", "list"])).contains(&"Later".to_owned()));

    app.human_json(&["history", "clear"]);
    assert_eq!(visited(), 0);
    let restored = app.human_json(&["backup", "restore", "latest", "--target", "nas", "--password", "correct horse"]);
    assert_eq!((restored["history"].as_u64(), visited()), (Some(1), 1), "{restored}");
    assert_eq!(restored["scope"], json!("whole"), "{restored}");
    assert!(restored["cookies"].as_u64().unwrap_or(0) >= 1, "{restored}");
    let undo = restored["undo"].as_str().expect("undo bundle").to_owned();
    assert!(app.dir().join("backups").join("pre-restore").join(&undo).is_file(), "the pre-restore bundle {undo} is missing");
    let after = app.agent_json(&["spaces", "list"]);
    assert!(!names(&after).contains(&"Later".to_owned()), "{after}");

    let original = names(&after)[0].clone();
    let copy =
        app.human_json(&["backup", "restore", &name, "--target", "nas", "--password", "correct horse", "--space", &original, "--as-new"]);
    assert_eq!(copy["scope"], json!("space"), "{copy}");
    let with_copy = app.agent_json(&["spaces", "list"]);
    let copy_name = format!("{original} (restored)");
    assert!(names(&with_copy).contains(&copy_name), "{with_copy}");
    assert!(!space_id(&with_copy, &copy_name).is_empty());

    let undone = app.human_json(&["backup", "restore", &undo, "--password", "correct horse"]);
    assert_eq!(undone["scope"], json!("whole"));
    assert!(names(&app.agent_json(&["spaces", "list"])).contains(&"Later".to_owned()));

    let pruned = app.human_json(&["backup", "prune", "--target", "nas", "--keep", "1", "--dry-run"]);
    assert_eq!(pruned["dryRun"], json!(true), "{pruned}");

    let schedule = app.human_json(&["backup", "schedule", "set", "*/30 * * * *", "--target", "nas"]);
    assert_eq!(schedule["osJob"], Value::Null, "tests never install OS jobs: {schedule}");
    assert!(schedule["nextRunMs"].as_i64().is_some(), "{schedule}");
    let id = schedule["id"].as_str().expect("schedule id").to_owned();
    let schedules = app.agent_json(&["backup", "schedule", "list"]);
    assert_eq!(schedules["schedules"][0]["cron"], json!("*/30 * * * *"), "{schedules}");
    let bad = app.human(&["backup", "schedule", "set", "61 * * * *"]);
    assert!(!bad.0, "{}", bad.1);
    let busy = app.human(&["backup", "target", "remove", "nas"]);
    assert!(!busy.0, "a target in use by a schedule must stay: {}", busy.1);
    app.human_json(&["backup", "schedule", "remove", &id]);
    let removed = app.human_json(&["backup", "target", "remove", "nas"]);
    assert_eq!(removed["removed"], json!("nas"));
}

#[test]
fn update_status_and_settings_are_wired_to_the_updater() {
    let app = App::launch();
    let status = app.eventually(&["update", "status"], |value| value.get("state").is_some());
    assert!(status["current"]["version"].is_string(), "{status}");
    let settings = app.agent_json(&["update", "settings", "get"]);
    assert!(settings["channel"].is_string(), "{settings}");
    let changed = app.agent_json(&["update", "settings", "set", "--no-automatic"]);
    assert_eq!(changed["automatic"], json!(false), "{changed}");
    let again = app.eventually(&["update", "status"], |value| value["automatic"] == json!(false));
    assert_eq!(again["automatic"], json!(false), "{again}");
    let denied = app.agent(&["update", "rollback"]);
    assert!(denied.stderr.starts_with("denied_by_policy"), "{}", denied.stderr);
}

#[test]
fn a_scheduled_job_backs_up_while_the_browser_is_closed_and_then_quits() {
    let mut app = App::launch();
    let folder = app.dir().join("nightly");
    let folder_text = folder.to_string_lossy().into_owned();
    app.human_json(&["backup", "target", "add", "folder", &folder_text, "--id", "nas"]);
    app.human_json(&["settings", "set", "backup.include_sessions", "false"]);
    app.human_json(&["settings", "set", "backup.encrypt", "false"]);
    let schedule = app.human_json(&["backup", "schedule", "set", "0 3 * * *", "--target", "nas"]);
    let id = schedule["id"].as_str().expect("schedule id").to_owned();
    app.human_json(&["settings", "set", "agents.enabled", "false"]);
    let refused = app.agent(&["backup", "run", "--target", "nas"]);
    assert!(refused.stderr.starts_with("denied_by_policy"), "{}", refused.stderr);
    let mixed = app.agent(&["backup", "run", "--schedule", &id, "--password", "x"]);
    assert_eq!(mixed.status, Some(2), "{}", mixed.stderr);
    let named = app.agent(&["--agent", "alpha", "backup", "run", "--schedule", &id]);
    assert!(named.stderr.starts_with("denied_by_policy"), "{}", named.stderr);
    app.wait_saved("settings.json", "\"agents\":{\"enabled\":false");
    app.wait_saved("settings.json", "\"cron\":\"03***\"");
    app.stop();

    let data_dir = app.dir().to_string_lossy().into_owned();
    let output = quiet(&std::env::temp_dir().join("orbweave-no-such-data-dir"))
        .args(["--data-dir", &data_dir, "backup", "run", "--target", &format!("folder:{folder_text}"), "--schedule", &id, "--json"])
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("cannot run {BINARY}: {error}"));
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let run = RunDir::new(app.dir().join("run"));
    let spawned = run.live_endpoint().ok().flatten().map(|endpoint| endpoint.pid);
    assert!(output.status.success(), "the scheduled job failed: {stderr}");
    let answer = first_json(&stdout);
    let name = answer["name"].as_str().expect("bundle name").to_owned();
    assert!(bundle_in(&folder, &name), "{name} was not written to the schedule's target");
    assert_eq!(answer["sealed"], json!(false), "{answer}");

    let started = Instant::now();
    while run.lock_is_held().unwrap_or(false) {
        if started.elapsed() > Duration::from_secs(20) {
            if let Some(pid) = spawned {
                support::kill(pid);
            }
            panic!("the browser started for the scheduled job did not quit");
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    let again = App::relaunch(app);
    let listed = again.human_json(&["backup", "schedule", "list"]);
    assert_eq!(listed["schedules"][0]["lastBackup"], json!(name), "{listed}");
    let soon = again.agent(&["backup", "run", "--schedule", &id]);
    assert!(soon.stderr.starts_with("resource_limit"), "{}", soon.stderr);
}

#[cfg(unix)]
#[test]
fn a_disk_that_stands_still_does_not_hold_up_the_browser() {
    use std::os::unix::fs::OpenOptionsExt;

    const WITHOUT_WAITING: i32 = if cfg!(target_os = "linux") { 0o4000 } else { 4 };

    let site = Site::start();
    let app = App::launch();
    app.human_json(&["tab", "open", &site.url("/?first")]);
    app.wait_saved("state.json", "/?first");
    let state = app.dir().join("state.json");
    std::fs::remove_file(&state).expect("the saved tabs");
    assert!(Command::new("mkfifo").arg(&state).status().expect("mkfifo").success());

    app.human_json(&["tab", "open", &site.url("/?second"), "--wait-until", "none"]);
    let started = Instant::now();
    let held = loop {
        match std::fs::OpenOptions::new().write(true).custom_flags(WITHOUT_WAITING).open(&state) {
            Ok(held) => break held,
            Err(error) => assert!(started.elapsed() < Duration::from_secs(30), "nothing was saved: {error}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut asking = quiet(app.dir()).args(["tabs", "list", "--no-launch"]).stdout(Stdio::null()).spawn().expect("the cli starts");
    let started = Instant::now();
    let answered = loop {
        if let Some(status) = asking.try_wait().expect("the cli") {
            break status.success();
        }
        if started.elapsed() > Duration::from_secs(20) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(held);
    let _ = asking.kill();
    let _ = asking.wait();
    assert!(answered, "the browser stood still with the disk");

    let started = Instant::now();
    while !std::fs::metadata(&state).is_ok_and(|found| found.is_file()) {
        assert!(started.elapsed() < Duration::from_secs(30), "the tabs were not saved once the disk went on");
        std::thread::sleep(Duration::from_millis(20));
    }
    app.wait_saved("state.json", "/?second");
}

#[test]
fn an_mcp_call_cut_off_by_the_end_of_the_input_says_so() {
    let site = Site::start();
    let app = App::launch();
    let requests = app.dir().join("requests.jsonl");
    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "pipe", "version": "1" } },
    });
    let wait = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "read", "arguments": { "url": site.url("/slow") } },
    });
    std::fs::write(&requests, format!("{initialize}\n{wait}\n")).expect("requests written");
    let input = std::fs::File::open(&requests).expect("requests opened");
    let output = quiet(app.dir()).args(["mcp", "--no-launch"]).stdin(input).output().expect("the bridge runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let answers: Vec<Value> = text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let answer = answers.iter().find(|answer| answer["id"] == json!(2)).unwrap_or_else(|| panic!("no answer: {text}"));
    let message = answer["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("the input ended"), "{answer}");
}
