use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::{Channel, Kind};
use crate::policy::ChannelMemory;
use crate::schedule::Random;
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Verifying,
    Ready,
    Applying,
    Error,
}

impl Phase {
    pub const ALL: [Phase; 9] = [
        Phase::Idle,
        Phase::Checking,
        Phase::UpToDate,
        Phase::Available,
        Phase::Downloading,
        Phase::Verifying,
        Phase::Ready,
        Phase::Applying,
        Phase::Error,
    ];
    pub const NAMES: &'static [&'static str] =
        &["idle", "checking", "up_to_date", "available", "downloading", "verifying", "ready", "applying", "error"];

    pub fn as_str(self) -> &'static str {
        Self::NAMES[Self::ALL.iter().position(|p| *p == self).unwrap_or(0)]
    }
}

pub fn can_transition(from: Phase, to: Phase) -> bool {
    use Phase::*;
    if to == Error {
        return true;
    }
    matches!(
        (from, to),
        (Idle | UpToDate | Available | Ready | Error, Checking)
            | (Checking, UpToDate | Available | Ready)
            | (Available | Error | Ready, Downloading)
            | (Available, Available)
            | (Downloading, Downloading | Verifying)
            | (Verifying, Ready)
            | (Ready | Error, Applying)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockedReason {
    AutomaticOff,
    Metered,
    Managed,
    UnsupportedOs,
    NotWritable,
    Translocated,
    ReadOnly,
    Busy,
}

impl BlockedReason {
    pub const NAMES: &'static [&'static str] =
        &["automatic_off", "metered", "managed", "unsupported_os", "not_writable", "translocated", "read_only", "busy"];

    pub fn as_str(self) -> &'static str {
        match self {
            BlockedReason::AutomaticOff => "automatic_off",
            BlockedReason::Metered => "metered",
            BlockedReason::Managed => "managed",
            BlockedReason::UnsupportedOs => "unsupported_os",
            BlockedReason::NotWritable => "not_writable",
            BlockedReason::Translocated => "translocated",
            BlockedReason::ReadOnly => "read_only",
            BlockedReason::Busy => "busy",
        }
    }
}

pub const ERROR_CODES: &[&str] = &[
    "network",
    "http_status",
    "rate_limited",
    "bad_signature",
    "unsupported_schema",
    "malformed_manifest",
    "channel_mismatch",
    "replayed_manifest",
    "rollback_rejected",
    "expired_manifest",
    "no_artifact",
    "size_mismatch",
    "hash_mismatch",
    "code_signature",
    "managed",
    "busy",
    "apply_failed",
    "rolled_back",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    pub retry_at: Option<Timestamp>,
}

impl ErrorInfo {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        debug_assert!(ERROR_CODES.contains(&code), "unknown error code {code}");
        ErrorInfo { code: code.to_string(), message: message.into(), retry_at: None }
    }
}

impl fmt::Display for ErrorInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub version: String,
    pub build: u64,
    pub published_at: Timestamp,
    pub notes_url: String,
    pub critical: bool,
    pub required: bool,
    pub size: u64,
    #[serde(skip)]
    pub artifact: Option<crate::manifest::Artifact>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staged {
    pub build: u64,
    pub version: String,
    pub kind: Kind,
    pub path: PathBuf,
    pub ready_since: Timestamp,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub signer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate,
    Available { offer: Offer, blocked: Option<BlockedReason> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    CheckStarted,
    CheckFinished(CheckOutcome),
    DownloadStarted,
    Progress(Progress),
    VerifyStarted,
    Staged(Staged),
    ApplyStarted,
    Failed(ErrorInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidTransition {
    pub from: Phase,
    pub event: &'static str,
}

impl fmt::Display for InvalidTransition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot {} while {}", self.event, self.from.as_str())
    }
}

impl std::error::Error for InvalidTransition {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub phase: Phase,
    pub offer: Option<Offer>,
    pub blocked: Option<BlockedReason>,
    pub progress: Option<Progress>,
    pub staged: Option<Staged>,
    pub error: Option<ErrorInfo>,
}

impl Default for Machine {
    fn default() -> Self {
        Machine::new(None)
    }
}

fn event_name(event: &Event) -> &'static str {
    match event {
        Event::CheckStarted => "start a check",
        Event::CheckFinished(_) => "finish a check",
        Event::DownloadStarted => "start a download",
        Event::Progress(_) => "report progress",
        Event::VerifyStarted => "verify",
        Event::Staged(_) => "stage",
        Event::ApplyStarted => "apply",
        Event::Failed(_) => "fail",
    }
}

impl Machine {
    pub fn new(staged: Option<Staged>) -> Self {
        let phase = if staged.is_some() { Phase::Ready } else { Phase::Idle };
        Machine { phase, offer: None, blocked: None, progress: None, staged, error: None }
    }

    pub fn can_download(&self) -> bool {
        let Some(offer) = &self.offer else { return false };
        let newer = self.staged.as_ref().is_none_or(|s| offer.build > s.build);
        newer && matches!(self.phase, Phase::Available | Phase::Error | Phase::Ready)
    }

    pub fn can_apply(&self) -> bool {
        self.staged.is_some() && matches!(self.phase, Phase::Ready | Phase::Error)
    }

    pub fn apply(&mut self, event: Event) -> Result<(), InvalidTransition> {
        let invalid = InvalidTransition { from: self.phase, event: event_name(&event) };
        let next = match event {
            Event::CheckStarted => {
                if !can_transition(self.phase, Phase::Checking) {
                    return Err(invalid);
                }
                Phase::Checking
            }
            Event::CheckFinished(outcome) => {
                if self.phase != Phase::Checking {
                    return Err(invalid);
                }
                self.error = None;
                match outcome {
                    CheckOutcome::UpToDate => {
                        self.offer = None;
                        self.blocked = None;
                        if self.staged.is_some() { Phase::Ready } else { Phase::UpToDate }
                    }
                    CheckOutcome::Available { offer, blocked } => {
                        let staged_covers = self.staged.as_ref().is_some_and(|s| s.build >= offer.build);
                        self.blocked = blocked;
                        self.offer = Some(offer);
                        if staged_covers { Phase::Ready } else { Phase::Available }
                    }
                }
            }
            Event::DownloadStarted => {
                if !self.can_download() {
                    return Err(invalid);
                }
                self.blocked = None;
                self.error = None;
                self.progress = Some(Progress { received: 0, total: self.offer.as_ref().map(|o| o.size) });
                Phase::Downloading
            }
            Event::Progress(progress) => {
                if self.phase != Phase::Downloading {
                    return Err(invalid);
                }
                self.progress = Some(progress);
                Phase::Downloading
            }
            Event::VerifyStarted => {
                if self.phase != Phase::Downloading {
                    return Err(invalid);
                }
                Phase::Verifying
            }
            Event::Staged(staged) => {
                if self.phase != Phase::Verifying {
                    return Err(invalid);
                }
                self.progress = None;
                self.error = None;
                self.staged = Some(staged);
                Phase::Ready
            }
            Event::ApplyStarted => {
                if !self.can_apply() {
                    return Err(invalid);
                }
                Phase::Applying
            }
            Event::Failed(error) => {
                self.progress = None;
                self.error = Some(error);
                Phase::Error
            }
        };
        debug_assert!(can_transition(self.phase, next) || next == self.phase);
        self.phase = next;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub channel: Channel,
    pub automatic: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { channel: Channel::Stable, automatic: true }
    }
}

pub const STATE_SCHEMA: u32 = 1;

fn schema_one() -> u32 {
    STATE_SCHEMA
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persisted {
    #[serde(default = "schema_one")]
    pub schema: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub bucket: Option<u8>,
    #[serde(default)]
    pub channels: BTreeMap<Channel, ChannelMemory>,
    #[serde(default)]
    pub last_checked_at: Option<Timestamp>,
    #[serde(default)]
    pub last_success_at: Option<Timestamp>,
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub retry_after: Option<Timestamp>,
    #[serde(default)]
    pub blocked_builds: Vec<u64>,
    #[serde(default)]
    pub staged: Option<Staged>,
}

impl Default for Persisted {
    fn default() -> Self {
        Persisted {
            schema: STATE_SCHEMA,
            settings: Settings::default(),
            bucket: None,
            channels: BTreeMap::new(),
            last_checked_at: None,
            last_success_at: None,
            failures: 0,
            retry_after: None,
            blocked_builds: Vec::new(),
            staged: None,
        }
    }
}

impl Persisted {
    pub fn with_settings(settings: Settings) -> Self {
        Persisted { settings, ..Persisted::default() }
    }

    pub fn bucket(&mut self, random: &mut dyn Random) -> u8 {
        match self.bucket {
            Some(bucket) if bucket < 100 => bucket,
            _ => {
                let bucket = random.below(100) as u8;
                self.bucket = Some(bucket);
                bucket
            }
        }
    }

    pub fn memory(&self, channel: Channel) -> ChannelMemory {
        self.channels.get(&channel).cloned().unwrap_or_default()
    }

    pub fn block(&mut self, build: u64) {
        if !self.blocked_builds.contains(&build) {
            self.blocked_builds.push(build);
            self.blocked_builds.sort_unstable();
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Store { dir: dir.into() }
    }

    pub fn in_data_dir() -> Self {
        Store::new(orbweave_sys::paths::data_dir().join("update"))
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    pub fn envelope_path(&self, channel: Channel) -> PathBuf {
        self.dir.join(format!("{}.envelope.json", channel.as_str()))
    }

    pub fn download_dir(&self) -> PathBuf {
        self.dir.join("download")
    }

    pub fn transaction_path(&self) -> PathBuf {
        self.dir.join("transaction.json")
    }

    pub fn history_path(&self) -> PathBuf {
        self.dir.join("history.json")
    }

    pub fn load(&self) -> Persisted {
        std::fs::read(self.state_path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    pub fn save(&self, state: &Persisted) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
        orbweave_sys::paths::write_atomic(&self.state_path(), &bytes)
    }

    pub fn load_envelope(&self, channel: Channel) -> Option<Vec<u8>> {
        std::fs::read(self.envelope_path(channel)).ok()
    }

    pub fn save_envelope(&self, channel: Channel, bytes: &[u8]) -> io::Result<()> {
        orbweave_sys::paths::write_atomic(&self.envelope_path(channel), bytes)
    }

    pub fn lock(&self) -> Result<Lock, LockError> {
        Lock::acquire(&self.dir)
    }
}

#[derive(Debug)]
pub enum LockError {
    Held(u32),
    Io(io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Held(pid) => write!(f, "the update state is locked by process {pid}"),
            LockError::Io(e) => write!(f, "update lock: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
}

impl Lock {
    pub fn acquire(dir: &Path) -> Result<Lock, LockError> {
        std::fs::create_dir_all(dir).map_err(LockError::Io)?;
        let path = dir.join("lock");
        let own = orbweave_sys::process::current_pid();
        for _ in 0..3 {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    use std::io::Write;
                    file.write_all(own.to_string().as_bytes()).map_err(LockError::Io)?;
                    return Ok(Lock { path });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let holder = std::fs::read_to_string(&path).ok().and_then(|t| t.trim().parse::<u32>().ok());
                    match holder {
                        Some(pid) if pid != own && orbweave_sys::process::alive(pid) => return Err(LockError::Held(pid)),
                        _ => {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
                Err(e) => return Err(LockError::Io(e)),
            }
        }
        Err(LockError::Io(io::Error::other("could not take the update lock")))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::tests::Fixed;

    fn offer(build: u64) -> Offer {
        Offer {
            version: format!("0.4.{build}"),
            build,
            published_at: Timestamp(0),
            notes_url: "https://orbweave.pulkit.page/".into(),
            critical: false,
            required: false,
            size: 10,
            artifact: None,
        }
    }

    fn staged(build: u64) -> Staged {
        Staged {
            build,
            version: format!("0.4.{build}"),
            kind: Kind::Bin,
            path: PathBuf::from("/tmp/x"),
            ready_since: Timestamp(5),
            sha256: String::new(),
            signer: None,
        }
    }

    fn available(build: u64) -> Event {
        Event::CheckFinished(CheckOutcome::Available { offer: offer(build), blocked: None })
    }

    #[test]
    fn the_happy_path_reaches_applying() {
        let mut m = Machine::default();
        assert_eq!(m.phase, Phase::Idle);
        for (event, phase) in [
            (Event::CheckStarted, Phase::Checking),
            (available(42), Phase::Available),
            (Event::DownloadStarted, Phase::Downloading),
            (Event::Progress(Progress { received: 5, total: Some(10) }), Phase::Downloading),
            (Event::VerifyStarted, Phase::Verifying),
            (Event::Staged(staged(42)), Phase::Ready),
            (Event::ApplyStarted, Phase::Applying),
        ] {
            m.apply(event).unwrap();
            assert_eq!(m.phase, phase);
        }
        assert_eq!(m.staged.as_ref().unwrap().build, 42);
        assert_eq!(m.progress, None);
    }

    #[test]
    fn up_to_date_and_error_return_to_checking() {
        let mut m = Machine::default();
        m.apply(Event::CheckStarted).unwrap();
        m.apply(Event::CheckFinished(CheckOutcome::UpToDate)).unwrap();
        assert_eq!(m.phase, Phase::UpToDate);
        m.apply(Event::CheckStarted).unwrap();
        m.apply(Event::Failed(ErrorInfo::new("network", "offline"))).unwrap();
        assert_eq!(m.phase, Phase::Error);
        assert_eq!(m.error.as_ref().unwrap().code, "network");
        m.apply(Event::CheckStarted).unwrap();
        m.apply(Event::CheckFinished(CheckOutcome::UpToDate)).unwrap();
        assert_eq!(m.error, None);
    }

    #[test]
    fn invalid_events_are_refused() {
        let mut m = Machine::default();
        assert!(m.apply(Event::DownloadStarted).is_err());
        assert!(m.apply(Event::ApplyStarted).is_err());
        assert!(m.apply(Event::VerifyStarted).is_err());
        assert!(m.apply(available(1)).is_err());
        m.apply(Event::CheckStarted).unwrap();
        let err = m.apply(Event::CheckStarted).unwrap_err();
        assert_eq!(err.from, Phase::Checking);
        assert!(err.to_string().contains("checking"));
    }

    #[test]
    fn a_ready_build_is_kept_unless_a_higher_one_appears() {
        let mut m = Machine::new(Some(staged(42)));
        assert_eq!(m.phase, Phase::Ready);
        assert!(m.can_apply());
        m.apply(Event::CheckStarted).unwrap();
        m.apply(available(42)).unwrap();
        assert_eq!(m.phase, Phase::Ready);
        assert!(!m.can_download());
        m.apply(Event::CheckStarted).unwrap();
        m.apply(Event::CheckFinished(CheckOutcome::UpToDate)).unwrap();
        assert_eq!(m.phase, Phase::Ready);
        m.apply(Event::CheckStarted).unwrap();
        m.apply(available(43)).unwrap();
        assert_eq!(m.phase, Phase::Available);
        assert!(m.can_download());
        m.apply(Event::DownloadStarted).unwrap();
        m.apply(Event::Failed(ErrorInfo::new("hash_mismatch", "bad"))).unwrap();
        assert_eq!(m.staged.as_ref().unwrap().build, 42);
        assert!(m.can_apply());
        assert!(m.offer.is_some());
    }

    #[test]
    fn blocked_offers_stay_available() {
        let mut m = Machine::default();
        m.apply(Event::CheckStarted).unwrap();
        m.apply(Event::CheckFinished(CheckOutcome::Available { offer: offer(42), blocked: Some(BlockedReason::Metered) })).unwrap();
        assert_eq!(m.phase, Phase::Available);
        assert_eq!(m.blocked, Some(BlockedReason::Metered));
        m.apply(Event::DownloadStarted).unwrap();
        assert_eq!(m.blocked, None);
    }

    #[test]
    fn the_transition_graph_matches_the_design() {
        use Phase::*;
        assert!(can_transition(Idle, Checking));
        assert!(can_transition(Checking, UpToDate));
        assert!(can_transition(Downloading, Verifying));
        assert!(can_transition(Verifying, Ready));
        assert!(can_transition(Ready, Applying));
        for phase in Phase::ALL {
            assert!(can_transition(phase, Error));
        }
        assert!(!can_transition(Idle, Ready));
        assert!(!can_transition(Checking, Checking));
        assert!(!can_transition(Applying, Checking));
        assert!(!can_transition(Downloading, Checking));
        assert!(!can_transition(UpToDate, Applying));
        for (i, phase) in Phase::ALL.iter().enumerate() {
            assert_eq!(phase.as_str(), Phase::NAMES[i]);
            assert_eq!(serde_json::to_value(phase).unwrap(), serde_json::json!(Phase::NAMES[i]));
        }
    }

    #[test]
    fn persisted_state_round_trips_and_draws_the_bucket_once() {
        let dir = std::env::temp_dir().join(format!("ow-state-{}", orbweave_sys::random_u64()));
        let store = Store::new(&dir);
        let mut state = store.load();
        assert_eq!(state, Persisted::default());
        assert_eq!(state.bucket(&mut Fixed(37)), 37);
        assert_eq!(state.bucket(&mut Fixed(80)), 37);
        state.settings = Settings { channel: Channel::Beta, automatic: false };
        state.channels.insert(Channel::Beta, ChannelMemory { highest_build: 42, ..Default::default() });
        state.block(50);
        state.block(45);
        state.block(50);
        state.staged = Some(staged(42));
        store.save(&state).unwrap();
        let loaded = store.load();
        assert_eq!(loaded, state);
        assert_eq!(loaded.blocked_builds, vec![45, 50]);
        let text = std::fs::read_to_string(store.state_path()).unwrap();
        assert!(text.contains("\"beta\""));
        assert!(text.contains("\"bucket\": 37"));
        std::fs::write(store.state_path(), b"{ broken").unwrap();
        assert_eq!(store.load(), Persisted::default());
        std::fs::write(store.state_path(), br#"{"settings":{"channel":"nightly","automatic":true}}"#).unwrap();
        assert_eq!(store.load().settings.channel, Channel::Nightly);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_lock_is_exclusive_and_stale_locks_are_taken_over() {
        let dir = std::env::temp_dir().join(format!("ow-lock-{}", orbweave_sys::random_u64()));
        let store = Store::new(&dir);
        let lock = store.lock().unwrap();
        let pid = std::fs::read_to_string(dir.join("lock")).unwrap();
        assert_eq!(pid, orbweave_sys::process::current_pid().to_string());
        drop(lock);
        assert!(!dir.join("lock").exists());
        std::fs::write(dir.join("lock"), "999999999").unwrap();
        let taken = store.lock().unwrap();
        drop(taken);
        let mut child = std::process::Command::new(if cfg!(windows) { "cmd" } else { "sleep" })
            .args(if cfg!(windows) { vec!["/C", "timeout", "/T", "5"] } else { vec!["5"] })
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::fs::write(dir.join("lock"), child.id().to_string()).unwrap();
        assert!(matches!(store.lock(), Err(LockError::Held(_))));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(store.lock().is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
