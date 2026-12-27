#![cfg(target_os = "linux")]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::RunDir;
use orbweave_update::apply::preflight::starts;
use orbweave_update::apply::watch::WINDOW_LIMIT;
use orbweave_update::apply::{self, Ledger, Transaction};
use orbweave_update::manifest::Kind;
use orbweave_update::state::{Persisted, Staged, Store};
use orbweave_update::time::Timestamp;
use serde_json::Value;
use support::TempDir;

const PROVED: Duration = Duration::from_secs(5);
const WAIT: Duration = Duration::from_secs(60);

struct Updated {
    dir: TempDir,
    ledger: Ledger,
}

impl Updated {
    fn new() -> Updated {
        let dir = TempDir::new("update");
        let root = std::fs::canonicalize(dir.path()).expect("the test folder");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).expect("the install folder");
        let installed = bin.join("orbweave");
        assert!(Command::new("cp").arg(support::BINARY).arg(&installed).status().expect("cp").success(), "the new build");
        let previous = bin.join(".orbweave.previous");
        assert!(Command::new("cp").arg(support::BINARY).arg(&previous).status().expect("cp").success(), "the old build");
        let ledger = Ledger::new(&installed);
        let transaction = Transaction {
            from_build: 1,
            from_version: "0.0.1".into(),
            to_build: 0,
            to_version: "0.0.2".into(),
            layout: Kind::Bin,
            installed_path: installed,
            staging_path: bin.join(".orbweave.new"),
            previous_path: previous,
            started_at: Timestamp(0),
            launches: 0,
            running: Default::default(),
            healthy: false,
            asked: false,
        };
        apply::write_transaction(&ledger, &transaction).expect("the transaction");
        Updated { dir, ledger }
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn previous(&self) -> PathBuf {
        self.ledger.installed.with_file_name(".orbweave.previous")
    }

    fn command(&self) -> Command {
        let mut command = in_a_window(&self.ledger.installed, &self.data());
        command.env("ORBWEAVE_HIDDEN", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    fn running_after(&self, before: Option<u32>) -> u32 {
        let dir = RunDir::new(self.data().join("run"));
        let started = Instant::now();
        loop {
            if let Ok(Some(endpoint)) = dir.live_endpoint()
                && Some(endpoint.pid) != before
            {
                return endpoint.pid;
            }
            assert!(started.elapsed() < WAIT, "no browser came up after {before:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn window_is_ready(&self) {
        let started = Instant::now();
        loop {
            let told = self.command().args(["notify", "ready", "--json"]).stdout(Stdio::piped()).output().expect("the cli");
            let told: Value = serde_json::from_slice(&told.stdout).unwrap_or_default();
            if told["delivered"].as_u64().is_some_and(|windows| windows > 0) {
                return;
            }
            assert!(started.elapsed() < WAIT, "no window became ready: {told}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn launches(&self) -> Option<u32> {
        apply::read_transaction(&self.ledger).map(|transaction| transaction.launches)
    }
}

fn kill(pid: u32) {
    assert!(Command::new("/bin/kill").args(["-9", &pid.to_string()]).status().expect("kill").success());
}

fn in_a_window(program: &Path, data: &Path) -> Command {
    let template = support::command(data);
    let mut command = Command::new(program);
    for (key, value) in template.get_envs() {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    command.env_remove("ORBWEAVE_WATCH_PID").env_remove("ORBWEAVE_HIDDEN");
    command
}

fn processes_of(program: &Path) -> Vec<u32> {
    let entries = std::fs::read_dir("/proc").expect("the process list").filter_map(Result::ok);
    let pids = entries.filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
    pids.filter(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe == program)).collect()
}

struct Waiting {
    dir: TempDir,
    ledger: Ledger,
}

impl Waiting {
    fn new(behaviour: &str) -> Waiting {
        let dir = TempDir::new("waiting");
        let root = std::fs::canonicalize(dir.path()).expect("the test folder");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).expect("the install folder");
        let installed = bin.join("orbweave");
        assert!(Command::new("cp").arg(support::BINARY).arg(&installed).status().expect("cp").success(), "the old build");
        std::fs::write(bin.join("install.json"), r#"{"schema":1,"source":"direct","layout":"bin","channel":"stable"}"#)
            .expect("the receipt");
        let new = bin.join(".orbweave.new");
        let starts = root.join("starts");
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in --version | --update-try) exit 0 ;; esac\nprintf '%s\\n' \"$*\" >> '{}'\n{behaviour}\n",
            starts.display()
        );
        std::fs::write(&new, &script).expect("the new build");
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).expect("executable");
        let store = Store::new(root.join("data").join("update"));
        std::fs::create_dir_all(&store.dir).expect("the update folder");
        let staged = Staged {
            build: 5,
            version: "9.9.9".into(),
            kind: Kind::Bin,
            path: new,
            ready_since: Timestamp(0),
            sha256: orbweave_sys::hash::hex(&orbweave_sys::sha256(script.as_bytes())),
            signer: None,
            at_start: false,
        };
        store.save(&Persisted { staged: Some(staged), ..Persisted::default() }).expect("the waiting update");
        Waiting { dir, ledger: Ledger::new(installed) }
    }

    fn command(&self) -> Command {
        let mut command = in_a_window(&self.ledger.installed, &self.dir.path().join("data"));
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    fn the_old_one_comes_back(self, starts: &[&str]) {
        let mut child = self.command().arg("http://127.0.0.1:9/").spawn().expect("the old build starts");
        assert!(child.wait().expect("the first process ends").success());
        self.the_old_one_runs(None, starts, "127.0.0.1:9");
    }

    fn running_after(&self, before: Option<u32>) -> u32 {
        let dir = RunDir::new(self.dir.path().join("data").join("run"));
        let started = Instant::now();
        loop {
            match dir.live_endpoint() {
                Ok(Some(endpoint)) if Some(endpoint.pid) != before => return endpoint.pid,
                _ => {}
            }
            assert!(started.elapsed() < WINDOW_LIMIT + WAIT, "the old version did not come back");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn shows(&self, page: &str) {
        let started = Instant::now();
        loop {
            let tabs = support::person(self.command().args(["tabs", "list"]));
            if tabs.stdout.contains(page) {
                return;
            }
            assert!(started.elapsed() < WAIT, "{page} is not open: {} {}", tabs.stdout, tabs.stderr);
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn the_old_one_runs(self, before: Option<u32>, starts: &[&str], page: &str) {
        let running = self.running_after(before);
        assert_eq!(
            std::fs::read_to_string(self.dir.path().join("starts")).expect("the new build was started").lines().collect::<Vec<_>>(),
            starts
        );
        assert_eq!(std::fs::read_link(format!("/proc/{running}/exe")).expect("the running program"), self.ledger.installed);
        assert!(std::fs::read(&self.ledger.installed).expect("the installed program").starts_with(b"\x7fELF"));
        assert_eq!(apply::read_transaction(&self.ledger), None);
        assert_eq!(apply::failed_builds(&self.ledger, 0), [5]);
        let status = support::person(self.command().args(["update", "status"]));
        assert!(status.stdout.contains("went back to"), "{} {}", status.stdout, status.stderr);
        self.shows(page);
        let quit = support::person(self.command().args(["app", "quit"]));
        assert!(quit.ok(), "{} {}", quit.stdout, quit.stderr);
    }
}

const TWICE: [&str; 2] = ["--update-watched http://127.0.0.1:9/"; 2];

#[test]
fn a_new_version_that_exits_at_once_gives_way_to_the_old_one() {
    Waiting::new("exit 1").the_old_one_comes_back(&TWICE);
}

#[test]
fn relaunching_into_a_new_version_that_exits_at_once_brings_the_old_one_back_with_its_tabs() {
    let waiting = Waiting::new("exit 1");
    let store = Store::new(waiting.dir.path().join("data").join("update"));
    let mut state = store.load();
    state.settings.automatic = false;
    store.save(&state).expect("the settings");
    let fixture = support::Fixture::start();
    let page = fixture.url("/");
    let mut old = waiting.command().arg(&page).spawn().expect("the old build starts");
    let before = waiting.running_after(None);
    assert_eq!(before, old.id(), "automatic updates are off, so nothing is installed at the start");
    waiting.shows(&page);
    let applied = support::person(waiting.command().args(["update", "apply"]));
    assert!(applied.ok(), "{} {}", applied.stdout, applied.stderr);
    assert!(old.wait().expect("the old build makes room").success());
    waiting.the_old_one_runs(Some(before), &["--update-watched"; 2], &page);
}

#[test]
fn a_new_version_that_is_killed_at_once_gives_way_to_the_old_one() {
    Waiting::new("kill -9 $$").the_old_one_comes_back(&TWICE);
}

#[test]
fn a_new_version_that_hangs_without_a_window_gives_way_to_the_old_one() {
    Waiting::new("exec sleep 600").the_old_one_comes_back(&TWICE[..1]);
}

#[test]
fn a_new_version_that_starts_well_is_kept_and_nothing_goes_on_watching_it() {
    let updated = Updated::new();
    let mut child = updated.command().env_remove("ORBWEAVE_HIDDEN").spawn().expect("the new build starts");
    let browser = updated.running_after(None);
    assert!(child.wait().expect("the first process handed over").success());
    assert_eq!(updated.launches(), Some(1));
    let started = Instant::now();
    while updated.launches().is_some() {
        assert!(started.elapsed() < WAIT + WAIT, "the new version was never accepted");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(updated.running_after(None), browser);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(processes_of(&updated.previous()), Vec::<u32>::new(), "the old version has stopped watching");
    assert!(apply::failed_builds(&updated.ledger, 1).is_empty());
    let quit = support::person(updated.command().args(["app", "quit"]));
    assert!(quit.ok(), "{} {}", quit.stdout, quit.stderr);
}

#[test]
fn a_new_version_that_crashes_after_its_window_gives_way_to_the_old_one_by_itself() {
    let updated = Updated::new();
    let mut child = updated.command().args(["--hidden"]).spawn().expect("the new build starts");
    let first = updated.running_after(None);
    child.wait().expect("the first process handed over");
    assert_eq!(updated.launches(), Some(1));
    let handed = updated.command().args(["--hidden", "about:blank"]).status().expect("a second launch");
    assert!(handed.success());
    assert_eq!(updated.launches(), Some(1), "opening an address in a running browser is not a new start");
    kill(first);
    let second = updated.running_after(Some(first));
    assert_eq!(updated.launches(), Some(2));
    kill(second);
    let old = updated.running_after(Some(second));
    assert_eq!(updated.launches(), None);
    assert_eq!(apply::failed_builds(&updated.ledger, 1), [0]);
    kill(old);
}

#[test]
fn a_headless_launch_stays_in_the_foreground_while_the_new_version_runs() {
    let updated = Updated::new();
    let mut child = updated.command().args(["serve", "--headless"]).spawn().expect("the new build starts");
    let browser = updated.running_after(None);
    assert_ne!(browser, child.id());
    std::thread::sleep(PROVED);
    assert!(child.try_wait().expect("the first process").is_none(), "the process the person started has ended");
    let quit = support::person(updated.command().args(["app", "quit"]));
    assert!(quit.ok(), "{} {}", quit.stdout, quit.stderr);
    assert!(child.wait().expect("the first process ends with the browser").success());
    assert!(apply::failed_builds(&updated.ledger, 1).is_empty());
}

#[test]
fn this_build_passes_the_try_out_of_the_version_before_it() {
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
    let build = Path::new(support::BINARY);
    assert_eq!(starts(Kind::Bin, build, &[]), Ok(()));
    assert_eq!(starts(Kind::Bin, build, &words(&["--hidden", "--headless"])), Ok(()));
    assert_eq!(starts(Kind::Bin, build, &words(&["--no-such-flag"])).unwrap_err().code, "wont_start");
}

#[test]
fn quitting_normally_right_after_an_update_accepts_the_new_version() {
    let updated = Updated::new();
    let mut child = updated.command().spawn().expect("the new build starts");
    let browser = updated.running_after(None);
    child.wait().expect("the first process handed over");
    updated.window_is_ready();
    let quit = support::person(updated.command().args(["app", "quit"]));
    assert!(quit.ok(), "{} {}", quit.stdout, quit.stderr);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(updated.launches(), None);
    assert!(apply::failed_builds(&updated.ledger, 1).is_empty());
    assert!(!orbweave_sys::process::alive(browser), "nothing was started again");
    assert_eq!(processes_of(&updated.ledger.installed), Vec::<u32>::new());
}
