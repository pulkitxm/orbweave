use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use orbweave_backup::Error as BackupError;
use orbweave_backup::bundle::read_header;
use orbweave_backup::sync as shared_file;
use orbweave_backup::targets::devices::{Device, this_device};
use orbweave_backup::targets::{Target, shared_name};
use orbweave_core::Settings;
use orbweave_core::sync::{self, DAY_MS, Document, Entries, KEEP_DELETED_MS, Replica};
use orbweave_platform::App;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use orbweave_sys::crypto::CryptoError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::backup::{self, KEYCHAIN_ACCOUNT, NO_KEY_YET, keychain_service};
use super::jobs::background;
use super::{Spec, field, settings, spaces, text};
use crate::browser::Browser;
use crate::browser::timers::TimerId;
use crate::command::{Caller, Command, Ctx, Responder, Surface};
use crate::commands::browse::{bookmarks, engines, shortcuts, window};
use crate::error::{CommandError, ErrorCode, Failure};

const DELAY: Duration = Duration::from_secs(3);
const REFRESH_MS: i64 = 30 * DAY_MS;
const FILE: &str = "sync.json";
const SYNC_ACCOUNT: &str = "sync-key";
const NEEDS_CODE: &str =
    "the shared settings are encrypted with another machine's key; enter that machine's recovery code under Backups in settings";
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

struct Peer {
    seen: Seen,
    entries: Option<Entries>,
    locked: bool,
}

struct Round {
    policy: String,
    target: Target,
    device: Device,
    joining: bool,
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
                    Field::optional("lastBackupMs", "When a backup last finished, in ms since the epoch", Shape::integer()),
                    Field::required("sync", "Settings sync", sync_shape()),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "Check backups and sync", args: "{}", cli: "backup status" }],
            }
            .build(),
            |ctx, _args, responder| {
                let policy = &ctx.browser.settings.backup;
                responder.ok(json!({ "auto": policy.auto, "lastBackupMs": policy.last_backup_ms, "sync": status(ctx.browser) }));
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
    if sync["on"] != json!(true) {
        lines.push("settings sync: off".to_owned());
        return lines.join("\n");
    }
    lines.push(format!("settings sync: on, {}, last sync {}", field(sync, "target"), time(&sync["lastSyncMs"])));
    if let Some(error) = sync["lastError"].as_str() {
        lines.push(format!("last error: {error}"));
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
    let path = browser.persist.dir().join(FILE);
    let written = serde_json::to_vec(&browser.data.sync.saved)
        .map_err(|error| error.to_string())
        .and_then(|bytes| orbweave_sys::paths::write_atomic(&path, &bytes).map_err(|error| error.to_string()));
    if let Err(error) = written {
        eprintln!("orbweave: saving the sync state failed: {error}");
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

pub fn on_start(browser: &mut Browser) {
    let path = browser.persist.dir().join(FILE);
    browser.data.sync.saved = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    noticed(browser);
}

pub fn noticed(browser: &mut Browser) {
    if crate::bench::enabled() {
        return;
    }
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
    if changed {
        store(browser);
    }
    if changed || moved {
        schedule(browser);
    }
}

fn observe(browser: &mut Browser) -> bool {
    let Some(device) = browser.data.sync.device.as_ref().map(|device| device.id.clone()) else {
        return false;
    };
    browser.data.sync.saved.replica.observe(&browser.settings, &browser.state, orbweave_sys::now_ms(), &device)
}

fn schedule(browser: &mut Browser) {
    if browser.data.sync.running {
        browser.data.sync.again = true;
        return;
    }
    if let Some(timer) = browser.data.sync.timer.take() {
        browser.timers.cancel(timer);
    }
    let timer = browser.timers.after(
        DELAY,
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
    let saved = &mut browser.data.sync.saved;
    if saved.last_sync_ms.is_some_and(|last| last < now - KEEP_DELETED_MS) {
        saved.replica.leave();
    }
    browser.data.sync.running = true;
    browser.windows.mark_dirty();
    let round = Round {
        policy: policy_print(&browser.settings),
        sealed: browser.settings.backup.encrypt || target.always_sealed(),
        joining: !browser.data.sync.saved.replica.joined,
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

fn known_shortcuts(browser: &Browser) -> HashSet<String> {
    let bindings = shortcuts::defaults().into_iter().map(|binding| binding.key);
    bindings.chain(browser.catalogue.registry.commands().map(|spec| spec.id.to_owned())).collect()
}

fn stored_key() -> Result<Option<String>, String> {
    let read = |account| orbweave_sys::keychain::get(&keychain_service(), account).map_err(|error| error.to_string());
    let secret = match read(SYNC_ACCOUNT)? {
        Some(secret) => Some(secret),
        None => read(KEYCHAIN_ACCOUNT)?,
    };
    Ok(secret.map(|secret| String::from_utf8_lossy(&secret).into_owned()))
}

fn gather(round: &Round, now: i64) -> Result<Gathered, Trouble> {
    let scratch = backup::scratch_dir("sync");
    let gathered = gather_in(round, &scratch, now);
    let _ = std::fs::remove_dir_all(&scratch);
    gathered
}

fn gather_in(round: &Round, scratch: &Path, now: i64) -> Result<Gathered, Trouble> {
    let destination = backup::destination_for(&round.target)?;
    let files = destination.read_shared(scratch).map_err(|error| backup::backup_failure(&error))?;
    let own_file = files.iter().any(|(id, _)| *id == round.device.id);
    let others = files.iter().any(|(id, _)| *id != round.device.id);
    let sealed_file =
        |file: &Result<PathBuf, BackupError>| file.as_ref().is_ok_and(|path| read_header(path).is_ok_and(|header| header.sealed));
    let mut recovery = None;
    let mut key = match &round.password {
        Some(password) => Some(password.clone()),
        None if !round.sealed && !files.iter().any(|(_, file)| sealed_file(file)) => None,
        None => match stored_key() {
            Ok(key) => key,
            Err(error) if round.sealed => return Err(needs_human(error).into()),
            Err(_) => None,
        },
    };
    if round.sealed && key.is_none() {
        if others {
            return Err(needs_code(NEEDS_CODE));
        }
        if !round.may_create_key {
            return Err(needs_human(NO_KEY_YET).into());
        }
        let made = backup::writing_key(None, true, true).map_err(needs_human)?;
        (key, recovery) = (made.password, made.recovery);
    }
    let peers: Vec<Peer> = files
        .into_iter()
        .filter(|(id, _)| round.joining || *id != round.device.id)
        .map(|(id, file)| read_peer(&id, file, key.as_deref(), round, now))
        .collect();
    let mut others = peers.iter().filter(|peer| peer.seen.id != round.device.id);
    let opened = others.clone().any(|peer| peer.entries.is_some());
    let locked = others.any(|peer| peer.locked);
    if let Some(password) = &round.password {
        if !opened {
            return Err(needs_code(WRONG_CODE));
        }
        orbweave_sys::keychain::set(&keychain_service(), SYNC_ACCOUNT, password.as_bytes())
            .map_err(|error| needs_human(error.to_string()))?;
    }
    if round.joining && locked && !opened {
        return Err(needs_code(NEEDS_CODE));
    }
    Ok(Gathered { peers, own_file, key: key.filter(|_| round.sealed), recovery })
}

fn read_peer(id: &str, file: Result<PathBuf, BackupError>, key: Option<&str>, round: &Round, now: i64) -> Peer {
    let skipped = |problem: String, locked: bool| Peer {
        seen: Seen { id: id.to_owned(), problem: Some(problem), ..Seen::default() },
        entries: None,
        locked,
    };
    let bytes = match file.and_then(|path| shared_file::read(&path, key, round.sealed)) {
        Ok(bytes) => bytes,
        Err(error) => return skipped(plain_problem(&error), is_locked(&error)),
    };
    let document = match Document::decode(&bytes, id, now) {
        Ok(document) => document,
        Err(problem) => return skipped(problem, false),
    };
    let mut seen = Seen { id: id.to_owned(), os: known_os(&document.os), written_ms: Some(document.written_ms), problem: None };
    if !round.joining && document.written_ms < now - KEEP_DELETED_MS {
        seen.problem = Some("it has not been used for 90 days".into());
        return Peer { seen, entries: None, locked: false };
    }
    let (entries, refused) = checked(document.entries, &round.commands);
    if refused > 0 {
        seen.problem = Some(format!("{refused} of its values were not valid and were left out"));
    }
    Peer { seen, entries: Some(entries), locked: false }
}

fn known_os(os: &str) -> String {
    ["macos", "windows", "linux"].into_iter().find(|known| *known == os).unwrap_or("unknown").to_owned()
}

fn is_locked(error: &BackupError) -> bool {
    matches!(error, BackupError::PasswordRequired | BackupError::Crypto(CryptoError::WrongPassword))
}

fn plain_problem(error: &BackupError) -> String {
    match error {
        error if is_locked(error) => "the file is encrypted with another key".into(),
        BackupError::Unsupported(_) => "the file comes from a newer orbweave or from a system whose encryption this one cannot read".into(),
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
        forget_unused_key(gathered.recovery);
        browser.data.sync.again = browser.settings.backup.sync_settings;
        return finish(browser, Err(needs_human("the backup settings changed while a sync was running").into()));
    }
    let Gathered { peers, own_file, key, recovery } = gathered;
    let (seen, entries): (Vec<Seen>, Vec<Option<Entries>>) = peers.into_iter().map(|peer| (peer.seen, peer.entries)).unzip();
    let entries: Vec<Entries> = entries.into_iter().flatten().collect();
    remember_devices(&mut browser.data.sync.saved, seen, &round.device.id);
    let now = orbweave_sys::now_ms();
    browser.data.sync.saved.replica.absorb(&browser.settings, &browser.state, &entries, now, &round.device.id);
    if let Err(message) = take_over(browser, app) {
        forget_unused_key(recovery);
        return finish(browser, Err(Failure::Internal(message).into()));
    }
    observe(browser);
    store(browser);
    publish(browser, round, own_file, key, recovery);
}

fn forget_unused_key(recovery: Option<String>) {
    if recovery.is_some() {
        let _ = orbweave_sys::keychain::delete(&keychain_service(), KEYCHAIN_ACCOUNT);
    }
}

fn remember_devices(saved: &mut Saved, seen: Vec<Seen>, own: &str) {
    let old = std::mem::take(&mut saved.devices);
    saved.devices = seen
        .into_iter()
        .filter(|seen| seen.id != own)
        .map(|seen| match old.iter().find(|old| old.id == seen.id) {
            Some(old) if seen.os.is_empty() => Seen { os: old.os.clone(), written_ms: old.written_ms, ..seen },
            _ => seen,
        })
        .collect();
}

fn take_over(browser: &mut Browser, app: &mut App) -> Result<(), String> {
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
    for space in &rebuilt.removed_spaces {
        remove_space(browser, app, space);
    }
    if rebuilt.changed || !rebuilt.removed_spaces.is_empty() {
        browser.changed();
    }
    Ok(())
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
    let current = |sent: &Sent| sent.target == target && sent.print == print && sent.at_ms > now - REFRESH_MS;
    if own_file && browser.data.sync.saved.sent.as_ref().is_some_and(current) {
        return finish(browser, Ok(recovery));
    }
    let document =
        Document { format: sync::FORMAT, device: round.device.id.clone(), os: round.device.os.clone(), written_ms: now, entries };
    background(
        browser,
        "sync-write",
        move || match send(&round, &document, key) {
            Ok(()) => Ok(recovery),
            Err(failure) => {
                forget_unused_key(recovery);
                Err(failure)
            }
        },
        move |browser, _app, sent: Result<Option<String>, Failure>| {
            let outcome = sent.map_err(Trouble::from);
            if outcome.is_ok() {
                browser.data.sync.saved.sent = Some(Sent { target, print, at_ms: now });
            }
            finish(browser, outcome);
        },
    );
}

fn print_of(entries: &Entries, key: Option<&str>) -> String {
    let text = json!([entries, key.map(|key| orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(key.as_bytes())))]).to_string();
    orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(text.as_bytes()))
}

fn send(round: &Round, document: &Document, key: Option<String>) -> Result<(), Failure> {
    let bytes = document.encode().map_err(|error| Failure::Command(CommandError::new(ErrorCode::ResourceLimit, error)))?;
    let scratch = backup::scratch_dir("sync");
    let file = scratch.join(shared_name(&round.device.id));
    let sent = shared_file::write(&file, bytes, key)
        .map_err(|error| backup::backup_failure(&error))
        .and_then(|()| backup::destination_for(&round.target))
        .and_then(|destination| destination.write_shared(&round.device.id, &file).map_err(|error| backup::backup_failure(&error)));
    let _ = std::fs::remove_dir_all(&scratch);
    sent
}

fn plain(failure: &Failure) -> String {
    match failure {
        Failure::Command(error) => error.message.clone(),
        other => other.line(),
    }
}

fn finish(browser: &mut Browser, outcome: Result<Option<String>, Trouble>) {
    browser.data.sync.running = false;
    let saved = &mut browser.data.sync.saved;
    saved.last_error = outcome.as_ref().err().map(|trouble| plain(&trouble.failure));
    saved.needs_code = outcome.as_ref().is_err_and(|trouble| trouble.needs_code);
    if outcome.is_ok() {
        saved.last_sync_ms = Some(orbweave_sys::now_ms());
        browser.events.emit("backup.synced", json!({}));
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
        schedule(browser);
    }
}

#[cfg(test)]
mod tests {
    use orbweave_core::sync::{Entry, Snapshot, Stamp};

    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn round(root: &Path, id: &str) -> Round {
        Round {
            policy: String::new(),
            target: Target::Folder(root.to_path_buf()),
            device: Device { id: id.into(), os: "linux".into() },
            joining: false,
            sealed: false,
            password: None,
            may_create_key: false,
            commands: ["mute".to_owned()].into(),
        }
    }

    fn entry(value: Value) -> Entry {
        Entry { stamp: Stamp { wall: NOW, count: 0, device: "machine-b".into() }, value: Some(value) }
    }

    fn document(id: &str, entries: Entries) -> Document {
        Document { format: sync::FORMAT, device: id.into(), os: "macos".into(), written_ms: NOW, entries }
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
        let gathered = gather_in(&round(&root, "machine-self"), &root.join("scratch"), NOW).ok().unwrap();
        assert!(!gathered.own_file && gathered.key.is_none());
        let problem = |id: &str| {
            let peer = gathered.peers.iter().find(|peer| peer.seen.id == id).unwrap();
            assert_eq!(peer.entries.is_some(), id == "machine-good", "{id}");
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
        let trouble = gather_in(&wrong, &root.join("scratch"), NOW).err().unwrap();
        assert!(trouble.needs_code);
        assert_eq!(plain(&trouble.failure), WRONG_CODE);
        let peer = read_peer("machine-b", Ok(root.join("sync/machine-b.json")), Some("right"), &wrong, NOW);
        assert!(peer.entries.is_some());
        let plain_file = document("machine-c", Entries::new()).encode().unwrap();
        shared_file::write(&root.join("sync/machine-c.json"), plain_file, None).unwrap();
        let peer = read_peer("machine-c", Ok(root.join("sync/machine-c.json")), Some("right"), &wrong, NOW);
        assert!(peer.entries.is_none() && peer.seen.problem.unwrap().contains("not encrypted"));
        std::fs::remove_dir_all(root).unwrap();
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
