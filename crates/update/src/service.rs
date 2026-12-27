use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::Running;
use crate::apply::preflight::Preflight;
use crate::apply::watch::Watch;
use crate::apply::windows::Finish;
use crate::apply::{self, LOCK_WAIT, Ledger, Relaunch, Transaction};
use crate::download::{self, Fetched, Job, Transport};
use crate::manifest::{self, Channel, Key, Target};
use crate::policy::{self, CheckKind, Decision, Local};
use crate::schedule::{self, Random};
use crate::source::Install;
use crate::state::{BlockedReason, CheckOutcome, ErrorInfo, Event, Machine, Offer, Persisted, Phase, Progress, Settings, Staged, Store};
use crate::time::Timestamp;

const IDLE_WAKE: Duration = Duration::from_secs(60);

type Fetch = (Vec<u8>, Option<String>);
type FetchFailure = (ErrorInfo, Option<u64>);

pub trait Host: Send + Sync {
    fn agents_busy(&self, caller: Option<&str>) -> bool;
    fn emit(&self, status: &Status);
}

pub trait Clock: Send {
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        orbweave_sys::now_ms()
    }
}

pub trait Network: Send {
    fn metered(&self) -> Option<bool>;
}

pub struct SystemNetwork;

impl Network for SystemNetwork {
    fn metered(&self) -> Option<bool> {
        orbweave_sys::netcost::metered()
    }
}

pub type HandOver = fn(&Transaction, &Watch) -> Result<Option<Child>, ErrorInfo>;

pub struct Config {
    pub store: Store,
    pub base_url: String,
    pub keys: Vec<Key>,
    pub running: Running,
    pub install: Install,
    pub os_version: Option<String>,
    pub starts: Preflight,
    pub hand_over: HandOver,
    pub relaunch_args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Current {
    pub version: String,
    pub build: u64,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub state: Phase,
    pub current: Current,
    pub channel: Channel,
    pub automatic: bool,
    pub install: Install,
    pub last_checked_at: Option<Timestamp>,
    pub next_check_at: Option<Timestamp>,
    pub available: Option<Offer>,
    pub progress: Option<Progress>,
    pub ready_since: Option<Timestamp>,
    pub blocked_reason: Option<BlockedReason>,
    pub error: Option<ErrorInfo>,
    pub outdated: bool,
}

impl Status {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub applying: bool,
    pub to_version: String,
    pub relaunched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RolledBack {
    pub rolling_back: bool,
    pub to_version: String,
}

pub struct Core {
    pub config: Config,
    transport: Arc<dyn Transport>,
    clock: Box<dyn Clock>,
    random: Box<dyn Random + Send>,
    network: Box<dyn Network>,
    pub persisted: Persisted,
    pub machine: Machine,
    next_check_ms: Option<i64>,
    on_disk: Option<Stamp>,
    pub watcher: Option<Child>,
}

type Stamp = (u64, std::time::SystemTime);

fn stamp(kind: manifest::Kind, installed: &Path) -> Option<Stamp> {
    let file = apply::preflight::program(kind, installed).unwrap_or_else(|| installed.to_path_buf());
    std::fs::metadata(file).ok().and_then(|meta| Some((meta.len(), meta.modified().ok()?)))
}

fn ledger(config: &Config) -> Option<Ledger> {
    config.install.installed_path.as_ref().filter(|_| config.install.self_update).map(Ledger::new)
}

fn unknown_place() -> ErrorInfo {
    ErrorInfo::said("managed", "orbweave does not know where this copy is installed")
}

fn blocked_from_install(install: &Install) -> Option<BlockedReason> {
    if install.self_update { None } else { Some(install.reason.unwrap_or(BlockedReason::Managed)) }
}

impl Core {
    pub fn new(
        config: Config,
        transport: Arc<dyn Transport>,
        clock: Box<dyn Clock>,
        mut random: Box<dyn Random + Send>,
        network: Box<dyn Network>,
    ) -> Core {
        let fresh = !config.store.state_path().exists();
        let mut persisted = config.store.load();
        if fresh {
            let channel = config.install.receipt_channel.unwrap_or(config.running.channel);
            persisted.settings.channel = channel;
        }
        persisted.bucket(&mut *random);
        if let Some(ledger) = ledger(&config) {
            for build in apply::failed_builds(&ledger, config.running.build) {
                persisted.block(build);
            }
        }
        if persisted
            .staged
            .as_ref()
            .is_some_and(|s| s.build <= config.running.build || persisted.blocked_builds.contains(&s.build) || !s.path.exists())
        {
            persisted.staged = None;
        }
        let machine = Machine::new(persisted.staged.clone());
        let mut core =
            Core { config, transport, clock, random, network, persisted, machine, next_check_ms: None, on_disk: None, watcher: None };
        core.on_disk = core.config.install.installed_path.as_deref().and_then(|installed| stamp(core.kind(), installed));
        core.schedule_first();
        let _ = core.save();
        core
    }

    pub fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    pub fn now(&self) -> Timestamp {
        Timestamp::from_ms(self.now_ms())
    }

    fn save(&self) -> std::io::Result<()> {
        self.config.store.save(&self.persisted)
    }

    fn schedule_first(&mut self) {
        let last = self.persisted.last_success_at.map(Timestamp::ms);
        let now = self.now_ms();
        self.next_check_ms = Some(schedule::first_check_at(now, last, &mut *self.random));
    }

    pub fn next_check_ms(&self) -> Option<i64> {
        if self.persisted.settings.automatic { self.next_check_ms } else { None }
    }

    pub fn due(&self) -> bool {
        self.next_check_ms().is_some_and(|at| schedule::is_due(at, self.now_ms()))
    }

    pub fn settings(&self) -> Settings {
        self.persisted.settings
    }

    pub fn status(&self) -> Status {
        Status {
            state: self.machine.phase,
            current: Current {
                version: self.config.running.version.clone(),
                build: self.config.running.build,
                target: self.config.running.target,
            },
            channel: self.persisted.settings.channel,
            automatic: self.persisted.settings.automatic,
            install: self.config.install.clone(),
            last_checked_at: self.persisted.last_checked_at,
            next_check_at: self.next_check_ms().map(Timestamp::from_ms),
            available: self.machine.offer.clone(),
            progress: self.machine.progress,
            ready_since: self.machine.staged.as_ref().map(|s| s.ready_since),
            blocked_reason: self.machine.blocked,
            error: self.machine.error.clone(),
            outdated: !self.persisted.settings.automatic && self.config.running.outdated(self.now()),
        }
    }

    fn kind(&self) -> manifest::Kind {
        self.config.install.layout.unwrap_or_else(|| manifest::Kind::default_for(self.config.running.target.os()))
    }

    fn fail(&mut self, mut error: ErrorInfo, retry_after: Option<u64>, background: bool) {
        self.persisted.failures = self.persisted.failures.saturating_add(1);
        let now = self.now_ms();
        let next = schedule::after_failure(now, self.persisted.failures, retry_after, &mut *self.random);
        self.persisted.retry_after =
            retry_after.map(|secs| Timestamp::from_ms(now + secs.min(schedule::RETRY_AFTER_CAP_SECS) as i64 * 1000));
        self.next_check_ms = Some(next);
        if background {
            error.retry_at = Some(Timestamp::from_ms(next));
        }
        let _ = self.machine.apply(Event::Failed(error));
        let _ = self.save();
    }

    fn succeed(&mut self) {
        let now = self.now_ms();
        self.persisted.failures = 0;
        self.persisted.retry_after = None;
        self.persisted.last_success_at = Some(Timestamp::from_ms(now));
        self.next_check_ms = Some(schedule::after_success(now, &mut *self.random));
    }

    fn manifest_bytes(&mut self, channel: Channel) -> Result<Option<Fetch>, FetchFailure> {
        let memory = self.persisted.memory(channel);
        let stored = self.config.store.load_envelope(channel);
        let etag = if stored.is_some() { memory.etag.as_deref() } else { None };
        let ua = self.config.running.user_agent(channel);
        let now = self.now().secs();
        match download::fetch_manifest(&*self.transport, &self.config.base_url, channel, &ua, etag, now) {
            Ok(Fetched::Body { bytes, etag }) => Ok(Some((bytes, etag))),
            Ok(Fetched::NoRelease) => Ok(None),
            Ok(Fetched::NotModified) => match stored {
                Some(bytes) => Ok(Some((bytes, memory.etag.clone()))),
                None => Err((ErrorInfo::new("http_status", "the server answered 304 without a stored manifest"), None)),
            },
            Err(e) => Err((e.error, e.retry_after)),
        }
    }

    pub fn check(&mut self, kind: CheckKind) -> Status {
        if self.machine.apply(Event::CheckStarted).is_err() {
            return self.status();
        }
        let background = kind == CheckKind::Background;
        let now = self.now();
        self.persisted.last_checked_at = Some(now);
        let channel = self.persisted.settings.channel;
        let (bytes, etag) = match self.manifest_bytes(channel) {
            Ok(Some(fetched)) => fetched,
            Ok(None) => {
                self.succeed();
                let _ = self.machine.apply(Event::CheckFinished(CheckOutcome::UpToDate));
                let _ = self.save();
                return self.status();
            }
            Err((error, retry_after)) => {
                self.fail(error, retry_after, background);
                return self.status();
            }
        };
        let verified = match manifest::verify(&bytes, &self.config.keys) {
            Ok(verified) => verified,
            Err(e) => {
                self.fail(ErrorInfo::new(e.code(), e.to_string()), None, background);
                return self.status();
            }
        };
        if let Some(ledger) = ledger(&self.config) {
            for build in apply::failed_builds(&ledger, self.config.running.build) {
                self.persisted.block(build);
            }
        }
        let memory = self.persisted.memory(channel);
        let bucket = self.persisted.bucket.unwrap_or(99);
        let decision = {
            let local = Local {
                channel,
                memory: &memory,
                now,
                running_build: self.config.running.build,
                running_version: &self.config.running.version,
                blocked_builds: &self.persisted.blocked_builds,
                target: self.config.running.target,
                kind: self.kind(),
                os_version: self.config.os_version.as_deref(),
                bucket,
                check: kind,
            };
            policy::decide(&verified.payload, &local)
        };
        if let Decision::Rejected(rejection) = decision {
            self.fail(ErrorInfo::new(rejection.code(), rejection.message()), None, background);
            return self.status();
        }
        let envelope_sha = orbweave_sys::hash::hex(&orbweave_sys::sha256(&bytes));
        let remembered = policy::remember(&memory, &verified.payload, etag.as_deref(), Some(&envelope_sha));
        self.persisted.channels.insert(channel, remembered);
        let _ = self.config.store.save_envelope(channel, &bytes);
        self.succeed();
        let payload = verified.payload;
        let outcome = match decision {
            Decision::UpToDate { .. } => CheckOutcome::UpToDate,
            Decision::NoArtifact => {
                let _ = self.machine.apply(Event::Failed(ErrorInfo::new(
                    "no_artifact",
                    format!("build {} has no {} {} download", payload.build, self.config.running.target.as_str(), self.kind().as_str()),
                )));
                let _ = self.save();
                return self.status();
            }
            Decision::UnsupportedOs { .. } => {
                CheckOutcome::Available { offer: offer(&payload, None, false, false), blocked: Some(BlockedReason::UnsupportedOs) }
            }
            Decision::Available { artifact, required, critical } => {
                let blocked = blocked_from_install(&self.config.install).or_else(|| {
                    if !self.persisted.settings.automatic {
                        Some(BlockedReason::AutomaticOff)
                    } else if background && self.network.metered() == Some(true) {
                        Some(BlockedReason::Metered)
                    } else {
                        None
                    }
                });
                CheckOutcome::Available { offer: offer(&payload, Some(artifact), required, critical), blocked }
            }
            Decision::Rejected(_) => CheckOutcome::UpToDate,
        };
        let _ = self.machine.apply(Event::CheckFinished(outcome));
        let _ = self.save();
        self.status()
    }

    pub fn wants_download(&self) -> bool {
        self.persisted.settings.automatic
            && self.machine.blocked.is_none()
            && self.machine.phase == Phase::Available
            && self.machine.can_download()
    }

    pub fn has_latest_staged(&self) -> bool {
        self.machine.phase == Phase::Ready && !self.machine.can_download()
    }

    pub fn begin_download(&mut self) -> Result<Job, ErrorInfo> {
        if !self.config.install.self_update {
            let command = self.config.install.command.clone().unwrap_or_default();
            return Err(ErrorInfo::said("managed", format!("this copy is updated with: {command}")));
        }
        let offer =
            self.machine.offer.clone().ok_or_else(|| ErrorInfo::said("no_artifact", "No update is available. Check for updates first."))?;
        let artifact =
            offer.artifact.clone().ok_or_else(|| ErrorInfo::new("no_artifact", "the release has no download for this install"))?;
        if self.machine.blocked == Some(BlockedReason::UnsupportedOs) {
            return Err(ErrorInfo::said("no_artifact", "The new version needs a newer version of this operating system."));
        }
        self.machine.apply(Event::DownloadStarted).map_err(|e| ErrorInfo::new("busy", e.to_string()))?;
        Ok(Job {
            artifact,
            build: offer.build,
            dir: self.config.store.download_dir(),
            user_agent: self.config.running.user_agent(self.persisted.settings.channel),
        })
    }

    pub fn progress(&mut self, received: u64, total: Option<u64>) {
        let _ = self.machine.apply(Event::Progress(Progress { received, total }));
    }

    pub fn finish_download(&mut self, result: Result<PathBuf, ErrorInfo>) -> Status {
        match result.and_then(|path| self.stage(&path)) {
            Ok(()) => self.persisted.download_failures = 0,
            Err(error) => {
                self.drop_missing_staged();
                self.download_failed(error);
            }
        }
        let _ = self.save();
        self.status()
    }

    fn download_failed(&mut self, mut error: ErrorInfo) {
        if self.persisted.settings.automatic {
            self.persisted.download_failures = self.persisted.download_failures.saturating_add(1);
            let next = schedule::after_failure(self.now_ms(), self.persisted.download_failures, None, &mut *self.random);
            self.next_check_ms = Some(next);
            error.retry_at = Some(Timestamp::from_ms(next));
        }
        let _ = self.machine.apply(Event::Failed(error));
    }

    fn stage(&mut self, downloaded: &Path) -> Result<(), ErrorInfo> {
        let _ = self.machine.apply(Event::VerifyStarted);
        let offer = self.machine.offer.clone().ok_or_else(|| ErrorInfo::new("no_artifact", "the offer disappeared during the download"))?;
        let artifact = offer.artifact.clone().ok_or_else(|| ErrorInfo::new("no_artifact", "the offer has no artifact"))?;
        let installed = self.config.install.installed_path.clone().ok_or_else(unknown_place)?;
        let kind = self.kind();
        let _lock = Ledger::new(&installed).lock(LOCK_WAIT).map_err(|e| ErrorInfo::new("apply_failed", e.to_string()))?;
        let staging = apply::stage(kind, downloaded, &artifact, &installed, &self.config.store, offer.build)?;
        self.try_out(kind, &staging, offer.build)?;
        if let Some(old) = self.persisted.staged.take()
            && old.path != staging
        {
            let _ = apply::remove_path(&old.path);
        }
        let staged = Staged {
            build: offer.build,
            version: offer.version.clone(),
            kind,
            path: staging,
            ready_since: self.now(),
            sha256: artifact.sha256.clone(),
            signer: artifact.signer.clone(),
            at_start: false,
        };
        self.persisted.staged = Some(staged.clone());
        let _ = self.machine.apply(Event::Staged(staged));
        Ok(())
    }

    fn try_out(&mut self, kind: manifest::Kind, staging: &Path, build: u64) -> Result<(), ErrorInfo> {
        (self.config.starts)(kind, staging, &self.config.relaunch_args).inspect_err(|error| {
            let _ = apply::remove_path(staging);
            if error.code == "wont_start" {
                self.persisted.block(build);
            }
        })
    }

    fn drop_staged(&mut self, staged: &Staged, error: ErrorInfo) -> ErrorInfo {
        let _ = apply::remove_path(&staged.path);
        self.persisted.staged = None;
        self.machine.staged = None;
        self.failed_apply(error)
    }

    fn failed_apply(&mut self, error: ErrorInfo) -> ErrorInfo {
        let _ = self.machine.apply(Event::Failed(error.clone()));
        let _ = self.save();
        error
    }

    fn drop_missing_staged(&mut self) {
        if self.persisted.staged.as_ref().is_some_and(|s| std::fs::symlink_metadata(&s.path).is_err()) {
            self.persisted.staged = None;
            self.machine.staged = None;
            let _ = self.save();
        }
    }

    pub fn apply(&mut self, force: bool, busy: bool, relaunch: bool) -> Result<Applied, ErrorInfo> {
        let staged = self.ready_build()?;
        if busy && !force {
            return Err(ErrorInfo::said("busy", "agent tasks are running; pass force to apply anyway"));
        }
        if relaunch {
            return self.install(staged, Some(orbweave_sys::process::current_pid()), false);
        }
        if let Some(waiting) = self.persisted.staged.as_mut() {
            waiting.at_start = true;
        }
        self.save().map_err(|e| ErrorInfo::from_io("apply_failed", "could not note the update for the next start", &e))?;
        let _ = self.machine.apply(Event::ApplyStarted);
        Ok(Applied { applying: true, to_version: staged.version, relaunched: false })
    }

    pub fn apply_at_start(&mut self, attached: bool) -> Result<Option<Applied>, ErrorInfo> {
        let automatic = self.persisted.settings.automatic;
        match self.ready_build().ok().filter(|staged| automatic || staged.at_start) {
            Some(staged) => self.install(staged, None, attached).map(Some),
            None => Ok(None),
        }
    }

    fn ready_build(&self) -> Result<Staged, ErrorInfo> {
        if !self.config.install.self_update {
            return Err(ErrorInfo::new("managed", self.config.install.command.clone().unwrap_or_default()));
        }
        let ready = self.machine.staged.clone().filter(|_| self.machine.can_apply());
        ready.ok_or_else(|| ErrorInfo::said("apply_failed", "No update is ready to install."))
    }

    fn install(&mut self, staged: Staged, after_pid: Option<u32>, attached: bool) -> Result<Applied, ErrorInfo> {
        let installed = self.config.install.installed_path.clone().ok_or_else(unknown_place)?;
        let ledger = Ledger::new(&installed);
        let _lock = match ledger.lock(LOCK_WAIT) {
            Ok(lock) => lock,
            Err(e) => return Err(self.failed_apply(ErrorInfo::new("apply_failed", e.to_string()))),
        };
        let watch = Watch { installed: installed.clone(), after_pid, attached, words: self.config.relaunch_args.clone() };
        if stamp(staged.kind, &installed) != self.on_disk {
            return self.start_what_is_on_disk(&staged, &ledger, &watch);
        }
        if let Err(error) = apply::reverify(&staged) {
            return Err(self.drop_staged(&staged, error));
        }
        if let Err(error) = self.try_out(staged.kind, &staged.path, staged.build) {
            return Err(self.drop_staged(&staged, error));
        }
        let _ = apply::mark_healthy(&ledger, self.config.running.build);
        self.machine.apply(Event::ApplyStarted).map_err(|e| ErrorInfo::said("busy", e.to_string()))?;
        let previous = apply::previous_path(staged.kind, &installed);
        let transaction = Transaction {
            from_build: self.config.running.build,
            from_version: self.config.running.version.clone(),
            to_build: staged.build,
            to_version: staged.version.clone(),
            layout: staged.kind,
            installed_path: installed.clone(),
            staging_path: staged.path.clone(),
            previous_path: previous.clone(),
            started_at: self.now(),
            launches: 0,
            running: Default::default(),
            healthy: false,
            asked: false,
        };
        let msi = staged.kind == manifest::Kind::Msi;
        let swapped = apply::write_transaction(&ledger, &transaction)
            .map_err(|e| ErrorInfo::from_io("apply_failed", "could not write the transaction", &e))
            .and_then(|()| {
                if msi {
                    let finish = Finish {
                        wait_pid: orbweave_sys::process::current_pid(),
                        msi: staged.path.clone(),
                        sha256: staged.sha256.clone(),
                        installed: installed.clone(),
                        args: self.config.relaunch_args.clone(),
                    };
                    apply::windows::spawn_msi_helper(&self.config.store, &finish, &previous)
                } else {
                    apply::swap(staged.kind, &staged.path, &installed, &previous)
                }
            });
        if let Err(error) = swapped {
            let _ = apply::remove_path(&ledger.transaction_path());
            return Err(self.failed_apply(error));
        }
        if !msi {
            match (self.config.hand_over)(&transaction, &watch) {
                Ok(watcher) => self.watcher = watcher,
                Err(error) => {
                    let undone = apply::roll_back(&ledger, transaction);
                    self.persisted.block(staged.build);
                    return Err(self.drop_staged(&staged, undone.err().unwrap_or(error)));
                }
            }
        }
        self.persisted.staged = None;
        let _ = self.save();
        Ok(Applied { applying: true, to_version: staged.version, relaunched: true })
    }

    fn start_what_is_on_disk(&mut self, staged: &Staged, ledger: &Ledger, watch: &Watch) -> Result<Applied, ErrorInfo> {
        let started = match apply::read_transaction(ledger).filter(|transaction| !transaction.healthy) {
            Some(unproven) => (self.config.hand_over)(&unproven, watch).map(|watcher| self.watcher = watcher),
            None => {
                let how = Relaunch { after_pid: watch.after_pid, rolled_back: false, args: watch.words.clone() };
                apply::relaunch(&ledger.installed, staged.kind, &how)
            }
        };
        started.map_err(|error| self.failed_apply(error))?;
        let _ = self.machine.apply(Event::ApplyStarted);
        self.persisted.staged = None;
        let _ = self.save();
        Ok(Applied { applying: true, to_version: staged.version.clone(), relaunched: true })
    }

    pub fn note_rolled_back(&mut self) {
        let Some(ledger) = ledger(&self.config) else { return };
        let build = self.config.running.build;
        let Some(failed) = apply::read_history(&ledger).into_iter().rev().find(|t| !t.healthy && t.from_build == build) else { return };
        let (new, old) = (&failed.to_version, &failed.from_version);
        let words = if failed.asked {
            format!("orbweave went back from version {new} to {old}, as you asked. It will not install {new} again.")
        } else {
            format!("Version {new} did not work on this computer, so orbweave went back to {old}. It will not install {new} again.")
        };
        let _ = self.machine.apply(Event::Failed(ErrorInfo::said("rolled_back", words)));
    }

    pub fn rollback(&mut self, relaunch: bool) -> Result<RolledBack, ErrorInfo> {
        if !self.config.install.self_update {
            return Err(ErrorInfo::new("managed", self.config.install.command.clone().unwrap_or_default()));
        }
        let ledger = ledger(&self.config).ok_or_else(unknown_place)?;
        let _lock = ledger.lock(LOCK_WAIT).map_err(|e| ErrorInfo::new("apply_failed", e.to_string()))?;
        let running = self.config.running.build;
        let mut transaction = apply::read_transaction(&ledger)
            .filter(|t| t.to_build == running || t.launches == 0)
            .or_else(|| apply::read_history(&ledger).into_iter().rev().find(|t| t.healthy && t.to_build == running))
            .ok_or_else(|| ErrorInfo::said("apply_failed", "There is no earlier version to go back to."))?;
        if std::fs::symlink_metadata(&transaction.previous_path).is_err() {
            return Err(ErrorInfo::said("apply_failed", "The earlier version is no longer on this computer."));
        }
        let (installed, layout, blocked) = (transaction.installed_path.clone(), transaction.layout, transaction.to_build);
        let to_version = transaction.from_version.clone();
        transaction.asked = true;
        if let Err(error) = apply::roll_back(&ledger, transaction) {
            let _ = apply::remove_path(&ledger.transaction_path());
            return Err(error);
        }
        self.persisted.block(blocked);
        self.persisted.staged = None;
        self.machine.staged = None;
        let _ = self.save();
        if relaunch {
            let how = Relaunch {
                after_pid: Some(orbweave_sys::process::current_pid()),
                rolled_back: true,
                args: self.config.relaunch_args.clone(),
            };
            apply::relaunch(&installed, layout, &how)?;
        }
        Ok(RolledBack { rolling_back: true, to_version })
    }

    pub fn set_settings(&mut self, channel: Option<Channel>, automatic: Option<bool>) -> Settings {
        let before = self.persisted.settings;
        if let Some(channel) = channel {
            self.persisted.settings.channel = channel;
        }
        if let Some(automatic) = automatic {
            self.persisted.settings.automatic = automatic;
        }
        let after = self.persisted.settings;
        if after.channel != before.channel {
            self.machine.offer = None;
            self.machine.blocked = None;
            self.next_check_ms = Some(self.now_ms());
        } else if after.automatic && !before.automatic {
            self.schedule_first();
        }
        if !after.automatic && self.machine.phase == Phase::Available && self.machine.blocked.is_none() {
            self.machine.blocked = Some(BlockedReason::AutomaticOff);
        }
        let _ = self.save();
        after
    }

    pub fn background_check(&mut self) -> bool {
        if !self.due() {
            return false;
        }
        if self.network.metered() == Some(true) {
            let now = self.now_ms();
            self.next_check_ms = Some(schedule::after_success(now, &mut *self.random));
            return false;
        }
        self.check(CheckKind::Background);
        self.wants_download()
    }
}

fn offer(payload: &manifest::Payload, artifact: Option<manifest::Artifact>, required: bool, critical: bool) -> Offer {
    Offer {
        version: payload.version.clone(),
        build: payload.build,
        published_at: payload.published_at,
        notes_url: payload.notes_url.clone(),
        critical,
        required,
        size: artifact.as_ref().map_or(0, |a| a.size),
        artifact,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Status,
    Check,
    Download { wait: bool },
    Apply { force: bool, relaunch: bool, caller: Option<String> },
    Rollback { relaunch: bool },
    SettingsGet,
    SettingsSet { channel: Option<Channel>, automatic: Option<bool> },
}

type Reply = Sender<Result<Value, String>>;

enum Message {
    Call(Call, Reply),
    Progress(u64, Option<u64>),
    Downloaded(Result<PathBuf, ErrorInfo>),
    Shutdown,
}

pub struct Updater {
    sender: Sender<Message>,
    worker: Option<JoinHandle<()>>,
}

fn json<T: Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

struct Worker {
    core: Core,
    host: Arc<dyn Host>,
    sender: Sender<Message>,
    cancel: Option<Arc<AtomicBool>>,
    waiters: Vec<Reply>,
    backlog: VecDeque<Message>,
}

impl Worker {
    fn emit(&self) {
        self.host.emit(&self.core.status());
    }

    fn start_download(&mut self) -> Result<(), ErrorInfo> {
        if self.cancel.is_some() || self.core.has_latest_staged() {
            return Ok(());
        }
        let job = self.core.begin_download()?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let transport = self.core.transport.clone();
        let sender = self.sender.clone();
        std::thread::Builder::new()
            .name("orbweave-update-download".into())
            .spawn(move || {
                let progress_sender = sender.clone();
                let result = job.run(
                    &*transport,
                    &mut |received, total| {
                        let _ = progress_sender.send(Message::Progress(received, total));
                    },
                    &cancel,
                );
                let _ = sender.send(Message::Downloaded(result));
            })
            .map_err(|e| ErrorInfo::new("network", format!("could not start the download: {e}")))?;
        Ok(())
    }

    fn check(&mut self, receiver: &Receiver<Message>) -> Status {
        let status = self.core.check(CheckKind::Manual);
        while let Ok(message) = receiver.try_recv() {
            match message {
                Message::Call(Call::Check, reply) => {
                    let _ = reply.send(Ok(status.to_value()));
                }
                other => self.backlog.push_back(other),
            }
        }
        if self.core.wants_download() {
            let _ = self.start_download();
        }
        self.emit();
        self.core.status()
    }

    fn call(&mut self, call: Call, reply: Reply, receiver: &Receiver<Message>) {
        let answer = match call {
            Call::Status => Ok(self.core.status().to_value()),
            Call::Check => Ok(self.check(receiver).to_value()),
            Call::Download { .. } if self.cancel.is_none() && self.core.has_latest_staged() => Ok(self.core.status().to_value()),
            Call::Download { wait } => match self.start_download() {
                Ok(()) if wait && self.cancel.is_some() => {
                    self.waiters.push(reply);
                    self.emit();
                    return;
                }
                Ok(()) => {
                    self.emit();
                    Ok(self.core.status().to_value())
                }
                Err(e) => Err(e.to_string()),
            },
            Call::Apply { force, relaunch, caller } => {
                let busy = self.host.agents_busy(caller.as_deref());
                let result = self.core.apply(force, busy, relaunch);
                self.emit();
                result.map_err(|e| e.to_string()).and_then(|applied| json(&applied))
            }
            Call::Rollback { relaunch } => {
                let result = self.core.rollback(relaunch);
                self.emit();
                result.map_err(|e| e.to_string()).and_then(|r| json(&r))
            }
            Call::SettingsGet => json(&self.core.settings()),
            Call::SettingsSet { channel, automatic } => {
                let settings = self.core.set_settings(channel, automatic);
                self.emit();
                json(&settings)
            }
        };
        let _ = reply.send(answer);
    }

    fn handle(&mut self, message: Message, receiver: &Receiver<Message>) -> bool {
        match message {
            Message::Call(call, reply) => self.call(call, reply, receiver),
            Message::Progress(received, total) => {
                self.core.progress(received, total);
                self.emit();
            }
            Message::Downloaded(result) => {
                self.cancel = None;
                let status = self.core.finish_download(result);
                for waiter in self.waiters.drain(..) {
                    let _ = waiter.send(Ok(status.to_value()));
                }
                self.emit();
            }
            Message::Shutdown => return false,
        }
        true
    }

    fn run(mut self, receiver: Receiver<Message>) {
        self.emit();
        loop {
            let message = if let Some(message) = self.backlog.pop_front() {
                message
            } else {
                let wait = self
                    .core
                    .next_check_ms()
                    .map(|at| Duration::from_millis((at - self.core.now_ms()).max(0) as u64))
                    .unwrap_or(IDLE_WAKE)
                    .min(IDLE_WAKE);
                match receiver.recv_timeout(wait) {
                    Ok(message) => message,
                    Err(RecvTimeoutError::Timeout) => {
                        if self.cancel.is_none() && self.core.machine.phase != Phase::Checking && self.core.due() {
                            let start = self.core.background_check();
                            if start {
                                let _ = self.start_download();
                            }
                            self.emit();
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            };
            if !self.handle(message, &receiver) {
                break;
            }
        }
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Updater {
    pub fn start(core: Core, host: Arc<dyn Host>) -> Updater {
        let (sender, receiver) = channel();
        let worker = Worker { core, host, sender: sender.clone(), cancel: None, waiters: Vec::new(), backlog: VecDeque::new() };
        let handle = std::thread::Builder::new().name("orbweave-update".into()).spawn(move || worker.run(receiver)).ok();
        Updater { sender, worker: handle }
    }

    pub fn call(&self, call: Call) -> Result<Value, String> {
        let (reply, answer) = channel();
        self.sender.send(Message::Call(call, reply)).map_err(|_| "the updater has stopped".to_string())?;
        answer.recv().map_err(|_| "the updater has stopped".to_string())?
    }

    pub fn shutdown(mut self) {
        let _ = self.sender.send(Message::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Updater {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
