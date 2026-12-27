mod common;

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::temp_dir;
use orbweave_update::apply::watch::{self, Browser, Outcome, WINDOW_LIMIT};
use orbweave_update::apply::windows::{self, Finish, MsiResult};
use orbweave_update::apply::{self, Counted, EarlyGuard, Ledger, Relaunch, Start, Transaction};
use orbweave_update::disk;
use orbweave_update::manifest::Kind;
use orbweave_update::state::{ErrorInfo, Store};
use orbweave_update::time::Timestamp;

const OLD: u64 = 41;
const NEW: u64 = 42;

#[derive(Debug, PartialEq)]
enum Launched {
    Plain,
    Watched,
    RolledBack,
    Stuck(ErrorInfo),
}

struct Install {
    dir: PathBuf,
    kind: Kind,
    ledger: Ledger,
    transaction: Transaction,
}

impl Install {
    fn new(kind: Kind) -> Install {
        let dir = temp_dir("interrupted");
        let store = Store::new(dir.join("state"));
        let installed = dir.join(match kind {
            Kind::AppZip => "Orbweave.app",
            Kind::Exe | Kind::Msi => "orbweave.exe",
            Kind::Bin => "orbweave",
        });
        let transaction = Transaction {
            from_build: OLD,
            from_version: "0.4.1".into(),
            to_build: NEW,
            to_version: "0.4.2".into(),
            layout: kind,
            installed_path: installed.clone(),
            staging_path: apply::staging_path(kind, &installed, &store, NEW),
            previous_path: apply::previous_path(kind, &installed),
            started_at: Timestamp(1_798_106_400),
            launches: 0,
            running: Default::default(),
            healthy: false,
            asked: false,
        };
        let install = Install { dir, kind, ledger: Ledger::new(&installed), transaction };
        install.put(&installed, OLD);
        install.put(&install.transaction.staging_path, NEW);
        install
    }

    fn put(&self, path: &Path, build: u64) {
        let file = if self.kind == Kind::AppZip { path.join("Contents").join("MacOS").join("orbweave") } else { path.to_path_buf() };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, build.to_string()).unwrap();
    }

    fn build_at(&self, path: &Path) -> Option<u64> {
        let file = if self.kind == Kind::AppZip { path.join("Contents").join("MacOS").join("orbweave") } else { path.to_path_buf() };
        std::fs::read_to_string(file).ok().map(|text| text.parse().unwrap())
    }

    fn on_disk(&self) -> Option<u64> {
        self.build_at(&self.ledger.installed)
    }

    fn write(&self) {
        apply::write_transaction(&self.ledger, &self.transaction).unwrap();
    }

    fn swap(&self) {
        let t = &self.transaction;
        apply::swap(self.kind, &t.staging_path, &t.installed_path, &t.previous_path).unwrap();
    }

    fn launch(&self) -> Launched {
        let build = self.on_disk().expect("there is always a build to start");
        match apply::early_guard(&self.ledger, build) {
            EarlyGuard::Watch(_) => match apply::count_start(&self.ledger) {
                Counted::Start(_) => Launched::Watched,
                Counted::RolledBack(_) => Launched::RolledBack,
                Counted::Failed(error) => Launched::Stuck(error),
                Counted::Nothing => Launched::Plain,
            },
            EarlyGuard::Installing => panic!("nothing is being installed"),
            EarlyGuard::Continue => Launched::Plain,
        }
    }

    fn crash_until_settled(&self) {
        for _ in 0..6 {
            if self.on_disk() == Some(OLD) {
                return;
            }
            self.launch();
        }
        panic!("the old build never came back");
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
const SWAPPED: &[Kind] = &[Kind::Bin, Kind::Exe, Kind::AppZip];
#[cfg(windows)]
const SWAPPED: &[Kind] = &[Kind::Exe];

#[test]
fn killed_before_the_swap_the_old_build_starts_and_forgets_the_attempt() {
    for &kind in SWAPPED {
        for copy_kept in [false, true] {
            let install = Install::new(kind);
            install.write();
            if copy_kept && kind == Kind::Bin {
                std::fs::hard_link(&install.ledger.installed, &install.transaction.previous_path).unwrap();
            }
            assert_eq!(install.launch(), Launched::Plain);
            assert_eq!(install.on_disk(), Some(OLD));
            assert_eq!(apply::read_transaction(&install.ledger), None);
            assert!(!install.transaction.previous_path.exists());
            assert!(apply::failed_builds(&install.ledger, OLD).is_empty());
            assert_eq!(install.build_at(&install.transaction.staging_path), Some(NEW));
        }
    }
}

#[test]
fn killed_after_the_swap_the_new_build_starts_watched_and_can_still_go_back() {
    for &kind in SWAPPED {
        let install = Install::new(kind);
        install.write();
        install.swap();
        assert_eq!(install.on_disk(), Some(NEW));
        assert_eq!(install.launch(), Launched::Watched);
        install.crash_until_settled();
        assert_eq!(install.on_disk(), Some(OLD));
        assert_eq!(apply::failed_builds(&install.ledger, OLD), [NEW]);
        assert_eq!(install.launch(), Launched::Plain);
    }
}

#[cfg(unix)]
#[test]
fn killed_between_the_two_steps_of_a_bundle_swap_the_old_bundle_is_found() {
    let install = Install::new(Kind::AppZip);
    install.write();
    orbweave_sys::fsx::swap(&install.transaction.staging_path, &install.ledger.installed).unwrap();
    assert!(!install.transaction.previous_path.exists());
    assert_eq!(install.launch(), Launched::Watched);
    assert_eq!(install.build_at(&install.transaction.previous_path), Some(OLD));
    install.crash_until_settled();
    assert_eq!(install.on_disk(), Some(OLD));
}

#[test]
fn killed_after_the_rollback_moved_the_files_the_build_stays_blocked() {
    for &kind in SWAPPED {
        let mut install = Install::new(kind);
        install.write();
        install.swap();
        install.transaction.launches = 2;
        install.write();
        apply::restore(kind, &install.ledger.installed, &install.transaction.previous_path).unwrap();
        assert_eq!(apply::failed_builds(&install.ledger, OLD), [NEW]);
        assert_eq!(install.launch(), Launched::Plain);
        assert_eq!(apply::read_transaction(&install.ledger), None);
        assert_eq!(apply::failed_builds(&install.ledger, OLD), [NEW]);
    }
}

#[test]
fn a_failed_swap_keeps_the_running_build() {
    for &kind in SWAPPED {
        let install = Install::new(kind);
        let t = &install.transaction;
        apply::remove_path(&t.staging_path).unwrap();
        assert!(apply::swap(kind, &t.staging_path, &t.installed_path, &t.previous_path).is_err());
        assert_eq!(install.on_disk(), Some(OLD), "{kind:?}");
        assert!(!t.previous_path.exists());
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum New {
    CannotBeRun,
    ExitsAtOnce,
    Hangs,
    CrashesAfterItsWindow,
    StartsWell,
    StartsSlowly,
    IsQuitEarly,
    LosesTheDisk,
}

struct Fake<'a> {
    install: &'a Install,
    acts: Vec<New>,
    words: Vec<Vec<String>>,
    age: Duration,
    stopped: bool,
}

impl Fake<'_> {
    fn now(&self) -> New {
        self.acts[(self.words.len() - 1).min(self.acts.len() - 1)]
    }
}

impl Browser for Fake<'_> {
    fn start(&mut self, transaction: &Transaction, words: &[String]) -> Result<(), ErrorInfo> {
        assert_eq!((transaction.to_build, self.install.on_disk()), (NEW, Some(NEW)));
        assert_eq!(self.install.build_at(&transaction.previous_path), Some(OLD));
        self.words.push(words.to_vec());
        self.age = Duration::ZERO;
        if self.now() == New::CannotBeRun { Err(ErrorInfo::new("apply_failed", "not a program")) } else { Ok(()) }
    }

    fn alive(&mut self) -> bool {
        let seconds = self.age.as_secs();
        let ledger = &self.install.ledger;
        match self.now() {
            New::CannotBeRun | New::ExitsAtOnce => false,
            New::Hangs => !self.stopped,
            New::CrashesAfterItsWindow => {
                apply::note_window(ledger);
                seconds < 4
            }
            New::StartsWell | New::StartsSlowly => {
                let first_window = if self.now() == New::StartsWell { 1 } else { WINDOW_LIMIT.as_secs() - 1 };
                if seconds >= first_window {
                    apply::note_window(ledger);
                }
                if seconds >= first_window + 30 {
                    apply::mark_healthy(ledger, NEW).unwrap();
                }
                true
            }
            New::IsQuitEarly => {
                apply::note_quit(ledger, NEW);
                false
            }
            New::LosesTheDisk => {
                apply::note_window(ledger);
                std::fs::remove_file(&self.install.transaction.previous_path)
                    .or_else(|_| std::fs::remove_dir_all(&self.install.transaction.previous_path))
                    .unwrap();
                false
            }
        }
    }

    fn stop(&mut self, _pid: Option<u32>) {
        self.stopped = true;
    }

    fn pause(&mut self, time: Duration) {
        self.age += time;
    }
}

fn first_start(install: &Install, acts: &[New]) -> (Outcome, Vec<String>, bool) {
    let mut fake = Fake { install, acts: acts.to_vec(), words: Vec::new(), age: Duration::ZERO, stopped: false };
    let outcome = watch::watch(&install.ledger, &["--hidden".into(), "https://example.com".into()], &["--hidden".into()], &mut fake);
    assert!(!install.ledger.starting_path().exists() && !install.ledger.quit_path().exists());
    (outcome, fake.words.iter().map(|words| words.join(" ")).collect(), fake.stopped)
}

#[test]
fn a_new_build_that_never_works_gives_way_to_the_old_one_on_every_system() {
    let whole = "--hidden https://example.com";
    let cases: [(&[New], &[&str], bool); 5] = [
        (&[New::ExitsAtOnce], &[whole, whole], false),
        (&[New::CannotBeRun], &[whole, whole], false),
        (&[New::Hangs], &[whole], true),
        (&[New::CrashesAfterItsWindow], &[whole, "--hidden"], false),
        (&[New::ExitsAtOnce, New::Hangs], &[whole, whole], true),
    ];
    for &kind in SWAPPED {
        for (acts, started, stopped) in &cases {
            let install = Install::new(kind);
            install.write();
            install.swap();
            let (outcome, words, was_stopped) = first_start(&install, acts);
            assert!(matches!(&outcome, Outcome::RolledBack(t) if t.to_build == NEW), "{kind:?} {acts:?} {outcome:?}");
            assert_eq!(words, *started, "{kind:?} {acts:?}");
            assert_eq!(was_stopped, *stopped, "{kind:?} {acts:?}");
            assert_eq!(install.on_disk(), Some(OLD));
            assert_eq!(apply::failed_builds(&install.ledger, OLD), [NEW]);
            assert_eq!(install.launch(), Launched::Plain);
        }
    }
}

#[test]
fn a_new_build_that_works_is_kept_and_the_old_one_stops_watching() {
    for &kind in SWAPPED {
        for (acts, starts) in [(&[New::StartsWell][..], 1), (&[New::StartsSlowly], 1), (&[New::ExitsAtOnce, New::StartsWell], 2)] {
            let install = Install::new(kind);
            install.write();
            install.swap();
            let (outcome, words, stopped) = first_start(&install, acts);
            assert_eq!((outcome, words.len(), stopped), (Outcome::Settled, starts, false), "{kind:?} {acts:?}");
            assert_eq!(install.on_disk(), Some(NEW));
            assert_eq!(apply::read_transaction(&install.ledger), None);
            assert!(apply::failed_builds(&install.ledger, NEW).is_empty());
            assert_eq!(install.launch(), Launched::Plain);
        }
    }
}

#[test]
fn a_person_who_quits_early_is_not_given_the_browser_back_and_the_next_start_is_watched_again() {
    let install = Install::new(Kind::Bin);
    install.write();
    install.swap();
    let (outcome, words, _) = first_start(&install, &[New::IsQuitEarly]);
    assert_eq!((outcome, words.len()), (Outcome::Settled, 1));
    assert_eq!(install.on_disk(), Some(NEW));
    assert!(matches!(apply::early_guard(&install.ledger, NEW), EarlyGuard::Watch(_)));
}

#[test]
fn a_build_without_a_way_back_is_started_instead_of_nothing() {
    let install = Install::new(Kind::Exe);
    install.write();
    install.swap();
    let (outcome, _, _) = first_start(&install, &[New::ExitsAtOnce, New::LosesTheDisk]);
    assert!(matches!(outcome, Outcome::Unwatched(Some(error)) if error.code == "apply_failed"));
    assert_eq!(install.on_disk(), Some(NEW));
    std::fs::remove_file(install.ledger.transaction_path()).unwrap();
    assert_eq!(first_start(&install, &[New::StartsWell]).0, Outcome::Unwatched(None));
}

#[cfg(debug_assertions)]
#[test]
fn a_full_disk_does_not_hide_a_build_that_crashes() {
    let install = Install::new(Kind::Exe);
    install.write();
    install.swap();
    disk::leave_room(Some(0));
    let (outcome, words, _) = first_start(&install, &[New::ExitsAtOnce]);
    disk::leave_room(None);
    assert!(matches!(outcome, Outcome::RolledBack(_)));
    assert_eq!(words.len(), 2);
    assert_eq!(install.on_disk(), Some(OLD));
}

#[test]
fn other_running_browsers_do_not_count_as_failed_starts() {
    let install = Install::new(Kind::Bin);
    let running = [("first", std::process::id()), ("second", std::process::id())].map(|(home, pid)| (home.into(), pid)).into();
    let started = Transaction { launches: 2, running, ..install.transaction.clone() };
    apply::write_transaction(&install.ledger, &started).unwrap();
    install.swap();
    let (outcome, words, _) = first_start(&install, &[New::ExitsAtOnce]);
    assert!(matches!(outcome, Outcome::RolledBack(_)));
    assert_eq!(words.len(), 2);
}

#[test]
fn a_healthy_build_is_left_alone_and_keeps_its_way_back() {
    let install = Install::new(Kind::Exe);
    install.write();
    install.swap();
    install.launch();
    assert!(!apply::mark_healthy(&install.ledger, OLD).unwrap());
    assert!(apply::mark_healthy(&install.ledger, NEW).unwrap());
    assert!(!apply::mark_healthy(&install.ledger, NEW).unwrap());
    assert!(install.transaction.previous_path.exists());
    assert!(apply::failed_builds(&install.ledger, NEW).is_empty());
}

#[test]
fn a_missing_previous_copy_leaves_the_new_build_running_without_a_loop() {
    let install = Install::new(Kind::Exe);
    install.write();
    install.swap();
    std::fs::remove_file(&install.transaction.previous_path).unwrap();
    install.launch();
    install.launch();
    assert!(matches!(install.launch(), Launched::Stuck(e) if e.code == "apply_failed"));
    assert_eq!(install.on_disk(), Some(NEW));
}

#[test]
fn starts_are_judged_by_the_build_that_runs() {
    let open = Install::new(Kind::Bin).transaction.clone();
    let after = |launches| Some(Transaction { launches, ..open.clone() });
    assert_eq!(apply::judge_start(None, NEW), Start::Normal);
    assert_eq!(apply::judge_start(Some(Transaction { healthy: true, ..open.clone() }), NEW), Start::Normal);
    assert!(matches!(apply::judge_start(after(0), NEW), Start::Count(t) if t.launches == 1));
    assert!(matches!(apply::judge_start(after(1), NEW), Start::Count(t) if t.launches == 2));
    assert!(matches!(apply::judge_start(after(2), NEW), Start::RollBack(_)));
    assert!(matches!(apply::judge_start(after(0), OLD), Start::NeverSwapped(_)));
    assert!(matches!(apply::judge_start(after(1), OLD), Start::AlreadyRolledBack(_)));
    assert!(matches!(apply::judge_start(after(1), 60), Start::NeverSwapped(_)));
}

#[test]
fn history_keeps_the_last_ten() {
    let install = Install::new(Kind::Exe);
    for build in 0..12 {
        let t = Transaction { to_build: build, ..install.transaction.clone() };
        apply::write_transaction(&install.ledger, &t).unwrap();
        apply::finish_transaction(&install.ledger, t, build % 2 == 0).unwrap();
        assert_eq!(apply::read_transaction(&install.ledger), None);
    }
    let builds: Vec<u64> = apply::read_history(&install.ledger).iter().map(|t| t.to_build).collect();
    assert_eq!(builds, (2..12).collect::<Vec<u64>>());
    assert_eq!(apply::failed_builds(&install.ledger, 60), [3, 5, 7, 9, 11]);
}

#[test]
fn a_relaunch_names_who_to_wait_for_and_repeats_the_launch_words() {
    let how = Relaunch { after_pid: Some(7), rolled_back: true, args: vec!["--instance".into(), "work".into()] };
    assert_eq!(how.words(), ["--after-update", "7", "--update-rolled-back", "--instance", "work"]);
    assert!(Relaunch::default().words().is_empty());
}

fn msi() -> (Install, Finish) {
    let install = Install::new(Kind::Msi);
    install.write();
    disk::copy(&install.ledger.installed, &install.transaction.previous_path).unwrap();
    let msi = install.transaction.staging_path.clone();
    let finish = Finish {
        wait_pid: 0,
        sha256: orbweave_sys::hash::hex(&orbweave_sys::hash::sha256_file(&msi).unwrap()),
        msi,
        installed: install.ledger.installed.clone(),
        args: vec!["--instance".into(), "work".into()],
    };
    (install, finish)
}

fn starts(_: Kind, _: &Path, _: &[String]) -> Result<(), ErrorInfo> {
    Ok(())
}

fn never_starts(_: Kind, _: &Path, _: &[String]) -> Result<(), ErrorInfo> {
    Err(ErrorInfo::new("wont_start", "missing runtime"))
}

#[test]
fn the_helper_command_line_survives_the_trip() {
    let (_install, finish) = msi();
    assert_eq!(Finish::parse(&finish.words()), Some(Ok(finish.clone())));
    let quiet = Finish { args: Vec::new(), ..finish };
    assert_eq!(Finish::parse(&quiet.words()), Some(Ok(quiet.clone())));
    let words = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(Finish::parse(&words("update status")), None);
    assert!(Finish::parse(&words("update finish --wait-pid 7")).unwrap().is_err());
    assert!(Finish::parse(&words("update finish --nope")).unwrap().is_err());
}

#[cfg(debug_assertions)]
#[test]
fn a_disk_that_fills_up_before_an_msi_leaves_no_broken_copy_to_go_back_to() {
    let (install, finish) = msi();
    let previous = install.transaction.previous_path.clone();
    let store = Store::new(install.dir.join("state"));
    let both_copies = 2 * std::fs::metadata(&finish.installed).unwrap().len() as usize;
    for room in 0..both_copies {
        install.put(&previous, 40);
        disk::leave_room(Some(room));
        let error = windows::spawn_msi_helper(&store, &finish, &previous).unwrap_err();
        disk::leave_room(None);
        assert_eq!(error.code, "disk_full", "room for {room} bytes");
        let kept = if room < both_copies / 2 { Some(40) } else { None };
        assert_eq!(install.build_at(&previous), kept, "room for {room} bytes");
        assert!(!previous.with_extension("copying").exists());
        assert!(!windows::helper_path(&store).exists());
        assert_eq!(install.on_disk(), Some(OLD));
    }
}

#[test]
fn an_msi_that_installs_is_started_and_watched() {
    let (install, finish) = msi();
    let installed = install.ledger.installed.clone();
    let run = move |_: &Path| std::fs::write(&installed, NEW.to_string()).map(|()| Some(0));
    let done = windows::finish_msi(&finish, Duration::ZERO, &run, starts).unwrap();
    assert!(!done);
    assert_eq!(install.launch(), Launched::Watched);
    install.crash_until_settled();
    assert_eq!(install.on_disk(), Some(OLD));
}

#[test]
fn an_msi_that_fails_always_ends_with_a_browser_that_starts() {
    let codes = [(Some(1603), vec![NEW]), (Some(1618), vec![]), (None, vec![])];
    for (code, blocked) in codes {
        for exe_removed in [false, true] {
            let (install, finish) = msi();
            let installed = install.ledger.installed.clone();
            let run = move |_: &Path| -> io::Result<Option<i32>> {
                if exe_removed {
                    std::fs::remove_file(&installed)?;
                }
                Ok(code)
            };
            let done = windows::finish_msi(&finish, Duration::ZERO, &run, starts).unwrap();
            assert!(!done);
            assert_eq!(install.on_disk(), Some(OLD));
            assert_eq!(apply::failed_builds(&install.ledger, OLD), blocked);
            assert_eq!(install.launch(), Launched::Plain);
        }
    }
}

#[test]
fn an_msi_whose_build_cannot_run_is_replaced_by_the_old_one() {
    let (install, finish) = msi();
    let installed = install.ledger.installed.clone();
    let run = move |_: &Path| std::fs::write(&installed, NEW.to_string()).map(|()| Some(0));
    let done = windows::finish_msi(&finish, Duration::ZERO, &run, never_starts).unwrap();
    assert!(done);
    assert_eq!(install.on_disk(), Some(OLD));
    assert_eq!(apply::failed_builds(&install.ledger, OLD), [NEW]);
}

#[test]
fn an_msi_changed_after_it_was_verified_is_never_run() {
    let (install, finish) = msi();
    std::fs::write(&finish.msi, b"changed").unwrap();
    let run = |_: &Path| -> io::Result<Option<i32>> { panic!("an unverified installer ran") };
    assert!(!windows::finish_msi(&finish, Duration::ZERO, &run, starts).unwrap());
    assert_eq!(install.on_disk(), Some(OLD));
}

#[test]
fn an_msi_waits_for_the_browser_to_close_and_gives_up_if_it_does_not() {
    let (install, finish) = msi();
    let finish = Finish { wait_pid: std::process::id(), ..finish };
    let run = |_: &Path| -> io::Result<Option<i32>> { panic!("installed over a running browser") };
    assert!(windows::finish_msi(&finish, Duration::ZERO, &run, starts).is_err());
    assert_eq!(install.on_disk(), Some(OLD));
    assert_eq!(apply::read_transaction(&install.ledger), None);
    assert!(!windows::start_after_failure(&finish));
}

#[test]
fn a_helper_that_cannot_work_still_brings_the_browser_back() {
    let (install, finish) = msi();
    std::fs::remove_file(install.ledger.transaction_path()).unwrap();
    let run = |_: &Path| -> io::Result<Option<i32>> { panic!("installed without a started update") };
    assert!(windows::finish_msi(&finish, Duration::ZERO, &run, starts).is_err());
    assert!(windows::start_after_failure(&finish));
    assert_eq!(install.on_disk(), Some(OLD));
}

#[test]
fn opening_the_browser_during_an_msi_install_leaves_it_to_the_installer() {
    let (install, finish) = msi();
    let ledger = install.ledger.clone();
    let run = move |_: &Path| {
        assert_eq!(apply::early_guard(&ledger, OLD), EarlyGuard::Installing);
        std::fs::write(&ledger.installed, NEW.to_string()).map(|()| Some(3010))
    };
    let done = windows::finish_msi(&finish, Duration::ZERO, &run, starts).unwrap();
    assert!(!done);
}

#[test]
fn installer_answers_are_sorted() {
    assert_eq!(windows::msi_result(Some(0)), MsiResult::Installed);
    assert_eq!(windows::msi_result(Some(3010)), MsiResult::Installed);
    assert_eq!(windows::msi_result(Some(1618)), MsiResult::TryLater);
    assert_eq!(windows::msi_result(None), MsiResult::TryLater);
    assert_eq!(windows::msi_result(Some(1603)), MsiResult::Failed);
}
