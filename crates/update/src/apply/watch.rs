use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::Duration;

use super::{Counted, Ledger, MAX_UNHEALTHY_LAUNCHES, Relaunch, Transaction, bundle, file_failed, preflight};
use crate::state::ErrorInfo;

pub const WATCH_FLAG: &str = "--update-watch";
pub const WATCHED_FLAG: &str = "--update-watched";
pub const WINDOW_LIMIT: Duration = Duration::from_secs(60);
pub const POLL: Duration = Duration::from_millis(100);
const ATTACHED: &str = "attached";
const DETACHED: &str = "detached";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub installed: PathBuf,
    pub after_pid: Option<u32>,
    pub attached: bool,
    pub words: Vec<String>,
}

impl Watch {
    pub fn args(&self) -> Vec<String> {
        let mut args = vec![
            WATCH_FLAG.to_string(),
            self.installed.to_string_lossy().into_owned(),
            self.after_pid.unwrap_or(0).to_string(),
            if self.attached { ATTACHED } else { DETACHED }.to_string(),
        ];
        args.extend(self.words.iter().cloned());
        args
    }

    pub fn parse(args: &[String]) -> Option<Result<Watch, String>> {
        let [flag, rest @ ..] = args else { return None };
        if flag != WATCH_FLAG {
            return None;
        }
        let [installed, pid, manner, words @ ..] = rest else {
            return Some(Err(format!("{WATCH_FLAG} expects a program, a process id and {ATTACHED} or {DETACHED}")));
        };
        let attached = manner == ATTACHED;
        let after_pid = match pid.parse::<u32>() {
            Ok(pid) if attached || manner == DETACHED => Some(pid).filter(|pid| *pid != 0),
            _ => return Some(Err(format!("{WATCH_FLAG} does not know {pid} {manner}"))),
        };
        Some(Ok(Watch { installed: installed.into(), after_pid, attached, words: words.to_vec() }))
    }
}

pub fn hand_over(transaction: &Transaction, watch: &Watch) -> Result<Child, ErrorInfo> {
    bundle::settle(transaction);
    let old = &transaction.previous_path;
    let program = preflight::program(transaction.layout, old).unwrap_or_else(|| old.clone());
    let mut command = orbweave_sys::process::command(program);
    command.args(watch.args());
    if watch.attached {
        command.stdin(Stdio::null());
    } else {
        super::detach(&mut command);
    }
    command.spawn().map_err(|e| file_failed("could not start the old build to watch the new one", &e))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub alive: bool,
    pub accepted: bool,
    pub left: bool,
    pub window: bool,
    pub waited: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    Wait,
    Accepted,
    Left,
    Died,
    Hung,
}

pub fn judge(seen: Seen) -> Judged {
    match seen {
        Seen { accepted: true, .. } => Judged::Accepted,
        Seen { alive: true, window: false, waited, .. } if waited >= WINDOW_LIMIT => Judged::Hung,
        Seen { alive: true, .. } => Judged::Wait,
        Seen { left: true, .. } => Judged::Left,
        _ => Judged::Died,
    }
}

pub fn goes_back(judged: Judged, starts: u32, unhealthy: u32) -> bool {
    judged == Judged::Hung || (judged == Judged::Died && starts.max(unhealthy) >= MAX_UNHEALTHY_LAUNCHES)
}

pub trait Browser {
    fn start(&mut self, transaction: &Transaction, words: &[String]) -> Result<(), ErrorInfo>;
    fn alive(&mut self) -> bool;
    fn stop(&mut self, pid: Option<u32>);
    fn pause(&mut self, time: Duration);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Settled,
    RolledBack(Transaction),
    Unwatched(Option<ErrorInfo>),
}

pub fn watch(ledger: &Ledger, words: &[String], repeated: &[String], browser: &mut dyn Browser) -> Outcome {
    let mut words = words;
    let mut starts = 0;
    loop {
        let transaction = match super::count_start(ledger) {
            Counted::Start(transaction) => transaction,
            Counted::RolledBack(transaction) => return Outcome::RolledBack(transaction),
            Counted::Nothing if starts > 0 => return Outcome::Settled,
            Counted::Nothing => return Outcome::Unwatched(None),
            Counted::Failed(error) => return Outcome::Unwatched(Some(error)),
        };
        starts += 1;
        let _ = super::remove_path(&ledger.quit_path());
        let window_is_told = std::fs::write(ledger.starting_path(), b"").is_ok();
        let (judged, window) = match browser.start(&transaction, words) {
            Ok(()) => follow(ledger, &transaction, !window_is_told, browser),
            Err(_) => (Judged::Died, false),
        };
        if judged == Judged::Hung {
            browser.stop(std::fs::read_to_string(ledger.starting_path()).ok().and_then(|pid| pid.parse().ok()));
        }
        let _ = super::remove_path(&ledger.starting_path());
        let _ = super::remove_path(&ledger.quit_path());
        if matches!(judged, Judged::Accepted | Judged::Left) {
            return Outcome::Settled;
        }
        if goes_back(judged, starts, transaction.unhealthy_launches()) {
            return match super::give_up(ledger, &transaction) {
                Ok(true) => Outcome::RolledBack(transaction),
                Ok(false) => Outcome::Settled,
                Err(error) => Outcome::Unwatched(Some(error)),
            };
        }
        if window {
            words = repeated;
        }
    }
}

fn follow(ledger: &Ledger, transaction: &Transaction, mut window: bool, browser: &mut dyn Browser) -> (Judged, bool) {
    let mut waited = Duration::ZERO;
    loop {
        let alive = browser.alive();
        window |= !super::exists(&ledger.starting_path());
        let seen = Seen {
            alive,
            accepted: super::unproven(ledger, transaction.to_build).is_none(),
            left: super::exists(&ledger.quit_path()),
            window,
            waited,
        };
        match judge(seen) {
            Judged::Wait => browser.pause(POLL),
            judged => return (judged, window),
        }
        waited += POLL;
    }
}

pub struct Program<'a> {
    pub installed: PathBuf,
    pub attached: bool,
    pub in_use: &'a dyn Fn() -> bool,
    pub child: Option<Child>,
}

impl Browser for Program<'_> {
    fn start(&mut self, transaction: &Transaction, words: &[String]) -> Result<(), ErrorInfo> {
        let mut args = vec![WATCHED_FLAG.to_string()];
        args.extend(words.iter().cloned());
        let how = Relaunch { args, ..Relaunch::default() };
        self.child = Some(super::start(&self.installed, transaction.layout, &how, self.attached)?);
        Ok(())
    }

    fn alive(&mut self) -> bool {
        self.child.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None))) || (self.in_use)()
    }

    fn stop(&mut self, pid: Option<u32>) {
        #[cfg(unix)]
        if let Some(pid) = pid.filter(|pid| *pid > 1) {
            let _ = orbweave_sys::process::command("/bin/kill").args(["-9", &pid.to_string()]).status();
        }
        #[cfg(not(unix))]
        let _ = pid;
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn pause(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEN: Seen = Seen { alive: true, accepted: false, left: false, window: false, waited: Duration::ZERO };

    #[test]
    fn what_the_old_version_sees_decides_what_it_does() {
        assert_eq!(judge(SEEN), Judged::Wait);
        assert_eq!(judge(Seen { waited: WINDOW_LIMIT - POLL, ..SEEN }), Judged::Wait);
        assert_eq!(judge(Seen { waited: WINDOW_LIMIT, ..SEEN }), Judged::Hung);
        assert_eq!(judge(Seen { waited: WINDOW_LIMIT * 100, window: true, ..SEEN }), Judged::Wait);
        assert_eq!(judge(Seen { alive: false, ..SEEN }), Judged::Died);
        assert_eq!(judge(Seen { alive: false, window: true, ..SEEN }), Judged::Died);
        assert_eq!(judge(Seen { alive: false, left: true, ..SEEN }), Judged::Left);
        assert_eq!(judge(Seen { alive: false, accepted: true, ..SEEN }), Judged::Accepted);
        assert_eq!(judge(Seen { accepted: true, waited: WINDOW_LIMIT, ..SEEN }), Judged::Accepted);
    }

    #[test]
    fn one_crash_gets_a_second_start_and_a_hang_does_not() {
        assert!(!goes_back(Judged::Died, 1, 1));
        assert!(goes_back(Judged::Died, 2, 0));
        assert!(goes_back(Judged::Died, 1, 2));
        assert!(goes_back(Judged::Hung, 1, 1));
        assert!(!goes_back(Judged::Left, 2, 2));
    }

    #[test]
    fn the_watch_words_survive_the_trip() {
        let watch = Watch {
            installed: "/a b/orbweave".into(),
            after_pid: Some(7),
            attached: false,
            words: vec!["--instance".into(), "work".into()],
        };
        assert_eq!(Watch::parse(&watch.args()), Some(Ok(watch.clone())));
        let other = Watch { after_pid: None, attached: true, words: Vec::new(), ..watch };
        assert_eq!(Watch::parse(&other.args()), Some(Ok(other.clone())));
        let words = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(Watch::parse(&words("update status")), None);
        assert_eq!(Watch::parse(&[]), None);
        for bad in ["--update-watch", "--update-watch /a 7", "--update-watch /a x attached", "--update-watch /a 7 sideways"] {
            assert!(Watch::parse(&words(bad)).unwrap().is_err(), "{bad}");
        }
    }
}
