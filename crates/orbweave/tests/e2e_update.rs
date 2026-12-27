#![cfg(target_os = "linux")]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::RunDir;
use orbweave_update::apply::preflight::starts;
use orbweave_update::apply::{self, Ledger, Transaction};
use orbweave_update::manifest::Kind;
use orbweave_update::time::Timestamp;
use serde_json::Value;
use support::TempDir;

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
        let marker = root.join("old-build-started");
        std::fs::write(&previous, format!("#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}'\n", marker.display())).expect("the old build");
        std::fs::set_permissions(&previous, std::fs::Permissions::from_mode(0o755)).expect("executable");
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

    fn marker(&self) -> PathBuf {
        self.dir.path().join("old-build-started")
    }

    fn command(&self) -> Command {
        let template = support::command(&self.data());
        let built = template.get_envs().map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned))).collect::<Vec<_>>();
        let mut command = Command::new(&self.ledger.installed);
        for (key, value) in built {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        command.env_remove("ORBWEAVE_WATCH_PID").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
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

fn wait_for(path: &Path) -> String {
    let started = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(started.elapsed() < WAIT, "{} never appeared", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_new_version_that_crashes_at_start_gives_way_to_the_old_one_by_itself() {
    let updated = Updated::new();
    let mut child = updated.command().args(["--hidden"]).spawn().expect("the new build starts");
    let first = updated.running_after(None);
    assert_eq!(updated.launches(), Some(1));
    let handed = updated.command().args(["--hidden", "about:blank"]).status().expect("a second launch");
    assert!(handed.success());
    assert_eq!(updated.launches(), Some(1), "opening an address in a running browser is not a new start");
    kill(first);
    child.wait().expect("the first process ended");
    let second = updated.running_after(Some(first));
    assert_eq!(updated.launches(), Some(2));
    kill(second);
    assert_eq!(wait_for(&updated.marker()).trim(), "--update-rolled-back --hidden");
    assert_eq!(updated.launches(), None);
    assert_eq!(apply::failed_builds(&updated.ledger, 1), [0]);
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
    updated.running_after(None);
    updated.window_is_ready();
    let quit = support::person(updated.command().args(["app", "quit"]));
    assert!(quit.ok(), "{} {}", quit.stdout, quit.stderr);
    child.wait().expect("the browser closed");
    assert_eq!(updated.launches(), None);
    assert!(apply::failed_builds(&updated.ledger, 1).is_empty());
    std::thread::sleep(Duration::from_secs(1));
    assert!(!updated.marker().exists());
}
