use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use orbweave_backup::Error as BackupError;
use orbweave_backup::bundle::read_header;
use orbweave_backup::sync as shared_file;
use orbweave_backup::targets::devices::{Device, this_device};
use orbweave_backup::targets::{Target, shared_name};
use orbweave_core::sync::{self, DAY_MS, Document, Entries, KEEP_DELETED_MS, MAX_AHEAD_MS, Replica, Shared};
use orbweave_core::{Settings, State};
use orbweave_platform::App;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use orbweave_sys::crypto::CryptoError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::backup::{self, NO_KEY_YET, keychain_service};
use super::jobs::background;
use super::{Spec, field, settings, spaces, text};
use crate::browser::timers::TimerId;
use crate::browser::{Browser, persist};
use crate::command::{Caller, Command, Ctx, Responder, Surface};
use crate::commands::browse::{bookmarks, engines, shortcuts, window};
use crate::error::{CommandError, ErrorCode, Failure};

const DELAY: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(15 * 60);
const LONGEST_RETRY: Duration = Duration::from_secs(6 * 60 * 60);
const REFRESH_MS: i64 = 30 * DAY_MS;
const NAMED_AT_MOST: usize = 5;
const FILE: &str = "sync.json";
const SYNC_ACCOUNT: &str = "sync-key";
const NEEDS_CODE: &str =
    "the shared settings are encrypted with another machine's key; enter that machine's recovery code under Backups in settings";
const IDLE: &str = "it has not been used for 90 days";
const LOCKED: &str = "the file is encrypted with another key; enter that machine's recovery code under Backups in settings";
const WRONG_DATE: &str = "the date on this computer looks wrong, so nothing was synced; set the right date and time, then sync again";
const WRONG_CODE: &str = "that recovery code does not open the settings shared by another machine";
const LOCAL_TARGET: &str = "backups stay on this computer; choose a folder, a cloud drive or GitHub as the destination to sync settings";
const OFF: &str = "settings sync is off; the person can turn on Sync settings under Backups in settings";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Seen {
    id: String,
    os: String,
    written_ms: Option<i64>,
    problem: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Sent {
    target: String,
    print: String,
    at_ms: i64,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Notice {
    text: String,
    at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    replica: Replica,
    sent: Option<Sent>,
    last_sync_ms: Option<i64>,
    last_error: Option<String>,
    needs_code: bool,
    devices: Vec<Seen>,
    arrived: Vec<String>,
    notice: Option<Notice>,
}

#[derive(Default)]
pub struct Sync {
    saved: Saved,
    device: Option<Device>,
    policy: Option<String>,
    timer: Option<TimerId>,
    running: bool,
    again: bool,
    waiting: Vec<Waiting>,
    ahead_of_disk: bool,
    failures: u32,
    look_again: bool,
}

struct Waiting {
    responder: Responder,
    human: bool,
}

struct Trouble {
    failure: Failure,
    needs_code: bool,
}

impl From<Failure> for Trouble {
    fn from(failure: Failure) -> Self {
        Trouble { failure, needs_code: false }
    }
}

fn needs_human(message: impl Into<String>) -> Failure {
    Failure::Command(CommandError::new(ErrorCode::NeedsHuman, message).with_hint("ask_human"))
}

fn needs_code(message: &str) -> Trouble {
    Trouble { failure: needs_human(message), needs_code: true }
}

#[derive(Default)]
struct Peer {
    seen: Seen,
    shared: Option<Shared>,
    locked: bool,
    opened_by: Option<usize>,
    copy: bool,
}

struct Round {
    policy: String,
    target: Target,
    device: Device,
    joining: bool,
    clock_ms: i64,
    sent_sha256: String,
    sealed: bool,
    password: Option<String>,
    may_create_key: bool,
    commands: HashSet<String>,
}

struct Gathered {
    peers: Vec<Peer>,
    own_file: bool,
    key: Option<String>,
    recovery: Option<String>,
}

fn sync_shape() -> Shape {
    Shape::object(vec![
        Field::required("on", "Whether settings sync is turned on", Shape::Bool),
        Field::required("target", "Where the shared files are kept", Shape::string()),
        Field::required("running", "Whether a sync is running now", Shape::Bool),
        Field::optional("lastSyncMs", "When settings last synced, in ms since the epoch", Shape::integer()),
        Field::optional("lastError", "Why the last sync failed", Shape::string()),
        Field::optional("notice", "What the last sync replaced or removed here", Shape::string()),
        Field::optional("noticeMs", "When that happened, in ms since the epoch", Shape::integer()),
        Field::required("needsCode", "Whether the recovery code of another machine is needed", Shape::Bool),
        Field::required(
            "devices",
            "Machines that share settings here",
            Shape::array(Shape::object(vec![
                Field::required("id", "Device id", Shape::string()),
                Field::required("os", "Operating system, when known", Shape::string()),
                Field::required("thisDevice", "Whether it is this machine", Shape::Bool),
                Field::optional("writtenMs", "When it last shared a change", Shape::integer()),
                Field::optional("problem", "Why its file was skipped", Shape::string()),
            ])),
        ),
        Field::required("boostsOff", "Boosts that came from another machine and are still off", Shape::array(Shape::string())),
    ])
}

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: "backup.status",
                title: "Backup status",
                summary: "Show the last backup and the state of settings sync: last sync, machines and last error",
                when_to_use: "Use to check whether backups and settings sync are working",
                group: "backup",
                cli: &["backup", "status"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![
                    Field::required("auto", "Whether the interval backup is on", Shape::Bool),
                    Field::optional("lastBackupMs", "When the default target last got a backup, in ms since the epoch", Shape::integer()),
                    Field::optional("lastError", "Why the last interval backup failed", Shape::string()),
                    Field::required("sync", "Settings sync", sync_shape()),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "Check backups and sync", args: "{}", cli: "backup status" }],
            }
            .build(),
            |ctx, _args, responder| {
                let policy = &ctx.browser.settings.backup;
                responder.ok(json!({
                    "auto": policy.auto,
                    "lastBackupMs": policy.last_backup_ms,
                    "lastError": ctx.browser.data.schedules.auto_error(),
                    "sync": status(ctx.browser),
                }));
            },
        )
        .with_text(status_lines),
        Command::new(
            Spec {
                id: "backup.sync",
                title: "Sync settings now",
                summary: "Share this machine's settings and Space layout and take over newer changes from the others",
                when_to_use: "Use when a change made on another machine is wanted now; sync also runs by itself after a change and at start",
                group: "backup",
                cli: &["backup", "sync"],
                positionals: &[],
                params: vec![Field::optional(
                    "password",
                    "Recovery code of another machine, needed once when its files are encrypted",
                    Shape::string(),
                )],
                output: Shape::object(vec![
                    Field::required("sync", "Settings sync", sync_shape()),
                    Field::optional("recoveryCode", "Shown once when a new keychain key was made", Shape::string()),
                ]),
                permission: Permission::Manage,
                effects: Effects::WRITE,
                examples: &[Example { summary: "Sync now", args: "{}", cli: "backup sync" }],
            }
            .build(),
            run,
        )
        .with_text(|value| {
            let mut lines = status_lines(value);
            if !field(value, "recoveryCode").is_empty() {
                lines.push_str(&format!("\nrecovery code: {} (save it, it is shown once)", field(value, "recoveryCode")));
            }
            lines
        }),
    ]
}

pub fn status(browser: &Browser) -> Value {
    let sync = &browser.data.sync;
    let on = browser.settings.backup.sync_settings;
    let this = sync.device.iter().filter(|_| on).map(|device| {
        let at = sync.saved.sent.as_ref().map(|sent| sent.at_ms);
        json!({ "id": device.id, "os": device.os, "thisDevice": true, "writtenMs": at })
    });
    let others =
        sync.saved.devices.iter().filter(|_| on).map(
            |seen| json!({ "id": seen.id, "os": seen.os, "thisDevice": false, "writtenMs": seen.written_ms, "problem": seen.problem }),
        );
    let off = |name: &&String| browser.settings.boosts.iter().any(|boost| boost.name == **name && !boost.enabled);
    json!({
        "on": on,
        "target": Target::from_setting(&browser.settings.backup.target).to_string(),
        "running": sync.running,
        "lastSyncMs": sync.saved.last_sync_ms,
        "lastError": sync.saved.last_error.as_ref().filter(|_| on),
        "notice": sync.saved.notice.as_ref().filter(|_| on).map(|notice| &notice.text),
        "noticeMs": sync.saved.notice.as_ref().filter(|_| on).map(|notice| notice.at_ms),
        "needsCode": on && sync.saved.needs_code,
        "devices": this.chain(others).collect::<Vec<Value>>(),
        "boostsOff": sync.saved.arrived.iter().filter(off).collect::<Vec<_>>(),
    })
}

fn status_lines(value: &Value) -> String {
    let sync = &value["sync"];
    let time = |value: &Value| value.as_i64().map_or_else(|| "never".to_owned(), backup::format_ms);
    let mut lines = Vec::new();
    if value.get("auto").is_some() {
        lines.push(format!("last backup: {}", time(&value["lastBackupMs"])));
    }
    if let Some(error) = value["lastError"].as_str() {
        lines.push(format!("last backup failed: {error}"));
    }
    if sync["on"] != json!(true) {
        lines.push("settings sync: off".to_owned());
        return lines.join("\n");
    }
    lines.push(format!("settings sync: on, {}, last sync {}", field(sync, "target"), time(&sync["lastSyncMs"])));
    if let Some(error) = sync["lastError"].as_str() {
        lines.push(format!("last error: {error}"));
    }
    if let Some(notice) = sync["notice"].as_str() {
        lines.push(format!("{}: {notice}", time(&sync["noticeMs"])));
    }
    for device in sync["devices"].as_array().into_iter().flatten() {
        let this = if device["thisDevice"] == json!(true) { " (this machine)" } else { "" };
        let problem = device["problem"].as_str().map(|problem| format!(", skipped: {problem}")).unwrap_or_default();
        lines.push(format!("{} {}{this}, shared {}{problem}", field(device, "id"), field(device, "os"), time(&device["writtenMs"])));
    }
    let boosts: Vec<&str> = sync["boostsOff"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !boosts.is_empty() {
        lines.push(format!("Boosts from another machine, off until turned on: {}", boosts.join(", ")));
    }
    lines.join("\n")
}

fn policy_print(settings: &Settings) -> String {
    format!("{} {}", Target::from_setting(&settings.backup.target), settings.backup.encrypt)
}

fn store(browser: &mut Browser) {
    if !browser.data.sync.ahead_of_disk {
        let saved = browser.data.sync.saved.clone();
        browser.persist.save_later("the sync state", move |store| store.save(FILE, &saved));
    }
    browser.windows.mark_dirty();
}

fn turn_on(browser: &mut Browser) -> bool {
    if browser.data.sync.device.is_some() {
        return true;
    }
    match this_device() {
        Ok(device) => browser.data.sync.device = Some(device),
        Err(error) => browser.data.sync.saved.last_error = Some(error.to_string()),
    }
    browser.data.sync.device.is_some()
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    let loaded = browser.persist.store().load(FILE, |_| true);
    if let Some(trouble) = loaded.trouble("shared settings") {
        browser.persist.report(trouble);
    }
    browser.data.sync.saved = loaded.into_inner();
    let replica = &browser.data.sync.saved.replica;
    let behind = browser.persist.went_back() && replica.joined && !replica.lost(&browser.state);
    if behind && browser.settings.backup.sync_settings {
        if let Err(error) = take_over(browser, app) {
            eprintln!("orbweave: taking the shared settings back failed: {error}");
        }
        persist::save(browser);
    }
    noticed(browser);
}

pub fn noticed(browser: &mut Browser) {
    if crate::bench::enabled() || browser.persist.unsaved() {
        return;
    }
    let was_ahead = std::mem::take(&mut browser.data.sync.ahead_of_disk);
    if !browser.settings.backup.sync_settings {
        browser.data.sync.policy = None;
        if let Some(timer) = browser.data.sync.timer.take() {
            browser.timers.cancel(timer);
        }
        if browser.data.sync.saved.replica.joined || !browser.data.sync.saved.devices.is_empty() {
            let mut replica = std::mem::take(&mut browser.data.sync.saved.replica);
            replica.leave();
            browser.data.sync.saved = Saved { replica, ..Saved::default() };
            store(browser);
        }
        return;
    }
    if !turn_on(browser) {
        return;
    }
    let print = policy_print(&browser.settings);
    let moved = browser.data.sync.policy.replace(print.clone()).as_ref() != Some(&print);
    let changed = observe(browser);
    if changed || was_ahead {
        store(browser);
    }
    if changed || moved {
        browser.data.sync.failures = 0;
        schedule(browser, DELAY);
    }
}

fn observe(browser: &mut Browser) -> bool {
    let Some(device) = browser.data.sync.device.as_ref().map(|device| device.id.clone()) else {
        return false;
    };
    browser.data.sync.saved.replica.observe(&browser.settings, &browser.state, orbweave_sys::now_ms(), &device)
}

fn retry_delay(failures: u32) -> Duration {
    RETRY.saturating_mul(1 << failures.saturating_sub(1).min(5)).min(LONGEST_RETRY)
}

fn schedule(browser: &mut Browser, delay: Duration) {
    if browser.data.sync.running {
        browser.data.sync.again = true;
        return;
    }
    if let Some(timer) = browser.data.sync.timer.take() {
        browser.timers.cancel(timer);
    }
    let timer = browser.timers.after(
        delay,
        Box::new(|browser, _app| {
            browser.data.sync.timer = None;
            begin(browser, None, false);
        }),
    );
    browser.data.sync.timer = Some(timer);
}

fn run(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let policy = &ctx.browser.settings.backup;
    if let Err(error) = backup::guard_agent(ctx.caller, policy, &Target::from_setting(&policy.target), &args) {
        return responder.fail(error);
    }
    if !policy.sync_settings {
        return responder.fail(CommandError::new(ErrorCode::NeedsHuman, OFF).with_hint("ask_human"));
    }
    let human = !ctx.caller.is_agent();
    let password = text(&args, "password").map(|code| code.trim().to_owned());
    if ctx.browser.data.sync.running {
        if password.is_some() {
            return responder.fail(CommandError::new(ErrorCode::LeaseConflict, "a sync is running now").with_hint("backup_status"));
        }
        ctx.browser.data.sync.waiting.push(Waiting { responder, human });
        return;
    }
    ctx.browser.data.sync.waiting.push(Waiting { responder, human });
    begin(ctx.browser, password, human);
}

fn begin(browser: &mut Browser, password: Option<String>, may_create_key: bool) {
    if browser.data.sync.running || !browser.settings.backup.sync_settings {
        return;
    }
    turn_on(browser);
    let Some(device) = browser.data.sync.device.clone() else {
        let message = browser.data.sync.saved.last_error.clone().unwrap_or_default();
        return finish(browser, Err(Failure::Internal(message).into()));
    };
    let target = Target::from_setting(&browser.settings.backup.target);
    if target == Target::Local {
        return finish(browser, Err(needs_human(LOCAL_TARGET).into()));
    }
    let now = orbweave_sys::now_ms();
    let saved = &browser.data.sync.saved;
    let joining = !saved.replica.joined || long_away(saved, now);
    let sent_sha256 = saved.sent.as_ref().map(|sent| sent.sha256.clone()).unwrap_or_default();
    let clock_ms = saved.replica.clock.wall;
    if let Some(timer) = browser.data.sync.timer.take() {
        browser.timers.cancel(timer);
    }
    browser.data.sync.running = true;
    browser.windows.mark_dirty();
    let round = Round {
        policy: policy_print(&browser.settings),
        sealed: browser.settings.backup.encrypt || target.always_sealed(),
        joining,
        clock_ms,
        sent_sha256,
        commands: known_shortcuts(browser),
        target,
        device,
        password,
        may_create_key,
    };
    background(
        browser,
        "sync-read",
        move || {
            let gathered = gather(&round, orbweave_sys::now_ms());
            (round, gathered)
        },
        |browser, app, (round, gathered)| match gathered {
            Ok(gathered) => apply(browser, app, round, gathered),
            Err(trouble) => finish(browser, Err(trouble)),
        },
    );
}

fn long_away(saved: &Saved, now: i64) -> bool {
    saved.last_sync_ms.is_some_and(|last| last < now - KEEP_DELETED_MS)
}

fn known_shortcuts(browser: &Browser) -> HashSet<String> {
    let bindings = shortcuts::defaults().into_iter().map(|binding| binding.key);
    bindings.chain(browser.catalogue.registry.commands().map(|spec| spec.id.to_owned())).collect()
}

fn stored_keys() -> Result<Vec<String>, String> {
    let shared = orbweave_sys::keychain::get(&keychain_service(), SYNC_ACCOUNT).map_err(|error| error.to_string())?;
    let mut keys: Vec<String> = shared.map(|secret| String::from_utf8_lossy(&secret).into_owned()).into_iter().collect();
    keys.extend(backup::bundle_key()?.filter(|key| !keys.contains(key)));
    Ok(keys)
}

fn gather(round: &Round, now: i64) -> Result<Gathered, Trouble> {
    let scratch = backup::scratch_dir("sync");
    let gathered = gather_in(round, &scratch, now, stored_keys);
    let _ = std::fs::remove_dir_all(&scratch);
    gathered
}

fn gather_in(round: &Round, scratch: &Path, now: i64, stored_keys: fn() -> Result<Vec<String>, String>) -> Result<Gathered, Trouble> {
    let destination = backup::destination_for(&round.target)?;
    let files = destination.read_shared(scratch).map_err(|error| backup::backup_failure(&error))?;
    let own_file = files.iter().any(|(id, file)| *id == round.device.id && file.as_ref().is_ok_and(|path| is_as_sent(path, round)));
    let others = files.iter().any(|(id, _)| *id != round.device.id);
    let sealed_file =
        |file: &Result<PathBuf, BackupError>| file.as_ref().is_ok_and(|path| read_header(path).is_ok_and(|header| header.sealed));
    let mut recovery = None;
    let mut keys: Vec<String> = round.password.iter().cloned().collect();
    if round.sealed || files.iter().any(|(_, file)| sealed_file(file)) {
        match stored_keys() {
            Ok(stored) => {
                recovery = backup::untold_code().filter(|code| round.may_create_key && stored.contains(code));
                keys.extend(stored);
            }
            Err(error) if round.sealed && keys.is_empty() => return Err(needs_human(error).into()),
            Err(_) => {}
        }
    }
    if round.sealed && keys.is_empty() {
        if others {
            return Err(needs_code(NEEDS_CODE));
        }
        if !round.may_create_key {
            return Err(needs_human(NO_KEY_YET).into());
        }
        let made = backup::writing_key(None, true, true).map_err(needs_human)?;
        keys.extend(made.password);
        recovery = made.recovery;
    }
    let read = files
        .into_iter()
        .filter(|(id, _)| round.joining || *id != round.device.id || !own_file)
        .map(|(id, file)| read_peer(&id, file, &keys, round, now));
    let mut peers = one_per_machine(read);
    if round.joining {
        leave_out_idle(&mut peers);
    }
    let own = |peer: &&Peer| peer.seen.id == round.device.id;
    let others: Vec<&Peer> = peers.iter().filter(|peer| !own(peer)).collect();
    let problem = |wanted: &str| others.iter().any(|peer| peer.seen.problem.as_deref() == Some(wanted));
    if round.clock_ms > now + MAX_AHEAD_MS && problem(sync::CLOCK_AHEAD) {
        return Err(needs_human(WRONG_DATE).into());
    }
    let opened = others.iter().any(|peer| peer.shared.is_some());
    if let Some(password) = &round.password {
        if !others.iter().any(|peer| peer.shared.is_some() && peer.opened_by.is_none_or(|key| key == 0)) {
            return Err(needs_code(WRONG_CODE));
        }
        orbweave_sys::keychain::set(&keychain_service(), SYNC_ACCOUNT, password.as_bytes())
            .map_err(|error| needs_human(error.to_string()))?;
    }
    if round.joining && !opened {
        if others.iter().any(|peer| peer.locked) {
            return Err(needs_code(NEEDS_CODE));
        }
        if let Some(peer) = others.iter().find(|peer| peer.seen.problem.as_deref() != Some(IDLE)) {
            return Err(needs_human(none_readable(peer)).into());
        }
    }
    Ok(Gathered { peers, own_file, key: keys.into_iter().next().filter(|_| round.sealed), recovery })
}

fn none_readable(peer: &Peer) -> String {
    let problem = peer.seen.problem.as_deref().unwrap_or_default();
    format!(
        "the settings shared by your other machines cannot be read yet, so nothing was changed here ({}: {problem}); it is tried again by itself, and if this machine never comes back, delete its file from the sync folder",
        shared_name(&peer.seen.id)
    )
}

fn is_as_sent(path: &Path, round: &Round) -> bool {
    path.file_name().is_some_and(|name| name.to_str() == Some(&shared_name(&round.device.id)))
        && std::fs::read(path).is_ok_and(|bytes| hex_of(&bytes) == round.sent_sha256)
}

fn hex_of(bytes: &[u8]) -> String {
    orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(bytes))
}

fn one_per_machine(read: impl Iterator<Item = Peer>) -> Vec<Peer> {
    let mut peers: Vec<Peer> = Vec::new();
    for peer in read {
        let known = peers.iter_mut().find(|known| known.seen.id == peer.seen.id);
        match (known, peer.shared) {
            (None, None) if peer.copy => {}
            (None, shared) => peers.push(Peer { shared, ..peer }),
            (Some(_), None) => {}
            (Some(known), Some(more)) => match &mut known.shared {
                Some(shared) => {
                    sync::merge(&mut shared.entries, &more.entries);
                    known.seen.written_ms = known.seen.written_ms.max(peer.seen.written_ms);
                }
                None => *known = Peer { shared: Some(more), ..peer },
            },
        }
    }
    peers
}

fn leave_out_idle(peers: &mut [Peer]) {
    let newest = peers.iter().filter(|peer| peer.shared.is_some()).filter_map(|peer| peer.seen.written_ms).max().unwrap_or_default();
    for peer in peers.iter_mut().filter(|peer| peer.seen.written_ms.is_some_and(|written| written < newest - KEEP_DELETED_MS)) {
        peer.shared = None;
        peer.seen.problem = Some(IDLE.into());
    }
}

fn open_with(path: &Path, keys: &[String], sealed: bool) -> Result<(Vec<u8>, Option<usize>), BackupError> {
    if !read_header(path)?.sealed {
        return Ok((shared_file::read(path, None, sealed)?, None));
    }
    let mut refused = BackupError::PasswordRequired;
    for (at, key) in keys.iter().enumerate() {
        match shared_file::read(path, Some(key), sealed) {
            Ok(bytes) => return Ok((bytes, Some(at))),
            Err(error) if is_locked(&error) => refused = error,
            Err(error) => return Err(error),
        }
    }
    Err(refused)
}

fn read_peer(id: &str, file: Result<PathBuf, BackupError>, keys: &[String], round: &Round, now: i64) -> Peer {
    let copy = file.as_ref().is_ok_and(|path| path.file_name().is_some_and(|name| name.to_str() != Some(&shared_name(id))));
    let skipped = |problem: String, locked: bool| Peer {
        seen: Seen { id: id.to_owned(), problem: Some(problem), ..Seen::default() },
        locked,
        copy,
        ..Peer::default()
    };
    let (bytes, opened_by) = match file.and_then(|path| open_with(&path, keys, round.sealed)) {
        Ok(opened) => opened,
        Err(error) => return skipped(plain_problem(&error), is_locked(&error)),
    };
    let mut document = match Document::decode(&bytes, id, now) {
        Ok(document) => document,
        Err(problem) => return skipped(problem, false),
    };
    let mut seen = Seen { id: id.to_owned(), os: known_os(&document.os), written_ms: Some(document.written_ms), problem: None };
    if !round.joining && document.written_ms < now - KEEP_DELETED_MS {
        seen.problem = Some(IDLE.into());
        return Peer { seen, copy, ..Peer::default() };
    }
    let (entries, refused) = checked(document.entries, &round.commands);
    if refused > 0 {
        seen.problem = Some(format!("{refused} of its values were not valid and were left out"));
    }
    document.entries = entries;
    Peer { seen, shared: Some(document.into_shared()), opened_by, copy, locked: false }
}

fn known_os(os: &str) -> String {
    ["macos", "windows", "linux"].into_iter().find(|known| *known == os).unwrap_or("unknown").to_owned()
}

fn is_locked(error: &BackupError) -> bool {
    matches!(error, BackupError::PasswordRequired | BackupError::Crypto(CryptoError::WrongPassword))
}

fn plain_problem(error: &BackupError) -> String {
    match error {
        error if is_locked(error) => LOCKED.into(),
        BackupError::Unsupported(_) => {
            "the file comes from a newer orbweave, so update this one, or from a system whose encryption this one cannot read".into()
        }
        BackupError::Format(message) if message.starts_with("the file") => message.clone(),
        BackupError::Io(error) if error.kind() != ErrorKind::UnexpectedEof => format!("the file could not be read: {error}"),
        BackupError::Format(_) | BackupError::Crypto(_) | BackupError::Io(_) => "the file is damaged or incomplete".into(),
        other => other.to_string(),
    }
}

fn checked(entries: Entries, commands: &HashSet<String>) -> (Entries, usize) {
    let mut refused = 0;
    let kept = entries
        .into_iter()
        .filter(|(key, entry)| {
            let known = sync::known_key(key) && key.strip_prefix("shortcut/").is_none_or(|command| commands.contains(command));
            let good = match &entry.value {
                Some(value) => sync::valid(key, value) && usable(key, value),
                None => !key.starts_with("setting/"),
            };
            refused += usize::from(known && !good);
            known && good
        })
        .collect();
    (kept, refused)
}

fn usable(key: &str, value: &Value) -> bool {
    let (kind, name) = key.split_once('/').unwrap_or_default();
    match kind {
        "setting" => settings::write(&Settings::default(), name, value.clone()).is_ok_and(|(_, kept)| kept == *value),
        "engine" => {
            engines::valid_keyword(name)
                && engines::valid_template(field(value, "url"))
                && value["suggest_url"].as_str().is_none_or(engines::valid_template)
        }
        "shortcut" => value.as_str().is_some_and(|chord| chord.is_empty() || shortcuts::parse_chord(&sync::native_chord(chord)).is_ok()),
        "boost" => {
            engines::domain_of(field(value, "domain")) == field(value, "domain")
                && !(field(value, "css").trim().is_empty() && field(value, "js").trim().is_empty())
        }
        "space" if name.contains("/folder/") => value["color"].as_str().is_none_or(|color| bookmarks::COLORS.contains(&color)),
        _ => true,
    }
}

fn apply(browser: &mut Browser, app: &mut App, round: Round, gathered: Gathered) {
    if !browser.settings.backup.sync_settings || policy_print(&browser.settings) != round.policy {
        browser.data.sync.again = browser.settings.backup.sync_settings;
        return finish(browser, Err(needs_human("the backup settings changed while a sync was running").into()));
    }
    let Gathered { peers, own_file, key, recovery } = gathered;
    let locked = peers.iter().any(|peer| peer.locked);
    let (seen, shared): (Vec<Seen>, Vec<Option<Shared>>) = peers.into_iter().map(|peer| (peer.seen, peer.shared)).unzip();
    let shared: Vec<Shared> = shared.into_iter().flatten().collect();
    let new_problem = remember_devices(&mut browser.data.sync.saved, seen, &round.device.id);
    browser.data.sync.look_again = new_problem && !locked;
    browser.data.sync.saved.needs_code = locked;
    let now = orbweave_sys::now_ms();
    let replaced = absorb(&mut browser.data.sync.saved, &browser.settings, &browser.state, &shared, now, &round.device.id);
    let removed = match take_over(browser, app) {
        Ok(removed) => removed,
        Err(message) => return finish(browser, Err(Failure::Internal(message).into())),
    };
    let notices: Vec<String> = replaced.into_iter().chain(removed).collect();
    if !notices.is_empty() {
        let text = notices.join(" ");
        window::toast(browser, app, &text);
        browser.data.sync.saved.notice = Some(Notice { text, at_ms: now });
    }
    browser.data.sync.ahead_of_disk = browser.persist.unsaved();
    persist::save(browser);
    observe(browser);
    store(browser);
    publish(browser, round, own_file, key, recovery);
}

fn named(mut names: Vec<String>) -> String {
    let more = names.len().saturating_sub(NAMED_AT_MOST);
    names.truncate(NAMED_AT_MOST);
    let listed = names.join(", ");
    if more == 0 { listed } else { format!("{listed} and {more} more") }
}

fn absorb(saved: &mut Saved, settings: &Settings, state: &State, shared: &[Shared], now: i64, device: &str) -> Option<String> {
    let joining = !saved.replica.joined;
    if long_away(saved, now) && saved.replica.joined {
        let last = saved.last_sync_ms.unwrap_or_default();
        saved.replica.observe(settings, state, now, device);
        saved.replica.leave_all_but_own_since(last, device);
    }
    saved.replica.observe(settings, state, now, device);
    let clashes = saved.replica.clashes(settings, state, shared, device);
    saved.replica.absorb(settings, state, shared, now, device);
    if clashes.is_empty() {
        return None;
    }
    Some(if joining {
        format!("Your other machines already share other values, and they were taken over here: {}.", named(clashes))
    } else {
        format!("Changed on two machines at once, and the newest change was kept: {}.", named(clashes))
    })
}

fn remember_devices(saved: &mut Saved, seen: Vec<Seen>, own: &str) -> bool {
    let old = std::mem::take(&mut saved.devices);
    let known = |seen: &Seen| old.iter().any(|old| old.id == seen.id && old.problem == seen.problem);
    let new_problem =
        seen.iter().any(|seen| seen.id != own && seen.problem.as_deref().is_some_and(|problem| problem != IDLE) && !known(seen));
    saved.devices = seen
        .into_iter()
        .filter(|seen| seen.id != own)
        .map(|seen| match old.iter().find(|old| old.id == seen.id) {
            Some(old) if seen.os.is_empty() => Seen { os: old.os.clone(), written_ms: old.written_ms, ..seen },
            _ => seen,
        })
        .collect();
    new_problem
}

fn take_over(browser: &mut Browser, app: &mut App) -> Result<Option<String>, String> {
    let replica = &browser.data.sync.saved.replica;
    let (rebuilt, arrived) = sync::rebuild_settings(&browser.settings, &replica.spaces, &replica.entries)?;
    if rebuilt != browser.settings {
        let caller = Caller::Human(Surface::Handoff);
        settings::applied(&mut Ctx { app, browser, caller: &caller }, rebuilt);
    }
    if !arrived.is_empty() {
        let names = arrived.join(", ");
        window::toast(browser, app, &format!("Boosts from another machine are off until you turn them on: {names}"));
        let known = &mut browser.data.sync.saved.arrived;
        known.retain(|name| !arrived.contains(name));
        known.extend(arrived);
    }
    let mut in_use: HashSet<String> = browser.tabs.live_ids().into_iter().collect();
    in_use.extend(browser.windows.list.iter().filter_map(|window| window.active_tab.clone()));
    let tabs = &mut browser.tabs;
    let replica = &browser.data.sync.saved.replica;
    let rebuilt =
        sync::rebuild_state(&mut browser.state, &replica.spaces, &replica.entries, &mut || tabs.next_id(), &|tab| in_use.contains(tab));
    for tab in &rebuilt.dropped_tabs {
        browser.state.forget_in_splits(tab);
        browser.agents.forget_tab(tab);
        browser.events.emit("tab.closed", json!({ "tab": tab }));
    }
    let removed: Vec<String> = browser
        .state
        .spaces
        .iter()
        .filter(|space| rebuilt.removed_spaces.contains(&space.id))
        .filter(|space| browser.data.sync.saved.replica.deleted(&space.id))
        .map(|space| space.name.clone())
        .collect();
    for space in &rebuilt.removed_spaces {
        remove_space(browser, app, space);
    }
    if rebuilt.changed || !rebuilt.removed_spaces.is_empty() {
        browser.changed();
    }
    let what = if removed.len() == 1 { "This Space was" } else { "These Spaces were" };
    Ok((!removed.is_empty())
        .then(|| format!("{what} deleted on another machine, and the open tabs are in the archive: {}.", named(removed))))
}

fn remove_space(browser: &mut Browser, app: &mut App, id: &str) {
    let Some(position) = browser.state.spaces.iter().position(|space| space.id == id).filter(|_| browser.state.spaces.len() > 1) else {
        return;
    };
    let store = browser.space_store(id);
    if browser.state.active_space == id {
        let next = if position + 1 < browser.state.spaces.len() { position + 1 } else { position - 1 };
        let next = browser.state.spaces[next].id.clone();
        spaces::switch_to(browser, app, &next);
    }
    let tabs: Vec<String> = browser.state.spaces[position].tabs().iter().map(|tab| tab.id.clone()).collect();
    for tab in &tabs {
        let _ = browser.close_tab(app, tab);
    }
    browser.state.closed.retain(|entry| entry.space_id != id);
    browser.state.remove_space(id);
    crate::commands::browse::translate::clear(browser, id);
    crate::commands::env::bounce::on_space_removed(browser);
    browser.events.emit("space.deleted", json!({ "space": id }));
    if let Some(store) = store {
        app.clear_store(store, Box::new(|_app, _cleared| {}));
    }
}

fn publish(browser: &mut Browser, round: Round, own_file: bool, key: Option<String>, recovery: Option<String>) {
    let now = orbweave_sys::now_ms();
    let entries = browser.data.sync.saved.replica.entries.clone();
    let print = print_of(&entries, key.as_deref());
    let target = round.target.to_string();
    let current = |sent: &Sent| sent.target == target && sent.print == print && (now - REFRESH_MS..=now).contains(&sent.at_ms);
    if own_file && recovery.is_none() && browser.data.sync.saved.sent.as_ref().is_some_and(current) {
        return finish(browser, Ok(recovery));
    }
    let document = Document {
        format: sync::FORMAT,
        device: round.device.id.clone(),
        os: round.device.os.clone(),
        written_ms: now,
        entries,
        heard: browser.data.sync.saved.replica.heard.clone(),
    };
    background(
        browser,
        "sync-write",
        move || send(&round, &document, key),
        move |browser, app, sent: Result<String, Failure>| match sent {
            Ok(sha256) => {
                browser.data.sync.saved.sent = Some(Sent { target, print, at_ms: now, sha256 });
                if recovery.is_some() {
                    backup::code_was_told();
                    if !browser.data.sync.waiting.iter().any(|waiting| waiting.human) {
                        window::toast(browser, app, backup::NEW_CODE);
                    }
                }
                finish(browser, Ok(recovery));
            }
            Err(failure) => finish(browser, Err(failure.into())),
        },
    );
}

fn print_of(entries: &Entries, key: Option<&str>) -> String {
    let text = json!([entries, key.map(|key| orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(key.as_bytes())))]).to_string();
    orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(text.as_bytes()))
}

fn send(round: &Round, document: &Document, key: Option<String>) -> Result<String, Failure> {
    let bytes = document.encode().map_err(|error| Failure::Command(CommandError::new(ErrorCode::ResourceLimit, error)))?;
    let scratch = backup::scratch_dir("sync");
    let file = scratch.join(shared_name(&round.device.id));
    let sent = shared_file::write(&file, bytes, key)
        .map_err(|error| backup::backup_failure(&error))
        .and_then(|()| backup::destination_for(&round.target))
        .and_then(|destination| {
            let written = std::fs::read(&file).map_err(|error| backup::backup_failure(&error.into()))?;
            destination.write_shared(&round.device.id, &file).map_err(|error| backup::backup_failure(&error))?;
            Ok(hex_of(&written))
        });
    let _ = std::fs::remove_dir_all(&scratch);
    sent
}

pub fn plain(failure: &Failure) -> String {
    match failure {
        Failure::Command(error) => error.message.clone(),
        other => other.line(),
    }
}

fn finish(browser: &mut Browser, outcome: Result<Option<String>, Trouble>) {
    browser.data.sync.running = false;
    let saved = &mut browser.data.sync.saved;
    saved.last_error = outcome.as_ref().err().map(|trouble| plain(&trouble.failure));
    let look_again = std::mem::take(&mut browser.data.sync.look_again);
    match &outcome {
        Ok(_) => {
            saved.last_sync_ms = Some(orbweave_sys::now_ms());
            browser.data.sync.failures = 0;
            browser.events.emit("backup.synced", json!({}));
        }
        Err(trouble) => {
            saved.needs_code = trouble.needs_code;
            browser.data.sync.failures += 1;
        }
    }
    let retry = match &outcome {
        Ok(_) => look_again,
        Err(trouble) => !trouble.needs_code && Target::from_setting(&browser.settings.backup.target) != Target::Local,
    };
    if retry && browser.data.sync.device.is_some() && !browser.data.sync.again {
        schedule(browser, retry_delay(browser.data.sync.failures));
    }
    store(browser);
    let sync = status(browser);
    for Waiting { responder, human } in std::mem::take(&mut browser.data.sync.waiting) {
        responder.send(match &outcome {
            Ok(Some(code)) if human => Ok(json!({ "sync": sync, "recoveryCode": code })),
            Ok(_) => Ok(json!({ "sync": sync })),
            Err(trouble) => Err(trouble.failure.clone()),
        });
    }
    if std::mem::take(&mut browser.data.sync.again) {
        schedule(browser, DELAY);
    }
}

#[cfg(test)]
mod tests {
    use orbweave_core::settings::NamedTarget;
    use orbweave_core::settings_page::{CardEntry, PasskeyEntry, VaultEntry};
    use orbweave_core::sync::{Entry, Snapshot, Stamp};
    use orbweave_core::{BackupTarget, Section, Tab};

    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn round(root: &Path, id: &str) -> Round {
        Round {
            policy: String::new(),
            target: Target::Folder(root.to_path_buf()),
            device: Device { id: id.into(), os: "linux".into() },
            joining: false,
            clock_ms: 0,
            sent_sha256: String::new(),
            sealed: false,
            password: None,
            may_create_key: false,
            commands: ["mute".to_owned()].into(),
        }
    }

    fn no_keys() -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn entry(value: Value) -> Entry {
        Entry { stamp: Stamp { wall: NOW, count: 0, device: "machine-b".into() }, value: Some(value) }
    }

    fn document(id: &str, entries: Entries) -> Document {
        Document { format: sync::FORMAT, device: id.into(), os: "macos".into(), written_ms: NOW, entries, heard: sync::Heard::new() }
    }

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-sync-round-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(dir.join("sync")).unwrap();
        dir
    }

    #[test]
    fn what_this_build_shares_by_default_passes_its_own_checks() {
        for (key, value) in Snapshot::defaults().values {
            assert!(sync::valid(&key, &value) && usable(&key, &value), "{key} {value}");
        }
    }

    #[test]
    fn values_from_another_machine_pass_the_checks_of_the_settings_commands() {
        let entries: Entries = [
            ("setting/tabs.max_awake_tabs", json!(6)),
            ("setting/appearance.mode", json!("purple")),
            ("setting/tabs.lazy_restore", json!("sometimes")),
            ("setting/agents.enabled", json!(true)),
            ("engine/docs", json!({ "name": "Docs", "url": "https://docs.test/?q=%s" })),
            ("engine/bad", json!({ "name": "Docs", "url": "https://docs.test/" })),
            ("shortcut/mute", json!("Mod+Shift+Y")),
            ("shortcut/brand.new", json!("Mod+Shift+Y")),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), entry(value)))
        .collect();
        let (kept, refused) = checked(entries, &["mute".to_owned()].into());
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["engine/docs", "setting/tabs.max_awake_tabs", "shortcut/mute"]);
        assert_eq!(refused, 3, "unknown names are left to newer builds and not counted");
        assert!(!usable("shortcut/mute", &json!("Y")));
        assert!(!usable(&sync::boost_key("a"), &json!({ "name": "a", "domain": "https://Example.com/x", "css": "a{}", "js": "" })));
        assert!(!usable("space/s_1/folder/x", &json!({ "name": "a", "color": "url(x)" })));
    }

    #[test]
    fn files_that_cannot_be_used_are_skipped_with_a_plain_message() {
        let root = temp();
        let dir = root.join("sync");
        let write = |id: &str, document: &Document, password: Option<&str>| {
            shared_file::write(&dir.join(shared_name(id)), document.encode().unwrap(), password.map(str::to_owned)).unwrap();
        };
        let good: Entries = [("setting/tabs.max_awake_tabs".to_owned(), entry(json!(6)))].into();
        write("machine-good", &document("machine-good", good.clone()), None);
        write("machine-newer", &Document { format: 2, ..document("machine-newer", good.clone()) }, None);
        write("machine-other", &document("machine-good", good.clone()), None);
        write("machine-ahead", &Document { written_ms: NOW + 3 * DAY_MS, ..document("machine-ahead", good.clone()) }, None);
        write("machine-idle", &Document { written_ms: NOW - 91 * DAY_MS, ..document("machine-idle", good.clone()) }, None);
        write("machine-short", &document("machine-short", good.clone()), None);
        let short = dir.join("machine-short.json");
        let bytes = std::fs::read(&short).unwrap();
        std::fs::write(&short, &bytes[..bytes.len() / 2]).unwrap();
        std::fs::write(dir.join("machine-noise.json"), b"{\"settings\":{}}").unwrap();
        let gathered = gather_in(&round(&root, "machine-self"), &root.join("scratch"), NOW, no_keys).ok().unwrap();
        assert!(!gathered.own_file && gathered.key.is_none());
        let problem = |id: &str| {
            let peer = gathered.peers.iter().find(|peer| peer.seen.id == id).unwrap();
            assert_eq!(peer.shared.is_some(), id == "machine-good", "{id}");
            peer.seen.problem.clone().unwrap_or_default()
        };
        assert_eq!(problem("machine-good"), "");
        assert!(problem("machine-newer").contains("newer"));
        assert!(problem("machine-other").contains("another machine"));
        assert!(problem("machine-ahead").contains("clock"));
        assert!(problem("machine-idle").contains("90 days"));
        assert_eq!(problem("machine-short"), "the file is damaged or incomplete");
        assert_eq!(problem("machine-noise"), "the file is damaged or incomplete");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_wrong_recovery_code_is_refused_before_it_is_kept() {
        let root = temp();
        let bytes = document("machine-b", Entries::new()).encode().unwrap();
        shared_file::write(&root.join("sync/machine-b.json"), bytes, Some("right".into())).unwrap();
        let wrong = Round { sealed: true, password: Some("wrong".into()), ..round(&root, "machine-a") };
        let trouble = gather_in(&wrong, &root.join("scratch"), NOW, no_keys).err().unwrap();
        assert!(trouble.needs_code);
        assert_eq!(plain(&trouble.failure), WRONG_CODE);
        let locked = read_peer("machine-b", Ok(root.join("sync/machine-b.json")), &["other".into()], &wrong, NOW);
        assert!(locked.locked && locked.seen.problem.unwrap().contains("enter that machine's recovery code"));
        let keys = ["other".to_owned(), "right".to_owned()];
        let peer = read_peer("machine-b", Ok(root.join("sync/machine-b.json")), &keys, &wrong, NOW);
        assert!(peer.shared.is_some() && peer.opened_by == Some(1), "every key this machine knows is tried");
        let changed = document("machine-d", Entries::new()).encode().unwrap();
        shared_file::write(&root.join("sync/machine-d.json"), changed, Some("changed".into())).unwrap();
        for peer in one_per_machine(["machine-b", "machine-d"].into_iter().map(|id| {
            let path = root.join("sync").join(shared_name(id));
            read_peer(id, Ok(path), &keys, &wrong, NOW)
        })) {
            assert_eq!((peer.locked, peer.shared.is_some()), (peer.seen.id == "machine-d", peer.seen.id == "machine-b"));
        }
        let plain_file = document("machine-c", Entries::new()).encode().unwrap();
        shared_file::write(&root.join("sync/machine-c.json"), plain_file, None).unwrap();
        let peer = read_peer("machine-c", Ok(root.join("sync/machine-c.json")), &keys, &wrong, NOW);
        assert!(peer.shared.is_none() && peer.seen.problem.unwrap().contains("not encrypted"));
        std::fs::remove_dir_all(root).unwrap();
    }

    struct Machine {
        id: String,
        root: PathBuf,
        saved: Saved,
        settings: Settings,
        state: State,
        tabs: u64,
        written: Vec<Vec<u8>>,
    }

    impl Machine {
        fn new(cloud: &Path, id: &str) -> Machine {
            let root = cloud.join(id);
            std::fs::create_dir_all(root.join("sync")).unwrap();
            Machine {
                id: id.into(),
                root,
                saved: Saved::default(),
                settings: Settings::default(),
                state: State::default(),
                tabs: 0,
                written: Vec::new(),
            }
        }

        fn file(&self) -> PathBuf {
            self.root.join("sync").join(shared_name(&self.id))
        }

        fn pins(&self) -> Vec<String> {
            let work = self.state.spaces.iter().find(|space| space.name == "Work").unwrap();
            work.tabs().iter().map(|tab| tab.pinned_url.clone().unwrap()).collect()
        }

        fn pin(&mut self, url: &str) {
            self.tabs += 1;
            let mut tab = Tab::new(url);
            tab.id = format!("t{}", self.tabs);
            let work = self.state.spaces.iter().find(|space| space.name == "Work").unwrap().id.clone();
            self.state.open_tab(&work, tab, Section::Pinned, None, None).unwrap();
        }

        fn unpin(&mut self, url: &str) {
            let work = self.state.spaces.iter().find(|space| space.name == "Work").unwrap();
            let tab = work.tabs().iter().find(|tab| tab.pinned_url.as_deref() == Some(url)).unwrap().id.clone();
            self.state.remove_tab(&tab, false).unwrap();
        }

        fn observe(&mut self, now: i64) {
            self.saved.replica.observe(&self.settings, &self.state, now, &self.id);
        }

        fn sync(&mut self, now: i64) -> Result<Option<String>, String> {
            self.observe(now);
            let sent = self.saved.sent.clone().unwrap_or_default();
            let round = Round {
                joining: !self.saved.replica.joined || long_away(&self.saved, now),
                clock_ms: self.saved.replica.clock.wall,
                sent_sha256: sent.sha256,
                ..round(&self.root, &self.id)
            };
            let scratch = self.root.join(format!("scratch-{:x}", orbweave_sys::random_u64()));
            let gathered = gather_in(&round, &scratch, now, no_keys).map_err(|trouble| plain(&trouble.failure))?;
            let (seen, shared): (Vec<Seen>, Vec<Option<Shared>>) = gathered.peers.into_iter().map(|peer| (peer.seen, peer.shared)).unzip();
            let shared: Vec<Shared> = shared.into_iter().flatten().collect();
            remember_devices(&mut self.saved, seen, &self.id);
            let notice = absorb(&mut self.saved, &self.settings, &self.state, &shared, now, &self.id);
            let replica = &self.saved.replica;
            self.settings = sync::rebuild_settings(&self.settings, &replica.spaces, &replica.entries).unwrap().0;
            let tabs = &mut self.tabs;
            let mut next = || {
                *tabs += 1;
                format!("t{tabs}")
            };
            let rebuilt = sync::rebuild_state(&mut self.state, &replica.spaces, &replica.entries, &mut next, &|_| false);
            for space in rebuilt.removed_spaces {
                self.state.remove_space(&space);
            }
            self.observe(now);
            let print = print_of(&self.saved.replica.entries, None);
            if !gathered.own_file || sent.print != print {
                let entries = self.saved.replica.entries.clone();
                let heard = self.saved.replica.heard.clone();
                let document = Document { written_ms: now, heard, ..document(&self.id, entries) };
                let sha256 = send(&round, &document, None).map_err(|failure| plain(&failure))?;
                self.saved.sent = Some(Sent { target: String::new(), print, at_ms: now, sha256 });
                self.written.push(std::fs::read(self.file()).unwrap());
            }
            self.saved.last_sync_ms = Some(now);
            Ok(notice)
        }
    }

    fn deliver(machines: &[Machine]) {
        for from in machines.iter().filter(|machine| !machine.written.is_empty()) {
            for to in machines {
                std::fs::write(to.root.join("sync").join(shared_name(&from.id)), from.written.last().unwrap()).unwrap();
            }
        }
    }

    fn agree(machines: &mut [Machine], now: i64) {
        for turn in 0..3 {
            for at in 0..machines.len() {
                deliver(machines);
                machines[at].sync(now + turn).unwrap();
            }
        }
        for machine in &machines[1..] {
            assert_eq!(machine.saved.replica.entries, machines[0].saved.replica.entries);
            assert_eq!(machine.pins(), machines[0].pins());
            assert_eq!(machine.settings, machines[0].settings);
        }
    }

    #[test]
    fn files_that_arrive_late_cut_short_out_of_order_or_renamed_lose_and_double_nothing() {
        for seed in 1..25u64 {
            let cloud = temp();
            let mut at = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |below: usize| {
                at ^= at << 13;
                at ^= at >> 7;
                at ^= at << 17;
                (at % below as u64) as usize
            };
            let mut machines: Vec<Machine> = ["machine-a", "machine-b", "machine-c"].map(|id| Machine::new(&cloud, id)).into();
            let hours = [0, 9, -8];
            let (mut added, mut removed) = (Vec::new(), Vec::new());
            for step in 0..45i64 {
                let who = next(3);
                let now = NOW + step * 60_000 + hours[who] * 3_600_000;
                match next(6) {
                    0 | 1 => {
                        let url = format!("https://p{step}.test/");
                        machines[who].pin(&url);
                        added.push(url);
                    }
                    2 if machines[who].saved.replica.joined => {
                        if let Some(url) = machines[who].pins().first().cloned() {
                            machines[who].unpin(&url);
                            removed.push(url);
                        }
                    }
                    3 => {
                        let _ = machines[who].sync(now);
                    }
                    _ => {
                        let (from, to) = (&machines[who], &machines[(who + 1 + next(2)) % 3]);
                        let Some(newest) = from.written.last() else { continue };
                        let dir = to.root.join("sync");
                        let (name, bytes) = match next(4) {
                            0 => (shared_name(&from.id), newest[..next(newest.len())].to_vec()),
                            1 => (shared_name(&from.id), from.written[next(from.written.len())].clone()),
                            2 => (format!("{} (conflicted copy {step}).json", from.id), newest.clone()),
                            _ => (shared_name(&from.id), newest.clone()),
                        };
                        std::fs::write(dir.join(name), bytes).unwrap();
                    }
                }
                machines[who].observe(now);
            }
            agree(&mut machines, NOW + DAY_MS / 2);
            let pins = machines[0].pins();
            assert_eq!(pins.iter().collect::<HashSet<_>>().len(), pins.len(), "seed {seed}: doubled {pins:?}");
            for url in added {
                assert_eq!(pins.contains(&url), !removed.contains(&url), "seed {seed}: {url}");
            }
            std::fs::remove_dir_all(cloud).unwrap();
        }
    }

    #[test]
    fn a_machine_that_joins_waits_for_files_that_are_still_arriving() {
        let cloud = temp();
        let mut machines: Vec<Machine> = ["machine-a", "machine-b"].map(|id| Machine::new(&cloud, id)).into();
        machines[0].settings.tabs.max_awake_tabs = 4;
        machines[0].pin("https://one.test/");
        machines[0].sync(NOW).unwrap();
        machines[1].settings.tabs.max_awake_tabs = 9;
        let arriving = machines[1].root.join("sync/machine-a.json");
        std::fs::write(&arriving, &machines[0].written[0][..40]).unwrap();
        let said = machines[1].sync(NOW + 10).unwrap_err();
        assert!(said.contains("nothing was changed here") && said.contains("machine-a.json") && said.contains("by itself"), "{said}");
        assert!(!machines[1].saved.replica.joined && machines[1].written.is_empty() && machines[1].pins().is_empty());
        std::fs::remove_file(&arriving).unwrap();
        std::fs::write(machines[1].root.join("sync/.machine-a.json.icloud"), "x").unwrap();
        assert!(machines[1].sync(NOW + 20).unwrap_err().contains("not arrived from the cloud drive yet"));
        deliver(&machines);
        let said = machines[1].sync(NOW + 30).unwrap().unwrap();
        assert!(said.contains("were taken over here: max awake tabs."), "{said}");
        agree(&mut machines, NOW + 40);
        assert_eq!((machines[0].settings.tabs.max_awake_tabs, machines[1].pins()), (4, vec!["https://one.test/".to_owned()]));
        std::fs::remove_dir_all(cloud).unwrap();
    }

    #[test]
    fn a_change_made_on_both_machines_is_named_once() {
        let cloud = temp();
        let mut machines: Vec<Machine> = ["machine-a", "machine-b"].map(|id| Machine::new(&cloud, id)).into();
        agree(&mut machines, NOW);
        machines[0].settings.tabs.max_awake_tabs = 5;
        machines[1].settings.tabs.max_awake_tabs = 9;
        machines[0].observe(NOW + 100);
        machines[1].observe(NOW + 200);
        assert_eq!(machines[0].sync(NOW + 300), Ok(None));
        deliver(&machines);
        let said = Ok(Some("Changed on two machines at once, and the newest change was kept: max awake tabs.".to_owned()));
        assert_eq!(machines[1].sync(NOW + 310), said);
        deliver(&machines);
        assert_eq!((machines[0].sync(NOW + 330), machines[1].sync(NOW + 330)), (Ok(None), Ok(None)));
        assert_eq!(machines[0].settings.tabs.max_awake_tabs, 9);
        std::fs::remove_dir_all(cloud).unwrap();
    }

    #[test]
    fn a_file_put_back_to_an_older_version_is_written_again() {
        let cloud = temp();
        let mut machines: Vec<Machine> = ["machine-a", "machine-b"].map(|id| Machine::new(&cloud, id)).into();
        machines[0].pin("https://one.test/");
        machines[0].sync(NOW).unwrap();
        machines[0].pin("https://two.test/");
        machines[0].sync(NOW + 10).unwrap();
        std::fs::write(machines[0].file(), &machines[0].written[0]).unwrap();
        machines[0].sync(NOW + 20).unwrap();
        assert_eq!(machines[0].written.len(), 3);
        machines[0].sync(NOW + 30).unwrap();
        assert_eq!(machines[0].written.len(), 3, "nothing is written while nothing changed");
        agree(&mut machines, NOW + 40);
        assert_eq!(machines[1].pins().len(), 2);
        std::fs::remove_dir_all(cloud).unwrap();
    }

    #[test]
    fn a_wrong_date_on_this_computer_stops_the_sync_and_says_so() {
        let cloud = temp();
        let mut machines: Vec<Machine> = ["machine-a", "machine-b"].map(|id| Machine::new(&cloud, id)).into();
        machines[0].pin("https://one.test/");
        agree(&mut machines, NOW);
        machines[0].pin("https://two.test/");
        let before = machines[0].written.len();
        assert_eq!(machines[0].sync(NOW - 900 * DAY_MS), Err(WRONG_DATE.to_owned()));
        assert_eq!(machines[0].written.len(), before);
        agree(&mut machines, NOW + 50);
        assert_eq!(machines[1].pins().len(), 2);
        std::fs::remove_dir_all(cloud).unwrap();
    }

    #[test]
    fn a_machine_that_was_off_for_months_keeps_its_work_and_the_deletes_of_the_others() {
        let cloud = temp();
        let mut machines: Vec<Machine> = ["machine-a", "machine-b"].map(|id| Machine::new(&cloud, id)).into();
        for url in ["https://one.test/", "https://two.test/"] {
            machines[0].pin(url);
        }
        agree(&mut machines, NOW);
        machines[0].unpin("https://two.test/");
        machines[0].sync(NOW + DAY_MS).unwrap();
        machines[0].sync(NOW + 119 * DAY_MS).unwrap();
        machines[1].pin("https://three.test/");
        machines[0].pin("https://four.test/");
        machines[1].observe(NOW + 118 * DAY_MS);
        agree(&mut machines, NOW + 120 * DAY_MS);
        let mut pins = machines[1].pins();
        pins.sort();
        assert_eq!(pins, ["https://four.test/", "https://one.test/", "https://three.test/"]);
        std::fs::remove_dir_all(cloud).unwrap();
    }

    #[test]
    fn what_the_docs_promise_to_keep_here_is_in_no_written_byte() {
        let cloud = temp();
        let mut machine = Machine::new(&cloud, "machine-a");
        let secret = "KEEPHERE";
        let settings = &mut machine.settings;
        settings.general.downloads_dir = Some(format!("/home/ada/{secret}"));
        settings.general.user_agent = Some(secret.into());
        settings.general.new_tab_url = format!("file:///home/ada/{secret}.html");
        settings.privacy.shields_off = vec![format!("{secret}.test")];
        settings.page.never_save = vec![format!("{secret}.test")];
        settings.page.upload_roots = vec![format!("/{secret}")];
        settings.page.vault = vec![VaultEntry { origin: format!("https://{secret}.test"), username: secret.into(), ..Default::default() }];
        settings.page.cards = vec![CardEntry { name: secret.into(), last4: "4242".into(), ..Default::default() }];
        settings.page.passkeys = vec![PasskeyEntry { rp: format!("{secret}.test"), credential: secret.into(), ..Default::default() }];
        settings.page.profiles.insert(secret.into(), [("name".to_owned(), secret.to_owned())].into());
        settings.backup.targets = vec![NamedTarget { id: secret.into(), target: BackupTarget::Folder { path: format!("/{secret}") } }];
        machine.pin("https://shared.test/");
        for url in [
            format!("https://ada:{secret}@example.com/"),
            format!("https://example.com/?token={secret}"),
            format!("https://example.com/#access_token={secret}"),
            format!("file:///home/ada/{secret}"),
        ] {
            machine.pin(&url);
        }
        let work = machine.state.spaces.iter().find(|space| space.name == "Work").unwrap().id.clone();
        let today = machine.state.open_tab(&work, Tab::new(format!("https://today.test/{secret}")), Section::Today, None, None).unwrap();
        machine.state.archive_with(&today, 1, true);
        machine.state.space_mut(&work).unwrap().remember_permission(&format!("https://{secret}.test"), "camera", true);
        let private = machine.state.add_space(secret, "x");
        machine.state.space_mut(&private).unwrap().ephemeral = true;
        machine.state.open_tab(&private, Tab::new(format!("https://{secret}.test/")), Section::Pinned, None, None).unwrap();
        machine.sync(NOW).unwrap();
        let store_key = machine.state.space(&work).unwrap().store_key.to_string();
        for file in std::fs::read_dir(machine.root.join("sync")).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            let holds = |text: &str| bytes.windows(text.len()).any(|part| part == text.as_bytes());
            assert!(holds("https://shared.test/"), "the file can be searched");
            assert!(!holds(secret) && !holds(&store_key));
        }
        std::fs::remove_dir_all(cloud).unwrap();
    }

    #[test]
    fn failed_syncs_are_tried_again_less_and_less_often() {
        let minutes: Vec<u64> = [1, 2, 3, 6, 60].into_iter().map(|failures| retry_delay(failures).as_secs() / 60).collect();
        assert_eq!(minutes, [15, 30, 60, 360, 360]);
    }

    #[test]
    fn the_status_text_names_machines_errors_and_boosts() {
        let sync = json!({
            "on": true, "target": "folder:/x", "running": false, "lastSyncMs": NOW, "lastError": "no folder", "needsCode": false,
            "devices": [{ "id": "machine-a", "os": "linux", "thisDevice": true, "writtenMs": NOW }, { "id": "machine-b", "os": "", "thisDevice": false, "problem": "the file is too large" }],
            "boostsOff": ["Quiet"],
        });
        let text = status_lines(&json!({ "auto": true, "sync": sync }));
        for part in [
            "last backup: never",
            "folder:/x",
            "last error: no folder",
            "machine-a linux (this machine)",
            "skipped: the file is too large",
            "Quiet",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert_eq!(status_lines(&json!({ "sync": { "on": false } })), "settings sync: off");
    }
}
