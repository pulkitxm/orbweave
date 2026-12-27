#[path = "stand_in/world.rs"]
mod world;

use orbweave_backup::contents::BackupInput;
use orbweave_backup::retention::bundle_file_name;
use orbweave_backup::targets::github::{CommandOutput, FILE_LIMIT, GitHub, Runner, SystemRunner};
use orbweave_backup::targets::{Destination, shared_name};
use orbweave_backup::{BackupOptions, Error, restore_latest, restore_named, run_backup, sync};
use orbweave_core::sync::{Document, FORMAT, Replica, rebuild_settings};
use orbweave_core::{Settings, State};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use world::{TOKEN, World};

const REPO: &str = "ada/orbweave-backup";
const LAPTOP: &str = "laptop-0001";
const DESKTOP: &str = "desktop-0001";
const PASSPHRASE: &str = "a long synthetic passphrase";
const RELEASES: &str = "/releases";
const ASSETS: &str = "/assets?name=";

struct Gh<'a> {
    system: SystemRunner,
    pauses: &'a RefCell<Vec<Duration>>,
}

impl Runner for Gh<'_> {
    fn run(&self, args: &[String], output: Option<&Path>, bytes: u64) -> io::Result<CommandOutput> {
        assert!(!args.iter().any(|arg| arg.contains(PASSPHRASE) || arg.contains(TOKEN)), "{args:?}");
        self.system.run(args, output, bytes)
    }

    fn pause(&self, time: Duration) {
        self.pauses.borrow_mut().push(time);
    }
}

struct Lab {
    world: World,
    system: SystemRunner,
    pauses: RefCell<Vec<Duration>>,
}

fn stand_in(world: &World) -> SystemRunner {
    let mut system = SystemRunner { program: env!("CARGO_BIN_EXE_gh-stand-in").into(), ..SystemRunner::default() };
    system.env.push(("STAND_IN_WORLD".into(), world.root.clone().into()));
    system
}

impl Lab {
    fn new(label: &str) -> Lab {
        let world = World::new(label);
        let system = stand_in(&world);
        Lab { world, system, pauses: RefCell::default() }
    }

    fn with(repo: &str, visibility: &str) -> Lab {
        let lab = Lab::new(visibility);
        lab.world.empty_repo(repo, visibility);
        lab
    }

    fn github(&self, device: &str) -> GitHub<Gh<'_>> {
        GitHub::new(REPO, device, Gh { system: self.system.clone(), pauses: &self.pauses }).unwrap()
    }

    fn fault(&self, method: &str, path: &str, rest: Value) {
        let mut fault = json!({ "method": method, "path": path, "times": 1, "mode": "status" });
        for (key, value) in rest.as_object().unwrap() {
            fault[key] = value.clone();
        }
        self.world.faults(json!([fault]));
    }

    fn bundle(&self, hour: i64, content: &[u8]) -> (String, PathBuf) {
        let name = bundle_file_name(1_798_118_130_042 + hour * 3_600_000);
        let path = self.world.root.join(&name);
        std::fs::write(&path, content).unwrap();
        (name, path)
    }

    fn back_up(&self, device: &str) -> Result<String, Error> {
        let options = BackupOptions { password: Some(PASSPHRASE.into()), compress: true };
        run_backup(&input(), &self.github(device), &options, 3).map(|report| report.name)
    }

    fn share(&self, device: &str, text: &str) -> Result<(), Error> {
        let dir = self.world.root.join("own");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(shared_name(device));
        std::fs::write(&file, text).unwrap();
        self.github(device).write_shared(device, &file)
    }

    fn shared(&self) -> Vec<(String, String)> {
        let dir = self.world.root.join(format!("in-{:x}", orbweave_sys::random_u64()));
        let files = self.github("reader-0001").read_shared(&dir).unwrap();
        files.into_iter().map(|(id, file)| (id, std::fs::read_to_string(file.unwrap()).unwrap())).collect()
    }
}

fn input() -> BackupInput {
    let mut state = State::default();
    state.spaces[0].name = "Synthetic Space".into();
    BackupInput { settings: Some(Settings::default()), state: Some(state), ..BackupInput::default() }
}

fn says(error: &Error, parts: &[&str]) {
    let text = error.to_string();
    for part in parts {
        assert!(text.contains(part), "{part:?} is missing in: {text}");
    }
    for secret in [TOKEN, PASSPHRASE, "Synthetic Space", "\n", "HTTP/2"] {
        assert!(!text.contains(secret), "{secret:?} is in: {text}");
    }
}

fn pair(device: &str, text: &str) -> (String, String) {
    (device.to_owned(), text.to_owned())
}

#[test]
fn the_first_run_makes_a_private_repository_and_a_new_machine_restores_from_it() {
    let lab = Lab::new("first");
    let github = lab.github(LAPTOP);
    assert_eq!(github.login().unwrap(), "ada");
    assert!(!github.ensure_private().unwrap());
    assert!(github.ensure_repo().unwrap());
    assert!(!github.ensure_repo().unwrap());
    assert_eq!(lab.world.repo(REPO)["visibility"], "private");
    let name = lab.back_up(LAPTOP).unwrap();
    assert_eq!(lab.world.tags(REPO), [name.trim_end_matches(".owbk")]);
    let (_, stored) = lab.world.assets(REPO).remove(0);
    let stored = std::fs::read(stored).unwrap();
    assert!(!stored.windows(9).any(|part| part == b"Synthetic"));

    let staging = lab.world.root.join("staging");
    let new = lab.github(DESKTOP);
    assert!(new.list().unwrap().is_empty(), "a new machine has no backups of its own");
    let all = new.list_all().unwrap();
    assert_eq!((all[0].0.as_str(), all[0].1.name.as_str(), all[0].1.size), (LAPTOP, name.as_str(), Some(stored.len() as u64)));
    says(&restore_latest(&new, Some(PASSPHRASE), &staging).unwrap_err(), &["no backups"]);
    let wrong = restore_named(&new, &name, Some("not it"), &staging).unwrap_err();
    says(&wrong, &["wrong password"]);
    assert!(matches!(restore_named(&new, &name, None, &staging), Err(Error::PasswordRequired)));
    assert!(!staging.exists());
    let restored = restore_named(&new, &name, Some(PASSPHRASE), &staging).unwrap();
    assert_eq!(restored.state.unwrap().spaces[0].name, "Synthetic Space");
}

#[test]
fn repositories_that_are_not_private_or_moved_are_refused_before_anything_is_sent() {
    for visibility in ["public", "internal"] {
        let lab = Lab::with(REPO, visibility);
        for error in
            [lab.back_up(LAPTOP).unwrap_err(), lab.share(LAPTOP, "x").unwrap_err(), lab.github(LAPTOP).ensure_private().unwrap_err()]
        {
            says(&error, &["refusing", visibility, "make it private"]);
        }
        assert!(lab.world.requests().iter().all(|line| line.starts_with("GET")));
    }
    let lab = Lab::with(REPO, "private");
    lab.world.empty_repo("bob/other", "private");
    lab.world.change_repo(REPO, |repo| repo["moved_to"] = json!("bob/other"));
    says(&lab.back_up(LAPTOP).unwrap_err(), &["has moved", "target add github"]);
    assert!(lab.world.assets("bob/other").is_empty());
}

#[test]
fn an_empty_repository_gets_its_first_commit() {
    let lab = Lab::with(REPO, "private");
    let name = lab.back_up(LAPTOP).unwrap();
    assert_eq!(lab.world.git(REPO, &["show", "main:README.md"]), "Backups");
    assert_eq!(lab.github(LAPTOP).list().unwrap()[0].name, name);
    let lab = Lab::with(REPO, "private");
    lab.share(LAPTOP, "one").unwrap();
    assert_eq!(lab.shared(), [pair(LAPTOP, "one")]);
}

#[test]
fn backups_and_settings_survive_a_rewritten_history() {
    let lab = Lab::new("rewritten");
    let name = lab.back_up(LAPTOP).unwrap();
    lab.share(LAPTOP, "one").unwrap();
    let tree = lab.world.git(REPO, &["rev-parse", "main^{tree}"]);
    let commit = lab.world.git(REPO, &["commit-tree", &tree, "-m", "Rewritten"]);
    lab.world.git(REPO, &["update-ref", "refs/heads/main", &commit]);
    for tag in lab.world.tags(REPO) {
        lab.world.git(REPO, &["tag", "-d", &tag]);
    }
    assert!(restore_named(&lab.github(DESKTOP), &name, Some(PASSPHRASE), &lab.world.root.join("staging")).is_ok());
    lab.share(DESKTOP, "two").unwrap();
    lab.share(LAPTOP, "three").unwrap();
    assert_eq!(lab.shared(), [pair(DESKTOP, "two"), pair(LAPTOP, "three")]);
    lab.back_up(LAPTOP).unwrap();
    assert_eq!(lab.github(LAPTOP).list().unwrap().len(), 2);
}

#[test]
fn machines_that_write_at_the_same_time_lose_nothing() {
    let world = World::new("race");
    std::thread::scope(|scope| {
        for machine in 0..4 {
            let world = &world;
            scope.spawn(move || {
                let lab_pauses = RefCell::default();
                let device = format!("machine-{machine}");
                let github = GitHub::new(REPO, &device, Gh { system: stand_in(world), pauses: &lab_pauses }).unwrap();
                let dir = world.root.join(&device);
                std::fs::create_dir_all(&dir).unwrap();
                for turn in 0..4 {
                    let file = dir.join(shared_name(&device));
                    std::fs::write(&file, format!("{device} turn {turn}")).unwrap();
                    github.write_shared(&device, &file).unwrap();
                    let seen = github.read_shared(&dir.join("in")).unwrap();
                    assert!(seen.iter().any(|(id, _)| *id == device), "a machine always finds its own file");
                }
                let bundle = dir.join(bundle_file_name(1_798_118_130_042 + machine));
                std::fs::write(&bundle, &device).unwrap();
                github.upload(&bundle).unwrap();
            });
        }
    });
    let lab = Lab { system: stand_in(&world), world, pauses: RefCell::default() };
    let expected: Vec<_> = (0..4).map(|n| pair(&format!("machine-{n}"), &format!("machine-{n} turn 3"))).collect();
    assert_eq!(lab.shared(), expected);
    assert_eq!(lab.github(LAPTOP).list_all().unwrap().len(), 4);
    let syncs = lab.world.repo(REPO)["releases"].as_array().unwrap().iter().filter(|release| release["tag_name"] == "sync").count();
    assert_eq!((syncs, lab.world.assets(REPO).len()), (1, 8), "old files are cleaned up");
}

#[test]
fn changes_made_on_two_machines_at_once_both_arrive_on_both() {
    let world = World::new("merge");
    let start = std::sync::Barrier::new(2);
    let round = |device: &str, settings: &mut Settings, state: &State, replica: &mut Replica| {
        let pauses = RefCell::default();
        let github = GitHub::new(REPO, device, Gh { system: stand_in(&world), pauses: &pauses }).unwrap();
        let dir = world.root.join(format!("{device}-{:x}", orbweave_sys::random_u64()));
        let now = orbweave_sys::now_ms();
        replica.observe(settings, state, now, device);
        start.wait();
        let files = github.read_shared(&dir).unwrap();
        let others: Vec<_> = files
            .into_iter()
            .filter(|(id, _)| id != device)
            .map(|(id, file)| {
                Document::decode(&sync::read(&file.unwrap(), Some(PASSPHRASE), true).unwrap(), &id, now).unwrap().into_shared()
            })
            .collect();
        replica.absorb(settings, state, &others, now, device);
        *settings = rebuild_settings(settings, &replica.spaces, &replica.entries).unwrap().0;
        replica.observe(settings, state, now, device);
        let document = Document {
            format: FORMAT,
            device: device.into(),
            os: "linux".into(),
            written_ms: now,
            entries: replica.entries.clone(),
            heard: replica.heard.clone(),
        };
        let file = dir.join(shared_name(device));
        sync::write(&file, document.encode().unwrap(), Some(PASSPHRASE.into())).unwrap();
        start.wait();
        github.write_shared(device, &file).unwrap();
        start.wait();
    };
    let ends = std::thread::scope(|scope| {
        let machines = [(LAPTOP, 4, 21), (DESKTOP, 7, 22)].map(|(device, first, second)| {
            let round = &round;
            scope.spawn(move || {
                let (mut settings, mut replica) = (Settings::default(), Replica::default());
                let state = State::default();
                round(device, &mut settings, &state, &mut replica);
                match device {
                    LAPTOP => settings.tabs.max_awake_tabs = first,
                    _ => settings.tabs.archive_after_hours = second,
                }
                round(device, &mut settings, &state, &mut replica);
                round(device, &mut settings, &state, &mut replica);
                (settings.tabs.max_awake_tabs, settings.tabs.archive_after_hours)
            })
        });
        machines.map(|machine| machine.join().unwrap())
    });
    assert_eq!(ends, [(4, 22), (4, 22)]);
}

#[test]
fn a_backup_taken_at_the_same_moment_is_never_replaced() {
    let lab = Lab::new("same-moment");
    let (name, path) = lab.bundle(0, b"laptop");
    lab.github(LAPTOP).upload(&path).unwrap();
    lab.github(LAPTOP).upload(&path).unwrap();
    std::fs::write(&path, b"desktop").unwrap();
    says(&lab.github(DESKTOP).upload(&path).unwrap_err(), &["another machine", "back up again"]);
    let into = lab.world.root.join("into");
    assert_eq!(std::fs::read(lab.github(DESKTOP).download(&name, &into).unwrap()).unwrap(), b"laptop");
    assert_eq!(lab.world.assets(REPO).len(), 1);
}

#[test]
fn a_dropped_connection_at_any_step_leaves_the_old_settings_or_the_new_ones() {
    let lab = Lab::new("drop-any");
    lab.share(LAPTOP, "0").unwrap();
    lab.share(DESKTOP, "steady").unwrap();
    let mut before = "0".to_owned();
    for (turn, (method, path)) in
        [("GET", "/orbweave-backup"), ("GET", RELEASES), ("POST", ASSETS), ("DELETE", "/assets/")].iter().enumerate()
    {
        for mode in ["drop", "drop-after", "cut", "status"] {
            for times in [1, 99] {
                let text = format!("{turn} {mode} {times}");
                lab.fault(method, path, json!({ "mode": mode, "times": times, "status": 502, "message": "Bad Gateway" }));
                let sent = lab.share(LAPTOP, &text);
                lab.world.faults(json!([]));
                assert!(times == 99 || sent.is_ok(), "{method} {path} {mode}: {sent:?}");
                let now = lab.shared();
                assert_eq!((now.len(), &now[0]), (2, &pair(DESKTOP, "steady")));
                assert!(now[1].1 == text || sent.is_err() && now[1].1 == before, "{method} {path} {mode}: {now:?}");
                if let Err(error) = sent {
                    says(&error, &["try again"]);
                }
                before = now[1].1.clone();
            }
        }
    }
    lab.share(LAPTOP, "last").unwrap();
    assert_eq!(lab.world.assets(REPO).len(), 2);
}

#[test]
fn a_dropped_connection_at_any_step_leaves_a_whole_backup_or_none() {
    for (method, path) in [("POST", "/user/repos"), ("GET", RELEASES), ("POST", RELEASES), ("POST", ASSETS), ("PATCH", RELEASES)] {
        for mode in ["drop", "drop-after", "cut", "status"] {
            let lab = Lab::new("drop-backup");
            lab.fault(method, path, json!({ "mode": mode, "times": 99, "status": 502, "message": "Bad Gateway" }));
            let (name, file) = lab.bundle(0, b"sealed bytes");
            let github = lab.github(LAPTOP);
            let failed = github.upload(&file);
            assert_eq!(std::fs::read(&file).unwrap(), b"sealed bytes");
            lab.world.faults(json!([]));
            if let Err(error) = &failed {
                says(error, &["try again"]);
                assert!(github.list().is_err() || github.list().unwrap().len() <= usize::from(method == "PATCH"), "{method} {mode}");
            }
            lab.fault(method, path, json!({ "mode": mode, "times": 1, "status": 502, "message": "Bad Gateway" }));
            github.upload(&file).unwrap_or_else(|error| panic!("{method} {path} {mode}: {error}"));
            lab.world.faults(json!([]));
            assert_eq!(github.list().unwrap().len(), 1, "{method} {path} {mode}");
            assert_eq!(std::fs::read(github.download(&name, &lab.world.root.join("in")).unwrap()).unwrap(), b"sealed bytes");
            assert_eq!(lab.world.assets(REPO).len(), 1);
        }
    }
}

#[test]
fn rate_limits_are_waited_out_when_short_and_explained_when_long() {
    let lab = Lab::new("limits");
    lab.back_up(LAPTOP).unwrap();
    let list = |status: u16, headers: Value, message: &str| {
        lab.pauses.borrow_mut().clear();
        lab.fault("GET", RELEASES, json!({ "status": status, "headers": headers, "message": message }));
        let listed = lab.github(LAPTOP).list();
        lab.world.faults(json!([]));
        (listed, lab.pauses.borrow().iter().map(Duration::as_secs).collect::<Vec<_>>())
    };
    let (listed, pauses) = list(429, json!([["Retry-After", "7"]]), "slow down");
    assert_eq!((listed.unwrap().len(), pauses), (1, vec![7]));
    let (listed, pauses) = list(403, json!([]), "You have exceeded a secondary rate limit.");
    assert_eq!((listed.unwrap().len(), pauses), (1, vec![60]));
    let soon = orbweave_sys::now_ms() / 1000 + 30;
    let headers = json!([["X-Ratelimit-Remaining", "0"], ["X-Ratelimit-Reset", soon.to_string()]]);
    let (listed, pauses) = list(403, headers, "API rate limit exceeded for user ID 1.");
    assert!(listed.is_ok() && (25..=31).contains(&pauses[0]), "{pauses:?}");
    let later = orbweave_sys::now_ms() / 1000 + 40 * 60;
    let headers = json!([["X-Ratelimit-Remaining", "0"], ["X-Ratelimit-Reset", later.to_string()]]);
    lab.world.forget_requests();
    let (listed, pauses) = list(403, headers, "API rate limit exceeded for user ID 1.");
    says(&listed.unwrap_err(), &["limits how many requests", "minutes"]);
    assert!(pauses.is_empty() && lab.world.requests().len() == 1, "a long limit is not probed");
    let (listed, _) = list(429, json!([["Retry-After", "3600"]]), "slow down");
    says(&listed.unwrap_err(), &["try again in 60 minutes"]);
}

#[test]
fn refusals_say_what_to_do_and_change_nothing() {
    let sso = json!([["X-Github-Sso", "required; url=https://github.com/orgs/example-org/sso?authorization_request=SECRET"]]);
    let cases: [(u16, Value, &str, &[&str], usize); 7] = [
        (401, json!([]), "Bad credentials", &["gh auth login", "expired", "GH_TOKEN"], 0),
        (403, json!([]), "Resource not accessible by personal access token", &["may not change", "gh auth refresh --scopes repo"], 0),
        (403, sso, "Resource protected by organization SAML enforcement.", &["single sign-on", "gh auth refresh"], 0),
        (404, json!([]), "Not Found", &["was not found", "gh auth status"], 0),
        (500, json!([]), "Server Error", &["HTTP 500", "try again later"], 3),
        (503, json!([]), "Unavailable", &["HTTP 503", "githubstatus.com"], 3),
        (418, json!([]), TOKEN, &["HTTP 418", "github.com"], 0),
    ];
    let lab = Lab::new("refusals");
    lab.back_up(LAPTOP).unwrap();
    lab.share(LAPTOP, "kept").unwrap();
    let before = lab.world.repo(REPO);
    for (status, headers, message, parts, waits) in cases {
        lab.pauses.borrow_mut().clear();
        lab.fault("GET", RELEASES, json!({ "times": 99, "status": status, "headers": headers, "message": message }));
        let staging = lab.world.root.join("staging");
        let github = lab.github(LAPTOP);
        for error in [
            github.list().map(drop).unwrap_err(),
            github.prune(1).map(drop).unwrap_err(),
            restore_latest(&github, Some(PASSPHRASE), &staging).map(drop).unwrap_err(),
            lab.back_up(LAPTOP).map(drop).unwrap_err(),
            lab.share(LAPTOP, "new").unwrap_err(),
            github.read_shared(&lab.world.root.join("in")).map(drop).unwrap_err(),
        ] {
            says(&error, parts);
            assert!(!error.to_string().contains("SECRET"));
        }
        assert_eq!(lab.pauses.borrow().len(), waits * 6, "{status}");
        assert!(!staging.exists());
        assert_eq!(lab.world.repo(REPO), before, "{status}");
    }
    lab.world.faults(json!([]));
    lab.world.change_repo(REPO, |repo| repo["archived"] = json!(true));
    says(&lab.back_up(LAPTOP).unwrap_err(), &["archived", "unarchive"]);
}

#[test]
fn an_expired_missing_or_foreign_login_is_told_apart() {
    let lab = Lab::new("login");
    lab.back_up(LAPTOP).unwrap();
    lab.world.account(json!({ "login_state": "expired" }));
    for error in [lab.back_up(LAPTOP).unwrap_err(), lab.github(LAPTOP).login().unwrap_err()] {
        assert!(matches!(error, Error::GhNotLoggedIn(_)));
        says(&error, &["gh auth login", "expired"]);
    }
    lab.world.account(json!({ "login_state": "none" }));
    let error = lab.github(LAPTOP).list().unwrap_err();
    assert!(matches!(error, Error::GhNotLoggedIn(_)));
    says(&error, &["gh auth login", "no account"]);
    let lab = Lab::new("foreign");
    lab.world.account(json!({ "login": "bob" }));
    says(&lab.back_up(LAPTOP).unwrap_err(), &["was not found", "gh auth status"]);
    let system = lab.system.clone();
    let team = GitHub::new("example-org/backup", LAPTOP, Gh { system, pauses: &lab.pauses }).unwrap();
    assert!(team.ensure_repo().unwrap());
    assert_eq!(lab.world.repo("example-org/backup")["visibility"], "private");
}

#[test]
fn a_missing_or_old_gh_is_explained() {
    let mut lab = Lab::new("old");
    lab.world.account(json!({ "version": "0.9.0" }));
    says(&lab.back_up(LAPTOP).unwrap_err(), &["too old", "https://cli.github.com"]);
    lab.world.account(json!({ "version": "2.4.0" }));
    let name = lab.back_up(LAPTOP).unwrap();
    lab.system.program = lab.world.root.join("nowhere/gh");
    let into = lab.world.root.join("into");
    for error in [
        lab.back_up(LAPTOP).map(drop).unwrap_err(),
        lab.github(LAPTOP).login().map(drop).unwrap_err(),
        lab.github(LAPTOP).download(&name, &into).map(drop).unwrap_err(),
    ] {
        assert!(matches!(error, Error::GhMissing), "{error}");
        says(&error, &["not installed", "https://cli.github.com"]);
    }
}

#[test]
fn a_connection_that_hangs_is_given_up() {
    let mut lab = Lab::new("hang");
    let name = lab.back_up(LAPTOP).unwrap();
    lab.system.patience = Duration::from_millis(1500);
    let into = lab.world.root.join("into");
    for (method, path) in [("GET", RELEASES), ("GET", "/releases/assets/"), ("POST", ASSETS)] {
        lab.fault(method, path, json!({ "mode": "hang", "times": 99 }));
        let started = Instant::now();
        let github = lab.github(LAPTOP);
        let error = if method == "POST" { lab.back_up(LAPTOP).map(drop) } else { github.download(&name, &into).map(drop) }.unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(30));
        says(&error, &["did not answer in time", "try again"]);
        assert!(!into.join(&name).exists());
    }
    lab.world.faults(json!([]));
    assert_eq!(lab.github(LAPTOP).list().unwrap().len(), 1, "the backup that hung is not listed");
}

#[test]
fn files_at_the_size_limit_are_refused_and_large_ones_round_trip() {
    let lab = Lab::new("size");
    let (_, path) = lab.bundle(0, b"");
    std::fs::File::options().write(true).open(&path).unwrap().set_len(FILE_LIMIT).unwrap();
    says(&lab.github(LAPTOP).upload(&path).unwrap_err(), &["under 2 GB", "choose a folder"]);
    assert!(lab.world.requests().is_empty(), "nothing is sent for a file that cannot fit");
    let limit = 24 << 20;
    lab.world.account(json!({ "largest_asset": limit }));
    let content: Vec<u8> = (0..limit).map(|n: u32| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let (_, path) = lab.bundle(1, &content);
    says(&lab.github(LAPTOP).upload(&path).unwrap_err(), &["choose a folder"]);
    let (name, path) = lab.bundle(2, &content[1..]);
    lab.github(LAPTOP).upload(&path).unwrap();
    let back = lab.github(LAPTOP).download(&name, &lab.world.root.join("in")).unwrap();
    assert!(std::fs::read(back).unwrap() == content[1..]);
    assert_eq!(lab.github(LAPTOP).list().unwrap().len(), 1);
}

#[test]
fn pruning_removes_only_old_backups_of_this_machine() {
    let lab = Lab::new("prune");
    let (laptop, desktop) = (lab.github(LAPTOP), lab.github(DESKTOP));
    let names: Vec<String> = (0..5)
        .map(|hour| {
            let (name, path) = lab.bundle(-hour, b"laptop");
            laptop.upload(&path).unwrap();
            name
        })
        .collect();
    for hour in 10..13 {
        desktop.upload(&lab.bundle(-hour, b"desktop").1).unwrap();
    }
    lab.world.git(REPO, &["tag", "v1.0", "main"]);
    let unfinished = |at: i64| {
        let tag = bundle_file_name(at).trim_end_matches(".owbk").to_owned();
        let body = format!("kind: orbweave backup bundle, not finished\ndevice: {LAPTOP}\n");
        json!({ "id": at, "tag_name": tag, "name": tag, "body": body, "draft": true, "assets": [] })
    };
    let now = orbweave_sys::now_ms();
    lab.world.change_repo(REPO, |repo| {
        let releases = repo["releases"].as_array_mut().unwrap();
        releases.extend([unfinished(1_700_000_000_000), unfinished(now)]);
        releases.push(json!({ "id": 7, "tag_name": "v1.0", "name": "mine", "body": "", "draft": false, "assets": [] }));
    });
    let mut removed = laptop.prune(2).unwrap();
    removed.sort();
    let mut expected = names[2..].to_vec();
    expected.sort();
    assert_eq!(removed, expected);
    assert_eq!((laptop.list().unwrap().len(), desktop.list().unwrap().len()), (2, 3));
    let releases = lab.world.repo(REPO)["releases"].as_array().unwrap().clone();
    assert!(releases.iter().any(|release| release["tag_name"] == "v1.0"));
    assert_eq!(releases.iter().filter(|release| release["draft"] == true).count(), 1, "a backup still being made is left alone");
    assert_eq!(lab.world.tags(REPO).len(), 6);
    assert!(laptop.prune(2).unwrap().is_empty());
}

#[test]
fn long_lists_are_read_to_the_end() {
    let lab = Lab::new("pages");
    let (name, path) = lab.bundle(0, b"oldest");
    lab.github(LAPTOP).upload(&path).unwrap();
    lab.world.change_repo(REPO, |repo| {
        for n in 0..250 {
            repo["releases"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "id": 5000 + n, "tag_name": format!("draft-{n}"), "name": "", "body": "", "draft": true, "assets": [] }));
        }
    });
    assert_eq!(lab.github(LAPTOP).list().unwrap()[0].name, name);
}

#[test]
fn a_backup_that_cannot_prune_is_still_a_backup() {
    let lab = Lab::new("prune-fails");
    lab.back_up(LAPTOP).unwrap();
    lab.back_up(LAPTOP).unwrap();
    lab.fault("DELETE", RELEASES, json!({ "times": 99, "status": 403, "message": "Forbidden" }));
    let options = BackupOptions { password: Some(PASSPHRASE.into()), compress: true };
    let report = run_backup(&input(), &lab.github(LAPTOP), &options, 1).unwrap();
    assert!(report.pruned.is_empty() && report.prune_problem.unwrap().contains("may not change"));
    assert_eq!(lab.github(LAPTOP).list().unwrap()[0].name, report.name);
}

#[test]
fn a_tampered_bundle_never_reaches_the_restore() {
    let lab = Lab::new("tampered");
    let name = lab.back_up(LAPTOP).unwrap();
    let (_, stored) = lab.world.assets(REPO).remove(0);
    let good = std::fs::read(&stored).unwrap();
    let mut bytes = good.clone();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&stored, &bytes).unwrap();
    let staging = lab.world.root.join("staging");
    let restore = || restore_named(&lab.github(LAPTOP), &name, Some(PASSPHRASE), &staging);
    says(&restore().unwrap_err(), &["damaged"]);
    let sha = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(&bytes));
    lab.world.change_repo(REPO, |repo| repo["releases"][0]["assets"][0]["digest"] = json!(format!("sha256:{sha}")));
    says(&restore().unwrap_err(), &["SHA-256", "restore another backup"]);
    lab.world.change_repo(REPO, |repo| {
        let old = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(&good));
        repo["releases"][0]["body"] = json!(repo["releases"][0]["body"].as_str().unwrap().replace(&old, &sha));
    });
    assert!(restore().is_err(), "the seal still catches a bundle whose digests were replaced too");
    assert!(!staging.exists());
    lab.world.change_repo(REPO, |repo| repo["releases"][0]["assets"][0]["name"] = json!("other.owbk"));
    says(&restore().unwrap_err(), &["was not found"]);
    assert!(lab.github(LAPTOP).download("../x.owbk", &staging).is_err());
}

#[test]
fn shared_files_that_are_strange_or_too_large_do_not_stop_the_others() {
    let lab = Lab::new("strays");
    lab.share(LAPTOP, "good").unwrap();
    lab.world.change_repo(REPO, |repo| {
        let assets = repo["releases"][0]["assets"].as_array_mut().unwrap();
        for (id, name, state, size) in [
            (9001, "../x.0123456789abcdef.json", "uploaded", 1),
            (9002, "notes.txt", "uploaded", 1),
            (9003, "laptop-0001.0123456789abcdef.json", "starter", 0),
            (9004, "huge-0001.0123456789abcdef.json", "uploaded", sync::MAX_SHARED_FILE + 1),
        ] {
            assets.push(json!({ "id": id, "name": name, "state": state, "size": size, "digest": "" }));
        }
    });
    let files = lab.github(LAPTOP).read_shared(&lab.world.root.join("in")).unwrap();
    assert_eq!(files.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["huge-0001", LAPTOP]);
    assert!(files[0].1.is_err() && files[1].1.is_ok());
    let other = lab.world.root.join(shared_name(DESKTOP));
    std::fs::write(&other, "x").unwrap();
    assert!(lab.github(LAPTOP).write_shared(LAPTOP, &other).is_err());
}

#[cfg(unix)]
#[test]
fn the_real_gh_and_the_stand_in_agree() {
    let Some(gh) = orbweave_backup::targets::github::locate("gh") else {
        println!("gh is not installed here, so only the stand-in was tested");
        return;
    };
    let mut lab = Lab::new("real");
    let socket = lab.world.root.join("s");
    let config = lab.world.root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("config.yml"), format!("version: 1\nhttp_unix_socket: {}\n", socket.display())).unwrap();
    let mut server = std::process::Command::new(env!("CARGO_BIN_EXE_gh-stand-in"))
        .arg("serve")
        .arg(&socket)
        .env("STAND_IN_WORLD", &lab.world.root)
        .spawn()
        .unwrap();
    while !socket.exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let stand_in = lab.system.clone();
    lab.system.program = gh;
    lab.system.patience = Duration::from_secs(5);
    lab.system
        .env
        .extend([("GH_CONFIG_DIR", config.as_os_str()), ("GH_TOKEN", TOKEN.as_ref())].map(|(name, value)| (name.into(), value.into())));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let real = lab.system.clone();
        let raw = |path: &str| {
            let args = ["api", "--hostname", "github.com", "--include", "--method", "GET", path].map(str::to_owned);
            let [theirs, ours] = [&real, &stand_in].map(|system| system.run(&args, None, 0).unwrap());
            let body = |output: &CommandOutput| {
                let text = String::from_utf8(output.stdout.clone()).unwrap();
                let (head, body) = text.split_once("\r\n\r\n").unwrap();
                (head.split_whitespace().nth(1).unwrap().to_owned(), serde_json::from_str::<Value>(body).unwrap())
            };
            assert_eq!(body(&theirs), body(&ours), "{path}");
            assert_eq!((theirs.success, theirs.stderr), (ours.success, ours.stderr), "{path}");
        };
        raw("user");
        raw("repos/ada/orbweave-backup");
        let name = lab.back_up(LAPTOP).unwrap();
        assert!(restore_named(&lab.github(DESKTOP), &name, Some(PASSPHRASE), &lab.world.root.join("staging")).is_ok());
        lab.share(LAPTOP, "one").unwrap();
        lab.share(LAPTOP, "two").unwrap();
        assert_eq!(lab.shared(), [pair(LAPTOP, "two")]);
        raw("repos/ada/orbweave-backup/releases?per_page=100&page=1");
        assert_eq!(lab.github(LAPTOP).prune(1).unwrap().len(), 0);
        for (mode, part) in [("drop", "broke off"), ("cut", "broke off"), ("hang", "did not answer in time")] {
            lab.fault("GET", RELEASES, json!({ "mode": mode, "times": 99 }));
            says(&lab.github(LAPTOP).list().unwrap_err(), &[part, "try again"]);
        }
        lab.pauses.borrow_mut().clear();
        lab.fault("GET", RELEASES, json!({ "status": 429, "headers": [["Retry-After", "9"]], "message": "slow down" }));
        assert_eq!(lab.github(LAPTOP).list().unwrap()[0].name, name);
        assert_eq!(*lab.pauses.borrow(), [Duration::from_secs(9)]);
        lab.github(LAPTOP).remove(&name).unwrap();
        assert_eq!(lab.world.tags(REPO), ["sync"]);
        lab.world.account(json!({ "login_state": "expired" }));
        assert!(matches!(lab.github(LAPTOP).list(), Err(Error::GhNotLoggedIn(_))));
        raw("user");
        lab.system.env.push(("GH_TOKEN".into(), "".into()));
        lab.system.env.push(("GITHUB_TOKEN".into(), "".into()));
        assert!(matches!(lab.github(LAPTOP).list(), Err(Error::GhNotLoggedIn(_))));
    }));
    let _ = server.kill();
    let _ = server.wait();
    if let Err(problem) = outcome {
        std::panic::resume_unwind(problem);
    }
}
