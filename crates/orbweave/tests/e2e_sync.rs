mod support;
#[path = "../../backup/tests/stand_in/world.rs"]
mod world;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use orbweave_core::sync::Document;
use orbweave_net::endpoint::RunDir;
use serde_json::{Value, json};
use support::{BINARY, Fixture, Seat, TempDir, person};
use world::{TOKEN, World};

const QUIET_ENV: [(&str, &str); 3] = [
    ("ORBWEAVE_SCHEDULER", "off"),
    ("ORBWEAVE_UPDATE_BASE", "https://127.0.0.1:9/"),
    ("ORBWEAVE_KEYCHAIN_SERVICE", "orbweave.backup.e2e-never-created"),
];
const PASSPHRASE: &str = "correct horse";
const PATIENCE: Duration = Duration::from_secs(40);

struct Machine {
    child: Option<Child>,
    data: TempDir,
    env: Vec<(&'static str, OsString)>,
}

impl Machine {
    fn launch(name: &str) -> Machine {
        Machine::launch_with(name, Vec::new())
    }

    fn launch_with(name: &str, env: Vec<(&'static str, OsString)>) -> Machine {
        let mut machine = Machine { child: None, data: TempDir::new(name), env };
        machine.start();
        machine
    }

    fn sharing(name: &str, folder: &Path) -> Machine {
        let machine = Machine::launch(name);
        machine.human(&["backup", "target", "add", "folder", &folder.to_string_lossy(), "--id", "shared", "--default"]);
        machine.set("backup.encrypt", "false");
        machine.set("backup.sync_settings", "true");
        machine
    }

    fn command(&self) -> Command {
        let mut command = support::command(self.data.path());
        command.envs(QUIET_ENV).envs(self.env.iter().map(|(name, value)| (name, value)));
        command
    }

    fn start(&mut self) {
        self.child = Some(support::start(&mut self.command(), self.data.path()));
    }

    fn run_dir(&self) -> RunDir {
        RunDir::new(self.data.path().join("run"))
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let run = self.run_dir();
        wait_for("the browser to stop", PATIENCE, || !run.lock_is_held().unwrap_or(false));
    }

    fn human(&self, args: &[&str]) -> Value {
        let mut command = self.command();
        command.args(args).args(["--no-launch", "--json"]);
        let run = person(&command);
        assert!(run.ok(), "orbweave {} failed: {} {}", args.join(" "), run.stdout, run.stderr);
        let json = run.stdout.lines().rev().find(|line| line.trim_start().starts_with(['{', '[']));
        json.and_then(|json| serde_json::from_str(json).ok()).unwrap_or(Value::Null)
    }

    fn refused(&self, args: &[&str]) -> String {
        let mut command = self.command();
        command.args(args).arg("--no-launch");
        let run = person(&command);
        assert!(!run.ok(), "orbweave {} went through: {}", args.join(" "), run.stdout);
        let text = run.stdout + &run.stderr;
        for secret in [TOKEN, PASSPHRASE] {
            assert!(!text.contains(secret), "{text}");
        }
        text
    }

    fn agent(&self, args: &[&str]) -> Result<Value, String> {
        let output = self.command().args(args).args(["--no-launch", "--json"]).stdin(Stdio::null()).output();
        let output = output.unwrap_or_else(|error| panic!("cannot run {BINARY}: {error}"));
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(serde_json::from_slice(&output.stdout).unwrap_or(Value::Null))
    }

    fn open(&self, url: &str, space: &str) -> String {
        let tab = self.human(&["tab", "open", url, "--space", space, "--no-background"])["tab"].as_str().unwrap_or_default().to_owned();
        wait_for("the page to load", PATIENCE, || {
            let listed = self.human(&["tabs", "list", "--space", space]);
            listed["tabs"].as_array().into_iter().flatten().any(|entry| entry["tab"] == json!(tab) && entry["url"] == json!(url))
        });
        tab
    }

    fn set(&self, key: &str, value: &str) {
        self.human(&["settings", "set", key, value]);
    }

    fn sync(&self) -> Value {
        self.human(&["backup", "sync"])["sync"].clone()
    }

    fn status(&self) -> Value {
        match self.agent(&["backup", "status"]) {
            Ok(value) => value["sync"].clone(),
            Err(error) => panic!("an agent cannot read the backup status: {error}"),
        }
    }

    fn file(&self, name: &str) -> Value {
        std::fs::read(self.data.path().join(name)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(Value::Null)
    }

    fn settings(&self) -> Value {
        self.human(&["settings", "get"])["value"].clone()
    }

    fn space(&self, name: &str) -> Value {
        let state = self.file("state.json");
        state["spaces"].as_array().into_iter().flatten().find(|space| space["name"] == json!(name)).cloned().unwrap_or(Value::Null)
    }

    fn shared_file(&self, folder: &Path) -> PathBuf {
        let id = self.file("device.json")["id"].as_str().unwrap_or_default().to_owned();
        folder.join("sync").join(format!("{id}.json"))
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn wait_for(what: &str, limit: Duration, test: impl Fn() -> bool) {
    let started = Instant::now();
    while !test() {
        assert!(started.elapsed() < limit, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn addresses(node: &Value, out: &mut Vec<String>) {
    for child in node.as_array().into_iter().flatten() {
        match child["type"].as_str() {
            Some("folder") => {
                out.push(format!("[{}]", child["name"].as_str().unwrap_or_default()));
                addresses(&child["children"], out);
            }
            _ => out.push(child["pinned_url"].as_str().unwrap_or_default().to_owned()),
        }
    }
}

fn pins(space: &Value) -> Vec<String> {
    let mut out = Vec::new();
    addresses(&space["pinned"], &mut out);
    out
}

fn contents(path: &Path) -> String {
    let bytes = orbweave_backup::sync::read(path, None, false).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn two_browsers_share_settings_and_layout_through_a_folder() {
    let _seat = Seat::take();
    let site = Fixture::start();
    let folder = TempDir::new("sync-folder");
    let folder = folder.path();
    let first = Machine::sharing("sync-first", folder);
    first.set("tabs.max_awake_tabs", "4");
    first.set("general.downloads_dir", "/tmp/PRIVATE-downloads");
    first.set("agents.show_activity", "false");
    first.human(&["space", "create", "Trips", "--color", "#2f9e8f"]);
    first.human(&["folder", "create", "Papers", "--space", "Trips"]);
    first.human(&["tab", "pin", &first.open(&site.url("/page/pinned"), "Trips")]);
    first.open(&site.url("/page/PRIVATE-today"), "Trips");
    first.human(&["favorite", "add", "--url", "https://favorite.example.com/"]);
    first.human(&["engine", "add", "docs", "Docs", "https://docs.example.com/?q=%s"]);
    first.human(&["engine", "remove", "pp"]);
    first.human(&["boost", "add", "Quiet", "--domain", "example.com", "--css", "aside { display: none }"]);
    first.human(&["shortcuts", "set", "mute", "Ctrl+Shift+Y"]);
    first.sync();
    let written = contents(&first.shared_file(folder));
    assert!(written.contains("Trips") && written.contains("/page/pinned"), "{written}");
    assert!(!written.contains("PRIVATE") && !written.contains("agents."), "{written}");

    let second = Machine::sharing("sync-second", folder);
    second.sync();
    wait_for("the second browser to save the layout", PATIENCE, || !second.space("Trips").is_null());
    let (ours, theirs) = (second.settings(), first.settings());
    assert_eq!(ours["tabs"]["max_awake_tabs"], json!(4));
    assert_eq!(ours["search_engines"], theirs["search_engines"]);
    assert_eq!(ours["general"]["shortcuts"], theirs["general"]["shortcuts"]);
    assert_eq!(ours["general"]["downloads_dir"], Value::Null);
    assert_eq!(ours["agents"]["show_activity"], json!(true));
    assert_eq!((&ours["boosts"][0]["name"], &ours["boosts"][0]["enabled"]), (&json!("Quiet"), &json!(false)));
    assert_eq!(theirs["boosts"][0]["enabled"], json!(true));
    let trips = second.space("Trips");
    assert_eq!(trips["theme"]["color"], json!("#2f9e8f"));
    assert_eq!(pins(&trips), pins(&first.space("Trips")));
    assert!(pins(&trips).contains(&"[Papers]".to_owned()) && pins(&trips).contains(&site.url("/page/pinned")));
    assert_eq!(trips["today"], json!([]));
    assert_eq!(second.file("state.json")["favorites"][0]["url"], json!("https://favorite.example.com/"));
    let status = second.status();
    assert_eq!(status["boostsOff"], json!(["Quiet"]));
    assert_eq!(status["devices"].as_array().map(Vec::len), Some(2), "{status}");
    assert!(status["lastSyncMs"].is_i64() && status["lastError"].is_null(), "{status}");

    second.set("tabs.max_awake_tabs", "7");
    second.human(&["space", "delete", "Trips"]);
    let file = second.shared_file(folder);
    wait_for("a change to be shared without asking", PATIENCE, || contents(&file).contains("\"value\":7"));
    second.sync();
    first.sync();
    wait_for("the delete to arrive", PATIENCE, || first.space("Trips").is_null());
    assert_eq!(first.settings()["tabs"]["max_awake_tabs"], json!(7));
    assert_eq!(first.settings()["boosts"][0]["enabled"], json!(true));
}

#[test]
fn a_browser_catches_up_at_start_and_skips_files_it_cannot_use() {
    let _seat = Seat::take();
    let folder = TempDir::new("sync-start");
    let folder = folder.path();
    let mut first = Machine::sharing("sync-start-first", folder);
    first.sync();
    wait_for("the settings to be saved", PATIENCE, || first.file("settings.json")["backup"]["sync_settings"] == json!(true));
    first.stop();
    let second = Machine::sharing("sync-start-second", folder);
    second.set("tabs.max_awake_tabs", "5");
    second.sync();
    let good = contents(&second.shared_file(folder));
    let mut newer: Document = serde_json::from_str(&good).unwrap();
    newer.format += 1;
    newer.device = "machine-newer".into();
    let bytes = serde_json::to_vec(&newer).unwrap();
    orbweave_backup::sync::write(&folder.join("sync/machine-newer.json"), bytes, None).unwrap();
    std::fs::write(folder.join("sync/machine-noise.json"), "{\"settings\":{\"tabs\":{\"max_awake_tabs\":1}}}").unwrap();
    let whole = std::fs::read(second.shared_file(folder)).unwrap();
    std::fs::write(folder.join("sync/machine-short.json"), &whole[..whole.len() / 2]).unwrap();

    first.start();
    wait_for("the check at start", PATIENCE, || first.settings()["tabs"]["max_awake_tabs"] == json!(5));
    let status = first.status();
    let problem = |id: &str| {
        let devices = status["devices"].as_array().into_iter().flatten();
        devices.filter(|device| device["id"] == json!(id)).find_map(|device| device["problem"].as_str()).unwrap_or_default().to_owned()
    };
    assert!(problem("machine-newer").contains("newer"), "{status}");
    assert!(problem("machine-noise").contains("damaged"), "{status}");
    assert!(problem("machine-short").contains("damaged"), "{status}");

    std::fs::write(second.shared_file(folder), &whole[..whole.len() - 7]).unwrap();
    first.sync();
    assert_eq!(first.settings()["tabs"]["max_awake_tabs"], json!(5));
}

#[test]
fn sync_says_what_is_missing_and_agents_cannot_pass_a_code() {
    let _seat = Seat::take();
    let folder = TempDir::new("sync-limits");
    let machine = Machine::launch("sync-limits-first");
    assert_eq!(machine.status()["on"], json!(false));
    assert!(machine.agent(&["backup", "sync"]).unwrap_err().contains("settings sync is off"));
    machine.set("backup.sync_settings", "true");
    let refused = machine.agent(&["backup", "sync"]).unwrap_err();
    assert!(refused.contains("choose a folder"), "{refused}");
    assert!(machine.status()["lastError"].as_str().unwrap_or_default().contains("choose a folder"));
    machine.human(&["backup", "target", "add", "folder", &folder.path().to_string_lossy(), "--id", "shared", "--default"]);
    let refused = machine.agent(&["backup", "sync", "--password", "abc"]).unwrap_err();
    assert!(refused.contains("agents cannot pass"), "{refused}");
    assert!(machine.agent(&["backup", "sync"]).is_err(), "an agent never makes the first key");
    assert!(!machine.shared_file(folder.path()).exists(), "nothing is written unencrypted while encryption is on");
    machine.set("backup.encrypt", "false");
    assert!(machine.agent(&["backup", "sync"]).is_ok());
    assert!(machine.shared_file(folder.path()).exists());
}

#[test]
fn a_crash_or_damaged_file_on_one_browser_deletes_nothing_on_the_others() {
    let _seat = Seat::take();
    let site = Fixture::start();
    let folder = TempDir::new("sync-crash");
    let folder = folder.path();
    let first = Machine::sharing("sync-crash-first", folder);
    first.human(&["space", "create", "Trips"]);
    first.human(&["tab", "pin", &first.open(&site.url("/page/one"), "Trips")]);
    first.sync();
    let mut second = Machine::sharing("sync-crash-second", folder);
    wait_for("the settings to be saved", PATIENCE, || second.file("settings.json")["backup"]["sync_settings"] == json!(true));
    second.sync();
    second.stop();
    first.human(&["tab", "pin", &first.open(&site.url("/page/two"), "Trips")]);
    first.sync();
    let both = [site.url("/page/one"), site.url("/page/two")];
    let has_both = |machine: &Machine| {
        let pins = pins(&machine.space("Trips"));
        pins.len() == 2 && both.iter().all(|url| pins.contains(url))
    };

    second.start();
    second.sync();
    second.stop();
    second.start();
    second.sync();
    first.sync();
    wait_for("both pins after a crash", PATIENCE, || has_both(&first) && has_both(&second));

    second.stop();
    let state = second.data.path().join("state.json");
    let whole = std::fs::read(&state).unwrap();
    std::fs::write(&state, &whole[..whole.len() / 2]).unwrap();
    let theirs = first.shared_file(folder);
    let copy = theirs.with_file_name(format!("{} (conflicted copy).json", theirs.file_stem().unwrap().to_string_lossy()));
    std::fs::copy(&theirs, copy).unwrap();
    second.start();
    second.sync();
    first.sync();
    wait_for("both pins after a damaged file", PATIENCE, || has_both(&first) && has_both(&second));
    let spaces = |machine: &Machine| machine.file("state.json")["spaces"].as_array().map_or(0, Vec::len);
    assert_eq!(spaces(&first), spaces(&second), "no Space is doubled");
}

#[test]
fn an_interval_backup_runs_by_itself_and_says_why_it_cannot() {
    let _seat = Seat::take();
    let folder = TempDir::new("auto-backup");
    let drive = folder.path().join("drive");
    let machine = Machine::launch("auto-backup-first");
    machine.human(&["backup", "target", "add", "folder", &drive.to_string_lossy(), "--id", "drive", "--default"]);
    machine.set("backup.encrypt", "false");
    machine.set("backup.include_sessions", "false");
    std::fs::rename(&drive, folder.path().join("unplugged")).unwrap();
    machine.set("backup.auto", "true");
    let status = || machine.human(&["backup", "status"]);
    wait_for("the failed backup to be told", PATIENCE, || status()["lastError"].is_string());
    let told = status();
    assert!(told["lastBackupMs"].is_null() && !drive.exists(), "{told}");

    let stick = folder.path().join("stick");
    let once = ["backup", "run", "--target", &format!("folder:{}", stick.display())];
    machine.human(&once);
    std::fs::rename(&stick, folder.path().join("pulled")).unwrap();
    assert!(machine.refused(&once).contains("connect the drive it is on") && !stick.exists());

    std::fs::rename(folder.path().join("unplugged"), &drive).unwrap();
    machine.human(&["backup", "run"]);
    let status = status();
    assert!(status["lastBackupMs"].is_i64() && status["lastError"].is_null(), "{status}");
}

#[test]
fn an_empty_machine_gets_everything_back_and_no_backup_holds_what_stays_private() {
    let _seat = Seat::take();
    let site = Fixture::start();
    let folder = TempDir::new("whole-backup");
    let add = ["backup", "target", "add", "folder", &folder.path().to_string_lossy(), "--id", "shared", "--default"];
    let first = Machine::launch("whole-first");
    first.human(&add);
    first.set("backup.encrypt", "false");
    first.set("backup.include_sessions", "false");
    first.set("tabs.max_awake_tabs", "4");
    first.human(&["space", "create", "Trips", "--color", "#2f9e8f"]);
    first.human(&["folder", "create", "Papers", "--space", "Trips"]);
    first.human(&["tab", "pin", &first.open(&site.url("/page/pinned"), "Trips")]);
    first.open(&site.url("/page/today"), "Trips");
    first.human(&["favorite", "add", "--url", "https://favorite.example.com/"]);
    first.human(&["space", "create", "KEEPHERE", "--ephemeral"]);
    first.open(&site.url("/page/KEEPHERE"), "KEEPHERE");
    let visits = |machine: &Machine| machine.human(&["history", "search", "page"])["entries"].as_array().map_or(0, Vec::len);
    wait_for("the history", PATIENCE, || visits(&first) == 2);
    let run = first.human(&["backup", "run"]);
    let name = run["name"].as_str().unwrap();
    let device = first.file("device.json")["id"].as_str().unwrap().to_owned();
    let bundle = folder.path().join("devices").join(&device).join("backups").join(name);
    let opened = folder.path().join("opened");
    let restored = orbweave_backup::restore::restore(&bundle, None, &opened).unwrap();
    let token = first.run_dir().read_token().unwrap().unwrap();
    let mut read = 0;
    for entry in std::fs::read_dir(&restored.dir).unwrap().flatten().filter(|entry| entry.path().is_file()) {
        let bytes = std::fs::read(entry.path()).unwrap();
        for secret in ["KEEPHERE", token.as_str()] {
            assert!(!bytes.windows(secret.len()).any(|part| part == secret.as_bytes()), "{secret} is in {:?}", entry.path());
        }
        read += 1;
    }
    assert!(read >= 3, "the settings, the state and the history were searched");

    let second = Machine::launch("whole-second");
    second.human(&add);
    second.human(&["backup", "restore", name, "--password", PASSPHRASE]);
    wait_for("the restored Space to be saved", PATIENCE, || !second.space("Trips").is_null());
    let (ours, theirs) = (second.space("Trips"), first.space("Trips"));
    assert_eq!(pins(&ours), pins(&theirs));
    assert_eq!((&ours["theme"], ours["today"].as_array().map(Vec::len)), (&theirs["theme"], theirs["today"].as_array().map(Vec::len)));
    assert_eq!(second.file("state.json")["favorites"][0]["url"], json!("https://favorite.example.com/"));
    assert_eq!(second.settings()["tabs"]["max_awake_tabs"], json!(4));
    assert_eq!(visits(&second), 2);
}

fn github_env(world: &World) -> Vec<(&'static str, OsString)> {
    let cargo = option_env!("CARGO").unwrap_or("cargo");
    let target = Path::new(BINARY).ancestors().nth(2).unwrap();
    let built = Command::new(cargo)
        .args(["build", "--quiet", "--package", "orbweave-backup", "--bin", "gh-stand-in", "--target-dir"])
        .arg(target)
        .status();
    assert!(built.is_ok_and(|status| status.success()), "the stand-in for gh was not built");
    let program = target.join("debug").join(format!("gh-stand-in{}", std::env::consts::EXE_SUFFIX));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = [world.install(&program)].into_iter().chain(std::env::split_paths(&path));
    vec![("PATH", std::env::join_paths(dirs).unwrap()), ("STAND_IN_WORLD", world.root.clone().into())]
}

#[test]
fn a_new_machine_restores_from_github_and_failures_change_nothing() {
    let _seat = Seat::take();
    const REPO: &str = "ada/orbweave-backup";
    let world = World::new("browser");
    let env = github_env(&world);
    let first = Machine::launch_with("github-first", env.clone());
    world.empty_repo("ada/open", "public");
    let public = first.refused(&["backup", "target", "add", "github", "--repo", "ada/open"]);
    assert!(public.contains("refusing") && public.contains("make it private"), "{public}");
    let added = first.human(&["backup", "target", "add", "github", "--default"]);
    assert_eq!(added["target"], json!(format!("github:{REPO}")));
    assert_eq!(world.repo(REPO)["visibility"], json!("private"));
    first.human(&["space", "create", "Trips"]);
    let run = first.human(&["backup", "run", "--password", PASSPHRASE]);
    let name = run["name"].as_str().unwrap().to_owned();
    assert_eq!((&run["sealed"], &run["key"]), (&json!(true), &json!("password")));

    first.set("backup.sync_settings", "true");
    first.agent(&["backup", "sync"]).unwrap_err();
    assert_eq!(world.assets(REPO).len(), 1, "settings are never shared on GitHub without a key");

    let second = Machine::launch_with("github-second", env);
    second.human(&["backup", "target", "add", "github", "--default"]);
    let latest = second.refused(&["backup", "restore", "latest", "--password", PASSPHRASE]);
    assert!(latest.contains("no backups from this device"), "{latest}");
    let restore = ["backup", "restore", &name, "--password", PASSPHRASE];
    wait_for("the state to be saved", PATIENCE, || !second.file("state.json").is_null());
    let before = (second.human(&["spaces", "list"]), second.settings());
    let wrong = second.refused(&["backup", "restore", &name, "--password", "wrong"]);
    assert!(wrong.contains("recovery code is wrong") && wrong.contains("machine that made it"), "{wrong}");
    let fault = |rest: Value| {
        let mut fault = json!({ "method": "GET", "path": "/releases", "times": 99, "mode": "status", "message": TOKEN });
        rest.as_object().unwrap().iter().for_each(|(key, value)| fault[key] = value.clone());
        world.faults(json!([fault]));
    };
    for (rest, part) in [
        (json!({ "status": 401 }), "gh auth login"),
        (json!({ "status": 403 }), "may not change"),
        (json!({ "status": 404 }), "gh auth status"),
        (json!({ "status": 429, "headers": [["Retry-After", "1800"]] }), "try again in 30 minutes"),
    ] {
        fault(rest);
        let refused = second.refused(&restore);
        assert!(refused.contains(part), "{refused}");
    }
    world.faults(json!([]));
    let (_, stored) = world.assets(REPO).remove(0);
    let good = std::fs::read(&stored).unwrap();
    let mut bad = good.clone();
    let last = bad.len() - 40;
    bad[last] ^= 1;
    std::fs::write(&stored, bad).unwrap();
    world.change_repo(REPO, |repo| repo["releases"][0]["assets"][0]["digest"] = Value::Null);
    let tampered = second.refused(&restore);
    assert!(tampered.contains("restore another backup"), "{tampered}");
    std::fs::write(&stored, good).unwrap();
    assert_eq!((second.human(&["spaces", "list"]), second.settings()), before);

    let restored = second.human(&restore);
    assert_eq!(restored["scope"], json!("whole"));
    wait_for("the restored Space to be saved", PATIENCE, || !second.space("Trips").is_null());
    for machine in [&first, &second] {
        let left = std::fs::read_dir(machine.data.path().join("staging")).into_iter().flatten().count();
        assert_eq!(left, 0, "downloads and staging folders are cleaned up");
    }
}
