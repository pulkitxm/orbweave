mod support;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use orbweave_core::sync::Document;
use orbweave_net::endpoint::RunDir;
use serde_json::{Value, json};
use support::{BINARY, Fixture, READY_WAIT, TempDir, person};

const QUIET_ENV: [(&str, &str); 3] = [
    ("ORBWEAVE_SCHEDULER", "off"),
    ("ORBWEAVE_UPDATE_BASE", "https://127.0.0.1:9/"),
    ("ORBWEAVE_KEYCHAIN_SERVICE", "orbweave.backup.e2e-never-created"),
];
const PATIENCE: Duration = Duration::from_secs(40);

struct Machine {
    child: Option<Child>,
    data: TempDir,
}

impl Machine {
    fn launch(name: &str) -> Machine {
        let mut machine = Machine { child: None, data: TempDir::new(name) };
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
        command.envs(QUIET_ENV);
        command
    }

    fn start(&mut self) {
        let child = self.command().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn();
        self.child = Some(child.unwrap_or_else(|error| panic!("cannot start {BINARY}: {error}")));
        let run = self.run_dir();
        wait_for("the browser to start", READY_WAIT, || run.live_endpoint().ok().flatten().is_some());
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
