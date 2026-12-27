use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use orbweave_backup::bundle::{Manifest, open_bundle, read_header};
use orbweave_backup::contents::{BackupInput, CookieRecord, SpaceCookies};
use orbweave_backup::restore::{Restored, restore};
use orbweave_backup::targets::{self, Destination, Env, FolderDestination, GitHub, SystemRunner, Target};
use orbweave_backup::{BackupOptions, Error as BackupError, run_backup};
use orbweave_core::history::Visit;
use orbweave_core::{AgentAccess, BackupPolicy, NamedTarget, Node, Settings, Space, State};
use orbweave_platform::{App, Cookie, Store};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use orbweave_sys::crypto::CryptoError;
use serde_json::{Value, json};

use super::jobs::background;
use super::{Spec, field, flag, invalid, list, text};
use crate::browser::{self, Browser, persist};
use crate::command::{Caller, Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Failure};

pub const KEYCHAIN_SERVICE: &str = "orbweave.backup";
pub const KEYCHAIN_SERVICE_ENV: &str = "ORBWEAVE_KEYCHAIN_SERVICE";
pub const KEYCHAIN_ACCOUNT: &str = "bundle-key";
pub const PRE_RESTORE_DIR: &str = "pre-restore";
pub const PRE_RESTORE_DAYS: i64 = 30;
pub const TARGET_KINDS: &[&str] = &["local", "folder", "icloud", "onedrive", "dropbox", "google-drive", "box", "github"];
const INCLUDES: &[&str] = &["sessions", "history", "site-data"];
static TURN: Mutex<()> = Mutex::new(());

fn target_flag(name: &'static str) -> Field {
    Field::optional(
        name,
        "Target id or spec: local, folder:<path>, icloud, onedrive, dropbox, google-drive, box or github",
        Shape::string(),
    )
}

fn password_flag() -> Field {
    Field::optional("password", "Backup password; defaults to the key kept in the OS keychain", Shape::string())
}

fn bundle_shape() -> Shape {
    Shape::object(vec![
        Field::required("name", "Bundle file name", Shape::string()),
        Field::required("createdMs", "When the bundle was made, in ms since the epoch", Shape::integer()),
        Field::optional("size", "Size in bytes when known", Shape::int_min(0)),
        Field::optional("device", "Machine that wrote the bundle, with --all-devices", Shape::string()),
    ])
}

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: "backup.run",
                title: "Back up now",
                summary: "Write an encrypted backup bundle to a target and prune old bundles there",
                when_to_use: "Use before risky changes or when the person asks for a backup; scheduled jobs call it too",
                group: "backup",
                cli: &["backup", "run"],
                positionals: &[],
                params: vec![
                    target_flag("target"),
                    Field::optional("schedule", "Run this backup schedule as it is set up; used by the OS scheduler job", Shape::string()),
                    Field::optional("space", "Back up the cookies of this Space only", Shape::string()),
                    Field::optional("include", "Extra parts: sessions, history, site-data", Shape::array(Shape::string())),
                    Field::optional("exclude", "Parts to leave out: sessions, history", Shape::array(Shape::string())),
                    password_flag(),
                ],
                output: Shape::object(vec![
                    Field::required("name", "Bundle written", Shape::string()),
                    Field::required("target", "Target spec", Shape::string()),
                    Field::required("destination", "Where the bundle went", Shape::string()),
                    Field::required("size", "Bundle contents in bytes", Shape::int_min(0)),
                    Field::required("sealed", "Whether the bundle is encrypted", Shape::Bool),
                    Field::required("key", "Key used: keychain, password or none", Shape::string()),
                    Field::required("spaces", "Spaces in the bundle", Shape::int_min(0)),
                    Field::required("cookies", "Cookies saved", Shape::int_min(0)),
                    Field::required("pruned", "Old bundles removed", Shape::array(Shape::string())),
                    Field::required("skipped", "Parts left out and why", Shape::array(Shape::Any)),
                    Field::optional("recoveryCode", "Shown once when a new keychain key was made", Shape::string()),
                    Field::optional("unchanged", "True when nothing changed since the last bundle, so none was written", Shape::Bool),
                ]),
                permission: Permission::Manage,
                effects: Effects::WRITE,
                examples: &[
                    Example { summary: "Back up to the default target", args: "{}", cli: "backup run" },
                    Example { summary: "Back up to iCloud Drive", args: r#"{"target":"icloud"}"#, cli: "backup run --target icloud" },
                ],
            }
            .build(),
            run,
        )
        .with_text(run_line),
        Command::new(
            Spec {
                id: "backup.list",
                title: "List backups",
                summary: "List the backup bundles on a target, newest first",
                when_to_use: "Use to pick a bundle to restore or verify",
                group: "backup",
                cli: &["backup", "list"],
                positionals: &[],
                params: vec![
                    target_flag("target"),
                    Field::optional("allDevices", "Also list bundles that other machines wrote to the same folder", Shape::Bool)
                        .with_default(json!(false)),
                ],
                output: Shape::object(vec![
                    Field::required("target", "Target spec", Shape::string()),
                    Field::required("bundles", "Bundles, newest first", Shape::array(bundle_shape())),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example {
                    summary: "List bundles in iCloud Drive",
                    args: r#"{"target":"icloud"}"#,
                    cli: "backup list --target icloud",
                }],
            }
            .build(),
            list_bundles,
        )
        .with_text(list_lines),
        Command::new(
            Spec {
                id: "backup.verify",
                title: "Verify backup",
                summary: "Decrypt a bundle and check every entry against its manifest without restoring",
                when_to_use: "Use to prove a backup can be restored, for example after moving it between machines",
                group: "backup",
                cli: &["backup", "verify"],
                positionals: &["bundle"],
                params: vec![
                    Field::required("bundle", "Bundle name, latest, or an absolute path to a bundle file", Shape::string()),
                    target_flag("target"),
                    password_flag(),
                ],
                output: Shape::object(vec![
                    Field::required("bundle", "Bundle checked", Shape::string()),
                    Field::required("ok", "Whether every entry matched", Shape::Bool),
                    Field::required("entries", "Entries checked", Shape::int_min(0)),
                    Field::required("sealed", "Whether the bundle is encrypted", Shape::Bool),
                    Field::required("createdMs", "When the bundle was made", Shape::integer()),
                    Field::required("os", "OS that wrote it", Shape::string()),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "Verify the newest bundle", args: r#"{"bundle":"latest"}"#, cli: "backup verify latest" }],
            }
            .build(),
            verify,
        )
        .with_text(|value| {
            format!("ok verified {} ({} entries)", field(value, "bundle"), value.get("entries").and_then(Value::as_u64).unwrap_or(0))
        }),
        Command::new(
            Spec {
                id: "backup.restore",
                title: "Restore backup",
                summary: "Restore the whole browser or one Space from a bundle, after a pre-restore backup",
                when_to_use: "Use when the person wants yesterday's layout or logins back; preview with dry run first",
                group: "backup",
                cli: &["backup", "restore"],
                positionals: &["bundle"],
                params: vec![
                    Field::required("bundle", "Bundle name, latest, or an absolute path to a bundle file", Shape::string()),
                    target_flag("target"),
                    Field::optional("space", "Restore only this Space, by id or name in the bundle", Shape::string()),
                    Field::optional("asNew", "Restore the Space next to the current one as a new Space", Shape::Bool)
                        .with_default(json!(false)),
                    Field::optional("replace", "Clear the Space's cookies and site data before restoring", Shape::Bool)
                        .with_default(json!(false)),
                    Field::optional("dryRun", "Show what would change without changing anything", Shape::Bool).with_default(json!(false)),
                    password_flag(),
                ],
                output: Shape::object(vec![
                    Field::required("bundle", "Bundle restored", Shape::string()),
                    Field::required("dryRun", "True when nothing was changed", Shape::Bool),
                    Field::required("scope", "whole or space", Shape::string()),
                    Field::required("spaces", "Spaces restored", Shape::array(Shape::string())),
                    Field::required("cookies", "Cookies written", Shape::int_min(0)),
                    Field::required("history", "Visits added to the history", Shape::int_min(0)),
                    Field::required("settings", "Whether settings were replaced", Shape::Bool),
                    Field::optional("undo", "Pre-restore bundle that undoes this restore", Shape::string()),
                    Field::optional("recoveryCode", "Shown once when a new keychain key was made for the undo bundle", Shape::string()),
                ]),
                permission: Permission::Sensitive,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[
                    Example {
                        summary: "Restore the newest iCloud backup",
                        args: r#"{"bundle":"latest","target":"icloud"}"#,
                        cli: "backup restore latest --target icloud",
                    },
                    Example {
                        summary: "Restore one Space as a new Space",
                        args: r#"{"bundle":"latest","space":"work","asNew":true}"#,
                        cli: "backup restore latest --space work --as-new",
                    },
                ],
            }
            .build(),
            restore_bundle,
        )
        .with_text(restore_line),
        Command::new(
            Spec {
                id: "backup.prune",
                title: "Prune backups",
                summary: "Delete old bundles on a target beyond the retention count",
                when_to_use: "Use when a target holds too many bundles; preview with dry run",
                group: "backup",
                cli: &["backup", "prune"],
                positionals: &[],
                params: vec![
                    target_flag("target"),
                    Field::optional("keep", "Bundles to keep; defaults to the backup.keep setting", Shape::int_min(1)),
                    Field::optional("dryRun", "List what would be deleted", Shape::Bool).with_default(json!(false)),
                ],
                output: Shape::object(vec![
                    Field::required("target", "Target spec", Shape::string()),
                    Field::required("removed", "Bundles deleted or that would be deleted", Shape::array(Shape::string())),
                    Field::required("kept", "Bundles kept", Shape::int_min(0)),
                    Field::required("dryRun", "True when nothing was deleted", Shape::Bool),
                ]),
                permission: Permission::Sensitive,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[Example { summary: "Preview pruning", args: r#"{"dryRun":true}"#, cli: "backup prune --dry-run" }],
            }
            .build(),
            prune,
        )
        .with_text(|value| {
            let removed = value.get("removed").and_then(Value::as_array).map_or(0, Vec::len);
            let verb = if value.get("dryRun").and_then(Value::as_bool) == Some(true) { "would remove" } else { "ok removed" };
            format!("{verb} {removed} bundles from {}", field(value, "target"))
        }),
        Command::new(
            Spec {
                id: "backup.targets",
                title: "Backup targets",
                summary: "List configured backup targets and the cloud folders found on this computer",
                when_to_use: "Use to see where backups can go before adding a target or a schedule",
                group: "backup",
                cli: &["backup", "targets"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![
                    Field::required("default", "Default target spec", Shape::string()),
                    Field::required("targets", "Configured targets", Shape::array(Shape::Any)),
                    Field::required("detected", "Cloud folders found on this computer", Shape::array(Shape::Any)),
                    Field::required("gh", "Whether the GitHub CLI was found", Shape::Bool),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "List targets", args: "{}", cli: "backup targets" }],
            }
            .build(),
            list_targets,
        )
        .with_text(targets_lines),
        Command::new(
            Spec {
                id: "backup.target.add",
                title: "Add backup target",
                summary: "Add a folder, cloud drive or private GitHub repository as a backup target",
                when_to_use: "Use when setting up backups; GitHub targets create a private repository if it is missing",
                group: "backup",
                cli: &["backup", "target", "add"],
                positionals: &["kind", "path"],
                params: vec![
                    Field::required("kind", "Kind of target", Shape::one_of(TARGET_KINDS)),
                    Field::optional("path", "Folder path for folder targets", Shape::formatted("path")),
                    Field::optional("repo", "owner/name for GitHub; defaults to <your login>/orbweave-backup", Shape::string()),
                    Field::optional("id", "Short name for the target; defaults to the kind", Shape::text(1, 32)),
                    Field::optional("default", "Make this the default target", Shape::Bool),
                ],
                output: target_shape(),
                permission: Permission::Sensitive,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[
                    Example { summary: "Add iCloud Drive", args: r#"{"kind":"icloud"}"#, cli: "backup target add icloud" },
                    Example {
                        summary: "Add a NAS folder",
                        args: r#"{"kind":"folder","path":"/Volumes/nas/backups","id":"nas"}"#,
                        cli: "backup target add folder /Volumes/nas/backups --id nas",
                    },
                    Example {
                        summary: "Add a private GitHub repository",
                        args: r#"{"kind":"github","repo":"ada/orbweave-backup"}"#,
                        cli: "backup target add github --repo ada/orbweave-backup",
                    },
                ],
            }
            .build(),
            add_target,
        )
        .with_text(|value| format!("ok target {} {}", field(value, "id"), field(value, "target"))),
        Command::new(
            Spec {
                id: "backup.code",
                title: "Show recovery code",
                summary: "Show the recovery code that opens this machine's backups on another machine",
                when_to_use: "Use when the user wants to save the code; only a person can ask for it",
                group: "backup",
                cli: &["backup", "code"],
                positionals: &[],
                params: Vec::new(),
                output: Shape::object(vec![Field::required("recoveryCode", "The code", Shape::string())]),
                permission: Permission::Admin,
                effects: Effects::READ,
                examples: &[Example { summary: "Show the code", args: "{}", cli: "backup code" }],
            }
            .build(),
            show_code,
        )
        .with_text(|value| field(value, "recoveryCode").to_owned()),
        Command::new(
            Spec {
                id: "backup.target.remove",
                title: "Remove backup target",
                summary: "Forget a backup target; bundles already there are left alone",
                when_to_use: "Use when a target is no longer wanted; remove its schedules first",
                group: "backup",
                cli: &["backup", "target", "remove"],
                positionals: &["id"],
                params: vec![Field::required("id", "Target id", Shape::string())],
                output: Shape::object(vec![
                    Field::required("removed", "Target id removed", Shape::string()),
                    Field::required("default", "Default target spec now", Shape::string()),
                ]),
                permission: Permission::Sensitive,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[Example { summary: "Remove the NAS target", args: r#"{"id":"nas"}"#, cli: "backup target remove nas" }],
            }
            .build(),
            remove_target,
        )
        .with_text(|value| format!("ok removed target {}", field(value, "removed"))),
    ]
}

fn target_shape() -> Shape {
    Shape::object(vec![
        Field::required("id", "Target id", Shape::string()),
        Field::required("target", "Target spec", Shape::string()),
        Field::required("kind", "Kind of target", Shape::string()),
        Field::required("default", "Whether it is the default target", Shape::Bool),
    ])
}

pub fn kind_of(target: &Target) -> &'static str {
    match target {
        Target::Local => "local",
        Target::Folder(_) => "folder",
        Target::Cloud(provider) => provider.name(),
        Target::GitHub(_) => "github",
    }
}

pub fn resolve_target(policy: &BackupPolicy, name: Option<&str>) -> Result<Target, Failure> {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(Target::from_setting(&policy.target));
    };
    if let Some(named) = policy.named(name) {
        return Ok(Target::from_setting(named));
    }
    let configured = policy.targets.iter().map(|entry| Target::from_setting(&entry.target)).find(|target| kind_of(target) == name);
    if let Some(target) = configured {
        return Ok(target);
    }
    if name == "github" {
        return Err(Failure::Command(CommandError::not_found("no GitHub target is set up").with_hint("backup_target_add")));
    }
    Target::parse(name).map_err(|error| invalid(error.to_string()))
}

pub fn backup_failure(error: &BackupError) -> Failure {
    let message = match error {
        BackupError::Crypto(CryptoError::WrongPassword) => {
            "this backup did not open: the password or recovery code is wrong, or the file is damaged; use the recovery code saved on the machine that made it".to_owned()
        }
        BackupError::Crypto(CryptoError::Unsupported(what)) if what.starts_with("cipher") || what.ends_with("on this OS") => {
            "this backup was made on another kind of computer and opens only on one like it; choose a backup made on this system".to_owned()
        }
        BackupError::Format(_) | BackupError::Crypto(CryptoError::Corrupt(_)) => format!("{error}; choose another backup"),
        _ => error.to_string(),
    };
    let code = match error {
        BackupError::PasswordRequired | BackupError::Crypto(_) => ErrorCode::NeedsHuman,
        BackupError::Unsupported(_) => ErrorCode::UnsupportedOnPlatform,
        BackupError::GhMissing | BackupError::GhNotLoggedIn(_) => ErrorCode::NeedsHuman,
        BackupError::Target(text) if text.contains("not found") || text.contains("no backups") => ErrorCode::NotFound,
        _ => ErrorCode::NotActionable,
    };
    Failure::Command(CommandError::new(code, message).with_hint("backup_targets"))
}

pub struct Key {
    pub password: Option<String>,
    pub source: &'static str,
    pub recovery: Option<String>,
}

pub fn recovery_code(bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    hex.as_bytes().chunks(8).map(|chunk| String::from_utf8_lossy(chunk).into_owned()).collect::<Vec<_>>().join("-")
}

pub fn keychain_service() -> String {
    std::env::var(KEYCHAIN_SERVICE_ENV).ok().filter(|name| !name.trim().is_empty()).unwrap_or_else(|| KEYCHAIN_SERVICE.to_owned())
}

pub const NO_KEY_YET: &str = "there is no backup key in the keychain yet; run the first sealed backup from your own terminal or settings so you can save its recovery code";

pub fn one_at_a_time<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

pub trait Keychain {
    fn get(&self) -> Result<Option<Vec<u8>>, String>;
    fn set(&self, code: &str) -> Result<(), String>;
}

struct OsKeychain;

impl Keychain for OsKeychain {
    fn get(&self) -> Result<Option<Vec<u8>>, String> {
        orbweave_sys::keychain::get(&keychain_service(), KEYCHAIN_ACCOUNT).map_err(|error| error.to_string())
    }

    fn set(&self, code: &str) -> Result<(), String> {
        orbweave_sys::keychain::set(&keychain_service(), KEYCHAIN_ACCOUNT, code.as_bytes()).map_err(|error| error.to_string())
    }
}

#[derive(Default)]
struct NewKey {
    untold: Option<String>,
}

static NEW_KEY: Mutex<NewKey> = Mutex::new(NewKey { untold: None });

impl NewKey {
    fn read_or_make(&mut self, keychain: &dyn Keychain, may_create: bool) -> Result<Key, String> {
        if let Some(secret) = keychain.get()? {
            let code = String::from_utf8_lossy(&secret).into_owned();
            let recovery = self.untold.clone().filter(|untold| *untold == code && may_create);
            return Ok(Key { password: Some(code), source: "keychain", recovery });
        }
        if !may_create {
            return Err(NO_KEY_YET.to_owned());
        }
        let mut bytes = [0u8; 20];
        orbweave_sys::random::random_bytes(&mut bytes);
        let code = recovery_code(&bytes);
        keychain.set(&code)?;
        self.untold = Some(code.clone());
        Ok(Key { password: Some(code.clone()), source: "keychain", recovery: Some(code) })
    }
}

pub fn untold_code() -> Option<String> {
    one_at_a_time(&NEW_KEY).untold.clone()
}

pub fn code_was_told() {
    one_at_a_time(&NEW_KEY).untold = None;
}

pub const NEW_CODE: &str =
    "Your backups are now encrypted with a new recovery code. Save it from Settings, Backups: another computer asks for it.";

pub fn bundle_key() -> Result<Option<String>, String> {
    Ok(OsKeychain.get()?.map(|secret| String::from_utf8_lossy(&secret).into_owned()))
}

pub fn writing_key(given: Option<String>, needed: bool, may_create: bool) -> Result<Key, String> {
    if let Some(password) = given {
        return Ok(Key { password: Some(password), source: "password", recovery: None });
    }
    if !needed {
        return Ok(Key { password: None, source: "none", recovery: None });
    }
    one_at_a_time(&NEW_KEY).read_or_make(&OsKeychain, may_create)
}

fn show_code(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    background(ctx.browser, "backup-code", bundle_key, move |_browser, _app, found| match found {
        Ok(Some(code)) => responder.ok(json!({ "recoveryCode": code })),
        Ok(None) => responder
            .fail(CommandError::not_found("there is no recovery code yet; the first encrypted backup makes it").with_hint("backup run")),
        Err(error) => responder.fail(CommandError::new(ErrorCode::NeedsHuman, error)),
    });
}

pub fn reading_key(given: Option<String>) -> Result<Key, String> {
    if let Some(password) = given {
        return Ok(Key { password: Some(password), source: "password", recovery: None });
    }
    match bundle_key()? {
        Some(code) => Ok(Key { password: Some(code), source: "keychain", recovery: None }),
        None => Err("this bundle is sealed and the keychain has no backup key; pass --password with the password or recovery code".into()),
    }
}

pub fn to_record(cookie: Cookie) -> CookieRecord {
    CookieRecord {
        name: cookie.name,
        value: cookie.value,
        domain: cookie.domain,
        path: cookie.path,
        expires: cookie.expires,
        secure: cookie.secure,
        http_only: cookie.http_only,
        same_site: cookie.same_site,
    }
}

pub fn to_cookie(record: CookieRecord) -> Cookie {
    Cookie {
        name: record.name,
        value: record.value,
        domain: record.domain,
        path: record.path,
        expires: record.expires,
        secure: record.secure,
        http_only: record.http_only,
        same_site: record.same_site,
    }
}

type Collected = Box<dyn FnOnce(&mut App, Vec<SpaceCookies>, Vec<Value>)>;

pub fn collect_cookies(
    app: &mut App,
    mut pending: Vec<(String, Store)>,
    mut done: Vec<SpaceCookies>,
    mut skipped: Vec<Value>,
    finish: Collected,
) {
    let Some((space, store)) = pending.pop() else {
        return finish(app, done, skipped);
    };
    app.cookies(
        store,
        Box::new(move |app, read| {
            match read {
                Ok(cookies) => done.push(SpaceCookies { space_id: space, cookies: cookies.into_iter().map(to_record).collect() }),
                Err(reason) => skipped.push(json!({ "space": space, "part": "sessions", "reason": reason })),
            }
            collect_cookies(app, pending, done, skipped, finish);
        }),
    );
}

type Written = Box<dyn FnOnce(&mut App, usize, Vec<String>)>;

pub fn write_cookies(
    app: &mut App,
    mut pending: Vec<(Store, Vec<Cookie>, bool)>,
    written: usize,
    mut errors: Vec<String>,
    finish: Written,
) {
    let Some((store, cookies, replace)) = pending.pop() else {
        return finish(app, written, errors);
    };
    let count = cookies.len();
    let set =
        move |app: &mut App, pending: Vec<(Store, Vec<Cookie>, bool)>, mut written: usize, mut errors: Vec<String>, finish: Written| {
            app.set_cookies(
                store,
                cookies,
                Box::new(move |app, result| {
                    match result {
                        Ok(()) => written += count,
                        Err(error) => errors.push(error),
                    }
                    write_cookies(app, pending, written, errors, finish);
                }),
            );
        };
    if replace {
        app.clear_store(
            store,
            Box::new(move |app, cleared| {
                if let Err(error) = cleared {
                    errors.push(error);
                }
                set(app, pending, written, errors, finish);
            }),
        );
    } else {
        if count == 0 {
            return write_cookies(app, pending, written, errors, finish);
        }
        set(app, pending, written, errors, finish);
    }
}

pub fn fingerprint(input: &BackupInput, target: &Target, sealed: bool) -> String {
    let mut settings = input.settings.clone();
    if let Some(settings) = &mut settings {
        settings.backup.last_backup_ms = None;
        for schedule in &mut settings.backup.schedules {
            schedule.last_run_ms = None;
            schedule.last_backup = None;
            schedule.last_error = None;
        }
    }
    let mut cookies: Vec<(&str, Vec<&CookieRecord>)> = input
        .cookies
        .iter()
        .map(|space| {
            let mut sorted: Vec<&CookieRecord> = space.cookies.iter().collect();
            sorted.sort_by(|a, b| (&a.domain, &a.path, &a.name).cmp(&(&b.domain, &b.path, &b.name)));
            (space.space_id.as_str(), sorted)
        })
        .collect();
    cookies.sort_by(|a, b| a.0.cmp(b.0));
    let value = json!({
        "target": target.to_string(),
        "sealed": sealed,
        "settings": settings,
        "state": input.state,
        "history": input.history,
        "cookies": cookies,
    });
    orbweave_sys::hash::sha256(value.to_string().as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn last_runs_file() -> PathBuf {
    orbweave_sys::paths::backups_dir().join("last-runs.json")
}

pub fn last_runs() -> Value {
    std::fs::read(last_runs_file()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_else(|| json!({}))
}

pub fn unchanged(runs: &Value, target: &str, print: &str, destination: &dyn Destination) -> Option<String> {
    let previous = runs.get(target)?;
    if previous.get("fingerprint").and_then(Value::as_str) != Some(print) {
        return None;
    }
    let name = previous.get("name").and_then(Value::as_str)?;
    let listed = destination.list().ok()?;
    let last = listed.iter().find(|bundle| bundle.name == name)?;
    destination.damaged(std::slice::from_ref(last)).is_empty().then(|| name.to_owned())
}

fn remember_run(target: &str, print: &str, name: &str) {
    let mut runs = last_runs();
    if !runs.is_object() {
        runs = json!({});
    }
    runs[target] = json!({ "fingerprint": print, "name": name });
    let path = last_runs_file();
    if let Err(error) = orbweave_sys::paths::write_atomic(&path, runs.to_string().as_bytes()) {
        eprintln!("orbweave: saving the list of last backups failed: {error}");
    }
}

pub fn history_in(browser: &Browser, state: &State) -> Option<Value> {
    let visits: Vec<&Visit> = browser.browse.history.get().visits().iter().filter(|visit| state.space(&visit.space).is_some()).collect();
    serde_json::to_value(&visits).ok().filter(|_| !visits.is_empty())
}

fn visits_in(restored: &Restored, space: Option<&str>) -> Vec<Visit> {
    let visits: Vec<Visit> = restored.history.clone().and_then(|saved| serde_json::from_value(saved).ok()).unwrap_or_default();
    visits.into_iter().filter(|visit| space.is_none_or(|space| visit.space == space)).collect()
}

fn merge_history(browser: &mut Browser, visits: Vec<Visit>) -> usize {
    browser.browse.history.get_mut().merge(visits).unwrap_or_else(|error| {
        eprintln!("orbweave: cannot restore history: {error}");
        0
    })
}

pub struct Parts {
    pub sessions: bool,
    pub history: bool,
    pub site_data: bool,
}

pub fn parts(policy: &BackupPolicy, include: &[String], exclude: &[String]) -> Result<Parts, Failure> {
    for name in include.iter().chain(exclude) {
        if !INCLUDES.contains(&name.as_str()) {
            return Err(invalid(format!("{name:?} is not one of {}", INCLUDES.join(", "))));
        }
    }
    let has = |list: &[String], name: &str| list.iter().any(|item| item == name);
    Ok(Parts {
        sessions: (policy.include_sessions || has(include, "sessions")) && !has(exclude, "sessions"),
        history: (policy.include_history || has(include, "history")) && !has(exclude, "history"),
        site_data: has(include, "site-data"),
    })
}

pub struct Request {
    pub target: Target,
    pub space: Option<String>,
    pub parts: Parts,
    pub password: Option<String>,
    pub may_create_key: bool,
}

pub fn user_targets(policy: &BackupPolicy) -> Vec<Target> {
    let mut known = vec![Target::Local, Target::from_setting(&policy.target)];
    known.extend(policy.targets.iter().map(|entry| Target::from_setting(&entry.target)));
    known.extend(policy.schedules.iter().filter_map(|schedule| resolve_target(policy, Some(&schedule.target)).ok()));
    known
}

pub fn guard_agent(caller: &Caller, policy: &BackupPolicy, target: &Target, args: &Value) -> Result<(), CommandError> {
    if !caller.is_agent() {
        return Ok(());
    }
    if args.get("password").and_then(Value::as_str).is_some_and(|password| !password.is_empty()) {
        return Err(CommandError::denied("agents cannot pass a backup password; agent backups use the keychain key").with_hint("ask_human"));
    }
    if !user_targets(policy).contains(target) {
        return Err(CommandError::denied(format!("{target} is not a backup target the user set up")).with_hint("backup_targets"));
    }
    Ok(())
}

pub type Finished = Box<dyn FnOnce(&mut Browser, &mut App, Result<Value, Failure>)>;

type Undo = Box<dyn FnOnce(&mut Browser, &mut App, Result<Value, Failure>)>;

pub fn start_backup(browser: &mut Browser, app: &mut App, request: Request, finish: Finished) {
    let spaces: Vec<(String, Store)> = browser
        .state
        .spaces
        .iter()
        .filter(|space| !space.ephemeral)
        .filter(|space| request.space.as_deref().is_none_or(|only| only == space.id))
        .filter_map(|space| browser.space_store(&space.id).map(|store| (space.id.clone(), store)))
        .collect();
    let mut skipped = Vec::new();
    if request.parts.site_data {
        for (space, _) in &spaces {
            skipped.push(json!({ "space": space, "part": "site-data", "reason": "website data is copied only while the Space is closed" }));
        }
    }
    let pending = if request.parts.sessions { spaces } else { Vec::new() };
    collect_cookies(
        app,
        pending,
        Vec::new(),
        skipped,
        Box::new(move |app, cookies, skipped| {
            browser::with(app, move |browser, _app| {
                let state = persist::persistable(&browser.state);
                let input = BackupInput {
                    settings: Some(browser.settings.clone()),
                    history: if request.parts.history { history_in(browser, &state) } else { None },
                    state: Some(state),
                    cookies,
                    website_data: Vec::new(),
                };
                let whole = request.space.is_none();
                let target = request.target;
                let made_for = target.clone();
                let first_use = !user_targets(&browser.settings.backup).contains(&target);
                let sealed = input.holds_sessions() || browser.settings.backup.encrypt || target.always_sealed();
                let keep = browser.settings.backup.keep.max(1) as usize;
                let password = request.password;
                let may_create = request.may_create_key;
                background(
                    browser,
                    "backup",
                    move || {
                        let _turn = one_at_a_time(&TURN);
                        let key = writing_key(password, sealed, may_create)
                            .map_err(|e| Failure::Command(CommandError::new(ErrorCode::NeedsHuman, e).with_hint("ask_human")))?;
                        if let Target::Folder(path) = &target
                            && first_use
                            && path.is_absolute()
                            && last_runs().get(target.to_string()).is_none()
                        {
                            std::fs::create_dir_all(path).map_err(|error| backup_failure(&error.into()))?;
                        }
                        let destination = destination_for(&target)?;
                        let cookies: usize = input.cookies.iter().map(|space| space.cookies.len()).sum();
                        let spaces = input.state.as_ref().map_or(0, |state| state.spaces.len());
                        let print = fingerprint(&input, &target, key.password.is_some());
                        let label = target.to_string();
                        let previous =
                            if key.recovery.is_none() { unchanged(&last_runs(), &label, &print, destination.as_ref()) } else { None };
                        if let Some(previous) = previous {
                            return Ok(json!({
                                "name": previous,
                                "target": label,
                                "destination": destination.describe(),
                                "size": 0,
                                "sealed": key.password.is_some(),
                                "key": key.source,
                                "spaces": spaces,
                                "cookies": cookies,
                                "pruned": [],
                                "skipped": skipped,
                                "unchanged": true,
                            }));
                        }
                        let options = BackupOptions { password: key.password.clone(), compress: true };
                        let report = run_backup(&input, destination.as_ref(), &options, keep).map_err(|error| backup_failure(&error))?;
                        let mut skipped = skipped;
                        if let Some(reason) = report.prune_problem {
                            skipped.push(json!({ "part": "prune", "reason": reason }));
                        }
                        remember_run(&label, &print, &report.name);
                        let mut answer = json!({
                            "name": report.name,
                            "target": target.to_string(),
                            "destination": report.destination,
                            "size": report.manifest.total_size(),
                            "sealed": key.password.is_some(),
                            "key": key.source,
                            "spaces": spaces,
                            "cookies": cookies,
                            "pruned": report.pruned,
                            "skipped": skipped,
                        });
                        if let Some(code) = key.recovery {
                            answer["recoveryCode"] = json!(code);
                            code_was_told();
                        }
                        Ok(answer)
                    },
                    move |browser, app, outcome: Result<Value, Failure>| {
                        if let Ok(answer) = &outcome {
                            if whole && made_for == Target::from_setting(&browser.settings.backup.target) {
                                super::schedule::backed_up(browser);
                            }
                            browser.events.emit("backup.done", json!({ "name": answer["name"], "target": answer["target"] }));
                            browser.changed();
                        }
                        finish(browser, app, outcome);
                    },
                );
            });
        }),
    );
}

fn run(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    if let Some(schedule) = text(&args, "schedule") {
        if ["space", "include", "exclude", "password"].iter().any(|key| args.get(*key).is_some_and(|value| !value.is_null())) {
            return responder.send(Err(invalid("--schedule runs a schedule as it is set up and takes no other flags")));
        }
        let schedule = schedule.to_owned();
        return super::schedule::run_on_request(ctx.browser, ctx.app, &schedule, responder);
    }
    let target = match resolve_target(&ctx.browser.settings.backup, text(&args, "target")) {
        Ok(target) => target,
        Err(failure) => return responder.send(Err(failure)),
    };
    if let Err(error) = guard_agent(ctx.caller, &ctx.browser.settings.backup, &target, &args) {
        return responder.fail(error);
    }
    let parts = match parts(&ctx.browser.settings.backup, &list(&args, "include"), &list(&args, "exclude")) {
        Ok(parts) => parts,
        Err(failure) => return responder.send(Err(failure)),
    };
    let space = match text(&args, "space") {
        Some(space) => match ctx.browser.resolve_space(Some(space)) {
            Ok(id) => Some(id),
            Err(error) => return responder.fail(error),
        },
        None => None,
    };
    let request =
        Request { target, space, parts, password: text(&args, "password").map(str::to_owned), may_create_key: !ctx.caller.is_agent() };
    start_backup(ctx.browser, ctx.app, request, Box::new(move |_browser, _app, outcome| responder.send(outcome)));
}

fn list_bundles(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let target = match resolve_target(&ctx.browser.settings.backup, text(&args, "target")) {
        Ok(target) => target,
        Err(failure) => return responder.send(Err(failure)),
    };
    if let Err(error) = guard_agent(ctx.caller, &ctx.browser.settings.backup, &target, &args) {
        return responder.fail(error);
    }
    let all_devices = flag(&args, "allDevices").unwrap_or(false);
    background(
        ctx.browser,
        "backup-list",
        move || {
            let destination = targets::resolve(&target, &Env::current()).map_err(|e| backup_failure(&e))?;
            let bundles: Vec<Value> = if all_devices {
                let this = orbweave_backup::targets::devices::this_device().map(|device| device.id).unwrap_or_default();
                destination
                    .list_all()
                    .map_err(|e| backup_failure(&e))?
                    .iter()
                    .map(|(device, b)| {
                        let device = if device.is_empty() || *device == this { "this device" } else { device.as_str() };
                        json!({ "name": b.name, "createdMs": b.created_ms, "size": b.size, "device": device })
                    })
                    .collect()
            } else {
                destination
                    .list()
                    .map_err(|e| backup_failure(&e))?
                    .iter()
                    .map(|b| json!({ "name": b.name, "createdMs": b.created_ms, "size": b.size }))
                    .collect()
            };
            Ok(json!({ "target": target.to_string(), "bundles": bundles }))
        },
        move |_browser, _app, outcome: Result<Value, Failure>| responder.send(outcome),
    );
}

pub struct Fetched {
    pub path: PathBuf,
    pub scratch: Option<PathBuf>,
    pub name: String,
}

fn staging_dir() -> PathBuf {
    orbweave_sys::paths::data_dir().join("staging")
}

pub fn scratch_dir(label: &str) -> PathBuf {
    staging_dir().join(format!("{label}-{:016x}", orbweave_sys::random_u64()))
}

pub fn on_start(browser: &mut Browser) {
    let left: Vec<PathBuf> = std::fs::read_dir(staging_dir()).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    if left.is_empty() {
        return;
    }
    let clear = move || {
        for path in &left {
            if let Err(error) = std::fs::remove_dir_all(path) {
                eprintln!("orbweave: clearing what an interrupted backup or restore left failed: {error}");
            }
        }
    };
    background(browser, "backup-clear", clear, |_browser, _app, ()| {});
}

pub fn no_backups(destination: &dyn Destination) -> CommandError {
    let others = destination.list_all().map(|all| all.len()).unwrap_or(0);
    let place = destination.describe();
    if others == 0 {
        return CommandError::not_found(format!("no backups in {place}")).with_hint("backup_run");
    }
    CommandError::not_found(format!("no backups from this device in {place}"))
        .with_hint(format!("backup_list --all-devices shows {others} from other devices; restore one by name"))
}

pub fn fetch(destination: &dyn Destination, bundle: &str) -> Result<Fetched, Failure> {
    let path = Path::new(bundle);
    if path.is_absolute() {
        if !path.is_file() {
            return Err(Failure::Command(CommandError::not_found(format!("no bundle file at {bundle}"))));
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Ok(Fetched { path: path.to_path_buf(), scratch: None, name });
    }
    let name = if bundle == "latest" {
        destination.latest().map_err(|e| backup_failure(&e))?.ok_or_else(|| Failure::Command(no_backups(destination)))?.name
    } else {
        bundle.to_owned()
    };
    let scratch = scratch_dir("fetch");
    let path = destination.download(&name, &scratch).map_err(|e| {
        let _ = std::fs::remove_dir_all(&scratch);
        backup_failure(&e)
    })?;
    Ok(Fetched { path, scratch: Some(scratch), name })
}

fn open_key(path: &Path, password: Option<String>) -> Result<Key, Failure> {
    let header = read_header(path).map_err(|e| backup_failure(&e))?;
    if !header.sealed {
        return Ok(Key { password: None, source: "none", recovery: None });
    }
    reading_key(password).map_err(|e| Failure::Command(CommandError::new(ErrorCode::NeedsHuman, e).with_hint("ask_human")))
}

fn verify(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let target = match resolve_target(&ctx.browser.settings.backup, text(&args, "target")) {
        Ok(target) => target,
        Err(failure) => return responder.send(Err(failure)),
    };
    if let Err(error) = guard_agent(ctx.caller, &ctx.browser.settings.backup, &target, &args) {
        return responder.fail(error);
    }
    let bundle = text(&args, "bundle").unwrap_or("latest").to_owned();
    let password = text(&args, "password").map(str::to_owned);
    background(
        ctx.browser,
        "backup-verify",
        move || {
            let destination = targets::resolve(&target, &Env::current()).map_err(|e| backup_failure(&e))?;
            let fetched = fetch(destination.as_ref(), &bundle)?;
            let outcome = (|| {
                let key = open_key(&fetched.path, password)?;
                let reader = open_bundle(&fetched.path, key.password.as_deref()).map_err(|e| backup_failure(&e))?;
                let sealed = reader.header().sealed;
                let manifest: Manifest = reader.verify().map_err(|e| backup_failure(&e))?;
                Ok(json!({
                    "bundle": fetched.name,
                    "ok": true,
                    "entries": manifest.entries.len(),
                    "sealed": sealed,
                    "createdMs": manifest.created_ms,
                    "os": manifest.os,
                }))
            })();
            if let Some(scratch) = &fetched.scratch {
                let _ = std::fs::remove_dir_all(scratch);
            }
            outcome
        },
        move |_browser, _app, outcome: Result<Value, Failure>| responder.send(outcome),
    );
}

fn prune(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let target = match resolve_target(&ctx.browser.settings.backup, text(&args, "target")) {
        Ok(target) => target,
        Err(failure) => return responder.send(Err(failure)),
    };
    if let Err(error) = guard_agent(ctx.caller, &ctx.browser.settings.backup, &target, &args) {
        return responder.fail(error);
    }
    let keep = args.get("keep").and_then(Value::as_u64).map_or(ctx.browser.settings.backup.keep as usize, |keep| keep as usize).max(1);
    let dry_run = flag(&args, "dryRun").unwrap_or(false);
    background(
        ctx.browser,
        "backup-prune",
        move || {
            let destination = targets::resolve(&target, &Env::current()).map_err(|e| backup_failure(&e))?;
            let names: Vec<String> = destination.list().map_err(|e| backup_failure(&e))?.into_iter().map(|b| b.name).collect();
            let removed = if dry_run { destination.expired(keep) } else { destination.prune(keep) }.map_err(|e| backup_failure(&e))?;
            Ok(json!({ "target": target.to_string(), "removed": removed, "kept": names.len() - removed.len(), "dryRun": dry_run }))
        },
        move |_browser, _app, outcome: Result<Value, Failure>| responder.send(outcome),
    );
}

pub fn describe_targets(policy: &BackupPolicy) -> Vec<Value> {
    let default = Target::from_setting(&policy.target).to_string();
    let mut listed: Vec<Value> = policy
        .targets
        .iter()
        .map(|entry| {
            let target = Target::from_setting(&entry.target);
            json!({ "id": entry.id, "target": target.to_string(), "kind": kind_of(&target), "default": target.to_string() == default })
        })
        .collect();
    if !listed.iter().any(|entry| entry["default"] == json!(true)) {
        let target = Target::from_setting(&policy.target);
        listed.insert(0, json!({ "id": kind_of(&target), "target": default, "kind": kind_of(&target), "default": true }));
    }
    listed
}

fn list_targets(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let policy = ctx.browser.settings.backup.clone();
    background(
        ctx.browser,
        "backup-targets",
        move || {
            let detected: Vec<Value> = targets::detect::detect_all(&Env::current())
                .iter()
                .map(
                    |found| json!({ "kind": found.provider.name(), "label": found.provider.label(), "path": found.path.to_string_lossy() }),
                )
                .collect();
            json!({
                "default": Target::from_setting(&policy.target).to_string(),
                "targets": describe_targets(&policy),
                "detected": detected,
                "gh": targets::github::locate("gh").is_some(),
            })
        },
        move |_browser, _app, answer| responder.ok(answer),
    );
}

pub fn unique_target_id(policy: &BackupPolicy, wanted: &str, target: &Target) -> String {
    if let Some(existing) = policy.targets.iter().find(|entry| Target::from_setting(&entry.target) == *target) {
        return existing.id.clone();
    }
    if policy.named(wanted).is_none() {
        return wanted.to_owned();
    }
    (2..).map(|n| format!("{wanted}-{n}")).find(|id| policy.named(id).is_none()).unwrap_or_else(|| wanted.to_owned())
}

pub fn remember_target(policy: &mut BackupPolicy, id: String, target: &Target, make_default: bool) -> Value {
    let setting = target.to_setting();
    match policy.targets.iter_mut().find(|entry| entry.id == id) {
        Some(entry) => entry.target = setting.clone(),
        None => policy.targets.push(NamedTarget { id: id.clone(), target: setting.clone() }),
    }
    if make_default {
        policy.target = setting;
    }
    let default = Target::from_setting(&policy.target) == *target;
    json!({ "id": id, "target": target.to_string(), "kind": kind_of(target), "default": default })
}

fn add_target(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let kind = text(&args, "kind").unwrap_or_default().to_owned();
    let path = text(&args, "path").map(str::to_owned);
    let repo = text(&args, "repo").map(str::to_owned);
    let wanted = text(&args, "id").map(str::to_owned).unwrap_or_else(|| kind.clone());
    let make_default = flag(&args, "default");
    let target = match kind.as_str() {
        "folder" => match path {
            Some(path) if Path::new(&path).is_absolute() => Target::Folder(PathBuf::from(path)),
            _ => return responder.send(Err(invalid("a folder target needs an absolute path"))),
        },
        "github" => Target::GitHub(repo.clone().unwrap_or_default()),
        other => match Target::parse(other) {
            Ok(target) => target,
            Err(error) => return responder.send(Err(invalid(error.to_string()))),
        },
    };
    background(
        ctx.browser,
        "backup-target",
        move || -> Result<Target, Failure> {
            let target = match target {
                Target::GitHub(repo) => {
                    let device = targets::devices::this_device().map_err(|e| backup_failure(&e))?.id;
                    let repo = if repo.is_empty() {
                        let probe = GitHub::new("orbweave/probe", &device, SystemRunner::default()).map_err(|e| backup_failure(&e))?;
                        targets::github::default_repo(&probe.login().map_err(|e| backup_failure(&e))?)
                    } else {
                        repo
                    };
                    let github = GitHub::new(&repo, &device, SystemRunner::default()).map_err(|e| backup_failure(&e))?;
                    github.ensure_repo().map_err(|e| backup_failure(&e))?;
                    Target::GitHub(repo)
                }
                Target::Folder(path) => {
                    std::fs::create_dir_all(&path).map_err(|e| invalid(format!("cannot use {}: {e}", path.display())))?;
                    Target::Folder(path)
                }
                other => {
                    targets::resolve(&other, &Env::current()).map_err(|e| backup_failure(&e))?;
                    other
                }
            };
            Ok(target)
        },
        move |browser, _app, resolved| match resolved {
            Ok(target) => {
                let policy = &mut browser.settings.backup;
                let id = unique_target_id(policy, &wanted, &target);
                let first = policy.targets.is_empty() && matches!(policy.target, orbweave_core::BackupTarget::Local);
                let answer = remember_target(policy, id, &target, make_default.unwrap_or(first));
                browser.changed();
                responder.ok(answer);
            }
            Err(failure) => responder.send(Err(failure)),
        },
    );
}

fn remove_target(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let policy = &mut ctx.browser.settings.backup;
    let Some(position) = policy.targets.iter().position(|entry| entry.id == id) else {
        return responder.fail(CommandError::not_found(format!("no backup target {id}")).with_hint("backup_targets"));
    };
    let spec = Target::from_setting(&policy.targets[position].target).to_string();
    if let Some(schedule) = policy.schedules.iter().find(|schedule| schedule.target == id || schedule.target == spec) {
        return responder.send(Err(invalid(format!("schedule {} still uses {id}; remove it first", schedule.id))));
    }
    let removed = policy.targets.remove(position);
    if policy.target == removed.target {
        policy.target = orbweave_core::BackupTarget::Local;
    }
    let default = Target::from_setting(&policy.target).to_string();
    ctx.browser.changed();
    responder.ok(json!({ "removed": id, "default": default }));
}

pub fn renumber(browser: &mut Browser, nodes: &mut [Node]) {
    for node in nodes {
        match node {
            Node::Tab(tab) => {
                tab.id = browser.tabs.next_id();
                tab.owner = None;
                tab.background = false;
            }
            Node::Folder(folder) => {
                folder.id = orbweave_core::new_id("f");
                renumber(browser, &mut folder.children);
            }
        }
    }
}

pub fn find_in<'a>(state: &'a State, wanted: &str) -> Option<&'a Space> {
    state
        .spaces
        .iter()
        .find(|space| space.id == wanted)
        .or_else(|| state.spaces.iter().find(|space| space.name.eq_ignore_ascii_case(wanted)))
}

pub fn merge_settings(current: &Settings, restored: Settings) -> Settings {
    let mut merged = restored;
    merged.backup.targets = current.backup.targets.clone();
    merged.backup.schedules = current.backup.schedules.clone();
    merged.backup.target = current.backup.target.clone();
    merged.backup.last_backup_ms = current.backup.last_backup_ms;
    let (mine, page) = (&current.page, &mut merged.page);
    page.vault = keep_saved(&mine.vault, &page.vault, |a, b| a.id == b.id || (&a.origin, &a.username) == (&b.origin, &b.username));
    page.cards = keep_saved(&mine.cards, &page.cards, |a, b| a.id == b.id);
    page.passkeys = keep_saved(&mine.passkeys, &page.passkeys, |a, b| a.id == b.id);
    merged
}

fn keep_saved<T: Clone>(mine: &[T], restored: &[T], same: impl Fn(&T, &T) -> bool) -> Vec<T> {
    let missing = restored.iter().filter(|entry| !mine.iter().any(|own| same(own, entry)));
    mine.iter().chain(missing).cloned().collect()
}

fn release_space_tabs(browser: &mut Browser, app: &mut App, space: &str) {
    let tabs: Vec<String> = browser.state.space(space).map(|s| s.tabs().iter().map(|tab| tab.id.clone()).collect()).unwrap_or_default();
    for tab in tabs {
        browser.release_webview(app, &tab);
        browser.agents.forget_tab(&tab);
    }
}

struct Applied {
    spaces: Vec<String>,
    cookies: Vec<(Store, Vec<Cookie>, bool)>,
    history: usize,
    settings: bool,
}

fn rank(access: AgentAccess) -> u8 {
    match access {
        AgentAccess::Off => 0,
        AgentAccess::ReadOnly => 1,
        AgentAccess::Full => 2,
    }
}

pub fn no_wider(access: Option<AgentAccess>, limit: AgentAccess) -> Option<AgentAccess> {
    access.filter(|access| rank(*access) <= rank(limit))
}

pub fn keep_agent_access(current: &State, restored: &mut State, default: AgentAccess) {
    for space in &mut restored.spaces {
        space.policy.agent_access = match current.spaces.iter().find(|known| known.id == space.id) {
            Some(known) => known.policy.agent_access,
            None => no_wider(space.policy.agent_access, default),
        };
    }
}

fn agent_access_of(browser: &Browser, space: &Space) -> AgentAccess {
    crate::commands::surfaces::policy::access(&browser.state, &browser.settings.agents, Some(&space.id))
}

pub fn agent_may_restore_all(browser: &Browser) -> Result<(), CommandError> {
    match browser.state.spaces.iter().filter(|space| !space.ephemeral).find(|space| agent_access_of(browser, space) != AgentAccess::Full) {
        Some(_) => Err(CommandError::denied("a whole restore would change Spaces that agents may not change").with_hint("ask_human")),
        None => Ok(()),
    }
}

fn apply_space(
    browser: &mut Browser,
    app: &mut App,
    restored: &Restored,
    wanted: &str,
    options: RestoreOptions,
) -> Result<Applied, Failure> {
    let RestoreOptions { as_new, replace, by_agent } = options;
    let state = restored.state.as_ref().ok_or_else(|| invalid("this bundle has no Spaces in it"))?;
    let source = find_in(state, wanted).cloned().ok_or_else(|| {
        Failure::Command(CommandError::not_found(format!("the bundle has no Space named {wanted}")).with_hint("backup_list"))
    })?;
    let mut space = source.clone();
    renumber(browser, &mut space.pinned);
    renumber(browser, &mut space.today);
    space.active_tab = None;
    let existing = if as_new {
        None
    } else {
        find_in(&browser.state, &source.id).or_else(|| find_in(&browser.state, &source.name)).map(|s| s.id.clone())
    };
    if by_agent
        && let Some(id) = &existing
        && let Some(current) = browser.state.space(id)
        && agent_access_of(browser, current) != AgentAccess::Full
    {
        return Err(Failure::Command(
            CommandError::not_found(format!("no Space named {wanted} that agents may change")).with_hint("spaces_list"),
        ));
    }
    let default = browser.settings.agents.default_access;
    let id = match existing {
        Some(id) => {
            release_space_tabs(browser, app, &id);
            if let Some(current) = browser.state.space_mut(&id) {
                space.id = current.id.clone();
                space.store_key = current.store_key.clone();
                space.ephemeral = current.ephemeral;
                if by_agent {
                    space.policy.agent_access = current.policy.agent_access;
                }
                *current = space;
            }
            id
        }
        None => {
            if by_agent {
                space.policy.agent_access = no_wider(space.policy.agent_access, default);
            }
            let fresh = Space::new(String::new(), String::new());
            space.id = fresh.id;
            space.store_key = fresh.store_key;
            space.ephemeral = false;
            if as_new || browser.state.spaces.iter().any(|s| s.name.eq_ignore_ascii_case(&space.name)) {
                space.name = format!("{} (restored)", space.name);
            }
            let id = space.id.clone();
            browser.state.spaces.push(space);
            id
        }
    };
    let mut cookies = Vec::new();
    if let Some(saved) = restored.cookies.iter().find(|saved| saved.space_id == source.id)
        && let Some(store) = browser.space_store(&id)
    {
        cookies.push((store, saved.cookies.iter().cloned().map(to_cookie).collect(), replace));
    }
    let visits = visits_in(restored, Some(&source.id)).into_iter().map(|visit| Visit { space: id.clone(), ..visit }).collect();
    let history = merge_history(browser, visits);
    Ok(Applied { spaces: vec![id], cookies, history, settings: false })
}

#[derive(Clone, Copy)]
struct RestoreOptions {
    as_new: bool,
    replace: bool,
    by_agent: bool,
}

fn apply_whole(browser: &mut Browser, app: &mut App, restored: &Restored, replace: bool, by_agent: bool) -> Applied {
    let mut spaces = Vec::new();
    if let Some(mut state) = restored.state.clone() {
        if by_agent {
            keep_agent_access(&browser.state, &mut state, browser.settings.agents.default_access);
        }
        let old: Vec<String> = browser.state.all_tabs().iter().map(|(_, tab)| tab.id.clone()).collect();
        for tab in &old {
            browser.release_webview(app, tab);
            browser.agents.forget_tab(tab);
        }
        for window in &mut browser.windows.list {
            window.active_tab = None;
            window.peek = None;
            window.shown.clear();
        }
        let keep: Vec<Space> = browser.state.spaces.iter().filter(|space| space.ephemeral).cloned().collect();
        state.spaces.extend(keep);
        browser.state = state;
        browser.state.sanitize();
        browser.tabs.adopt(&mut browser.state);
        spaces = browser.state.spaces.iter().filter(|space| !space.ephemeral).map(|space| space.id.clone()).collect();
    }
    let settings = match restored.settings.clone() {
        Some(settings) => {
            let agents = browser.settings.agents.clone();
            browser.settings = merge_settings(&browser.settings, settings);
            if by_agent {
                browser.settings.agents = agents;
            }
            true
        }
        None => false,
    };
    let mut cookies = Vec::new();
    for saved in &restored.cookies {
        if let Some(store) = browser.space_store(&saved.space_id) {
            cookies.push((store, saved.cookies.iter().cloned().map(to_cookie).collect(), replace));
        }
    }
    let history = merge_history(browser, visits_in(restored, None));
    Applied { spaces, cookies, history, settings }
}

pub fn destination_for(target: &Target) -> Result<Box<dyn Destination>, Failure> {
    if *target == Target::Folder(pre_restore_dir()) {
        return Ok(Box::new(FolderDestination::new(pre_restore_dir())));
    }
    targets::resolve(target, &Env::current()).map_err(|e| backup_failure(&e))
}

pub fn pre_restore_dir() -> PathBuf {
    orbweave_sys::paths::backups_dir().join(PRE_RESTORE_DIR)
}

pub fn prune_pre_restore(destination: &dyn Destination, now_ms: i64) -> Result<Vec<String>, BackupError> {
    let bundles = destination.list()?;
    let limit = now_ms - PRE_RESTORE_DAYS * orbweave_backup::retention::DAY_MS;
    let expired: Vec<String> =
        bundles.iter().skip(1).filter(|bundle| bundle.created_ms < limit).map(|bundle| bundle.name.clone()).collect();
    for name in &expired {
        destination.remove(name)?;
    }
    Ok(expired)
}

pub fn is_pre_restore(bundle: &str) -> bool {
    targets::check_bundle_name(bundle).is_ok() && pre_restore_dir().join(bundle).is_file()
}

fn pre_restore(browser: &mut Browser, app: &mut App, password: Option<String>, may_create_key: bool, then: Undo) {
    let dir = pre_restore_dir();
    let request = Request {
        target: Target::Folder(dir),
        space: None,
        parts: Parts { sessions: true, history: true, site_data: false },
        password,
        may_create_key,
    };
    start_backup(
        browser,
        app,
        request,
        Box::new(move |browser, app, outcome| {
            if let Ok(answer) = &outcome {
                let _ = prune_pre_restore(&FolderDestination::new(pre_restore_dir()), orbweave_sys::now_ms());
                browser.events.emit("backup.pre_restore", json!({ "name": answer["name"] }));
            }
            then(browser, app, outcome);
        }),
    );
}

fn restore_bundle(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let target = match resolve_target(&ctx.browser.settings.backup, text(&args, "target")) {
        Ok(target) => target,
        Err(failure) => return responder.send(Err(failure)),
    };
    let bundle = text(&args, "bundle").unwrap_or("latest").to_owned();
    let password = text(&args, "password").map(str::to_owned);
    let space = text(&args, "space").map(str::to_owned);
    let as_new = flag(&args, "asNew").unwrap_or(false);
    let replace = flag(&args, "replace").unwrap_or(false);
    let dry_run = flag(&args, "dryRun").unwrap_or(false);
    if as_new && space.is_none() {
        return responder.send(Err(invalid("--as-new needs --space")));
    }
    if let Err(error) = guard_agent(ctx.caller, &ctx.browser.settings.backup, &target, &args) {
        return responder.fail(error);
    }
    let by_agent = ctx.caller.is_agent();
    if by_agent
        && space.is_none()
        && !dry_run
        && let Err(error) = agent_may_restore_all(ctx.browser)
    {
        return responder.fail(error);
    }
    let options = RestoreOptions { as_new, replace, by_agent };
    let target_given = text(&args, "target").is_some();
    let given = password.clone();
    background(
        ctx.browser,
        "backup-restore",
        move || -> Result<(Restored, String, Option<String>), Failure> {
            let local = Path::new(&bundle).is_absolute();
            let undoing = !target_given && is_pre_restore(&bundle);
            let destination: Box<dyn Destination> = if local {
                Box::new(FolderDestination::new(PathBuf::new()))
            } else if undoing {
                Box::new(FolderDestination::new(pre_restore_dir()))
            } else {
                targets::resolve(&target, &Env::current()).map_err(|e| backup_failure(&e))?
            };
            let fetched = fetch(destination.as_ref(), &bundle)?;
            let staging = scratch_dir("restore");
            let outcome = open_key(&fetched.path, given).and_then(|key| {
                let restored = restore(&fetched.path, key.password.as_deref(), &staging).map_err(|e| backup_failure(&e))?;
                if key.password.is_none() && (!restored.cookies.is_empty() || !restored.website_data.is_empty()) {
                    let _ = std::fs::remove_dir_all(&restored.dir);
                    return Err(Failure::Command(CommandError::denied(
                        "this bundle holds cookies or website data but is not encrypted, so it was not written by orbweave",
                    )));
                }
                Ok((restored, key.password))
            });
            if let Some(scratch) = &fetched.scratch {
                let _ = std::fs::remove_dir_all(scratch);
            }
            if outcome.is_err() {
                let _ = std::fs::remove_dir_all(&staging);
            }
            outcome.map(|(restored, key)| (restored, fetched.name, key))
        },
        move |browser, app, fetched| {
            let (restored, name, key) = match fetched {
                Ok(fetched) => fetched,
                Err(failure) => return responder.send(Err(failure)),
            };
            let scope = if space.is_some() { "space" } else { "whole" };
            if dry_run {
                let _ = std::fs::remove_dir_all(&restored.dir);
                let spaces: Vec<String> = match (&restored.state, &space) {
                    (Some(state), Some(wanted)) => find_in(state, wanted).map(|s| vec![s.name.clone()]).unwrap_or_default(),
                    (Some(state), None) => state.spaces.iter().map(|s| s.name.clone()).collect(),
                    _ => Vec::new(),
                };
                let cookies: usize = restored
                    .cookies
                    .iter()
                    .filter(|saved| match (&restored.state, &space) {
                        (Some(state), Some(wanted)) => find_in(state, wanted).is_some_and(|s| s.id == saved.space_id),
                        _ => true,
                    })
                    .map(|saved| saved.cookies.len())
                    .sum();
                return responder.ok(json!({
                    "bundle": name,
                    "dryRun": true,
                    "scope": scope,
                    "spaces": spaces,
                    "cookies": cookies,
                    "history": match (&restored.state, &space) {
                        (Some(state), Some(wanted)) => find_in(state, wanted).map_or(0, |s| visits_in(&restored, Some(&s.id)).len()),
                        _ => visits_in(&restored, None).len(),
                    },
                    "settings": space.is_none() && restored.settings.is_some(),
                }));
            }
            let pre_key = password.or(key);
            pre_restore(
                browser,
                app,
                pre_key,
                !by_agent,
                Box::new(move |browser, app, undo| {
                    let undo = match undo {
                        Ok(undo) => undo,
                        Err(failure) => {
                            let _ = std::fs::remove_dir_all(&restored.dir);
                            return responder.send(Err(failure));
                        }
                    };
                    let applied = match &space {
                        Some(wanted) => apply_space(browser, app, &restored, wanted, options),
                        None => Ok(apply_whole(browser, app, &restored, options.replace, options.by_agent)),
                    };
                    let _ = std::fs::remove_dir_all(&restored.dir);
                    let applied = match applied {
                        Ok(applied) => applied,
                        Err(failure) => return responder.send(Err(failure)),
                    };
                    let active = browser.state.active().id.clone();
                    super::spaces::switch_to(browser, app, &active);
                    browser.refill_windows(app);
                    if applied.settings {
                        super::schedule::reschedule(browser);
                    }
                    browser.events.emit("backup.restored", json!({ "bundle": name, "spaces": applied.spaces }));
                    browser.changed();
                    let spaces = applied.spaces.clone();
                    let settings = applied.settings;
                    let history = applied.history;
                    write_cookies(
                        app,
                        applied.cookies,
                        0,
                        Vec::new(),
                        Box::new(move |_app, written, errors| {
                            let mut answer = json!({
                                "bundle": name,
                                "dryRun": false,
                                "scope": scope,
                                "spaces": spaces,
                                "cookies": written,
                                "history": history,
                                "settings": settings,
                                "undo": undo["name"],
                            });
                            if !by_agent && !undo["recoveryCode"].is_null() {
                                answer["recoveryCode"] = undo["recoveryCode"].clone();
                            }
                            if !errors.is_empty() {
                                answer["cookieErrors"] = json!(errors);
                            }
                            responder.ok(answer);
                        }),
                    );
                }),
            );
        },
    );
}

pub fn human_size(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_ms(ms: i64) -> String {
    let at = orbweave_backup::civil::DateTime::from_unix(ms.div_euclid(1000));
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", at.year, at.month, at.day, at.hour, at.minute)
}

pub fn run_line(value: &Value) -> String {
    let sealed = if value.get("sealed").and_then(Value::as_bool) == Some(true) {
        format!("sealed ({})", field(value, "key"))
    } else {
        "plain".to_owned()
    };
    if value.get("unchanged").and_then(Value::as_bool) == Some(true) {
        return format!("ok backup unchanged since {} {}", field(value, "name"), field(value, "target"));
    }
    let mut line = format!(
        "ok backup {} {} {} {} {} Spaces",
        field(value, "name"),
        field(value, "target"),
        human_size(value.get("size").and_then(Value::as_u64).unwrap_or(0)),
        sealed,
        value.get("spaces").and_then(Value::as_u64).unwrap_or(0)
    );
    if let Some(reason) = value["skipped"].as_array().into_iter().flatten().find(|entry| entry["part"] == "prune") {
        line.push_str(&format!("\nold backups were not removed: {}", field(reason, "reason")));
    }
    push_recovery_code(&mut line, value);
    line
}

fn push_recovery_code(line: &mut String, value: &Value) {
    if let Some(code) = value.get("recoveryCode").and_then(Value::as_str) {
        line.push_str(&format!("\nrecovery code (shown once, keep it safe): {code}"));
    }
}

pub fn list_lines(value: &Value) -> String {
    let bundles = value.get("bundles").and_then(Value::as_array).cloned().unwrap_or_default();
    if bundles.is_empty() {
        return format!("no backups in {}", field(value, "target"));
    }
    bundles
        .iter()
        .map(|bundle| {
            let size = bundle.get("size").and_then(Value::as_u64).map(human_size).unwrap_or_default();
            let when = bundle.get("createdMs").and_then(Value::as_i64).map(format_ms).unwrap_or_default();
            format!("{}  {}  {}  {}", field(bundle, "name"), when, size, field(bundle, "device")).trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn restore_line(value: &Value) -> String {
    let spaces: Vec<&str> =
        value.get("spaces").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if value.get("dryRun").and_then(Value::as_bool) == Some(true) {
        return format!(
            "would restore {} from {} ({} cookies, {} visits)",
            spaces.join(", "),
            field(value, "bundle"),
            value.get("cookies").and_then(Value::as_u64).unwrap_or(0),
            value.get("history").and_then(Value::as_u64).unwrap_or(0)
        );
    }
    let mut line = format!(
        "ok restore {} from {}",
        if field(value, "scope") == "whole" { "everything" } else { spaces.first().copied().unwrap_or_default() },
        field(value, "bundle")
    );
    let undo = field(value, "undo");
    if !undo.is_empty() {
        line.push_str(&format!(" (undo: orbweave backup restore {undo})"));
    }
    push_recovery_code(&mut line, value);
    line
}

pub fn targets_lines(value: &Value) -> String {
    let mut lines: Vec<String> = value
        .get("targets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            let mark = if entry.get("default").and_then(Value::as_bool) == Some(true) { "  (default)" } else { "" };
            format!("{:<12} {}{mark}", field(entry, "id"), field(entry, "target"))
        })
        .collect();
    for found in value.get("detected").and_then(Value::as_array).cloned().unwrap_or_default() {
        lines.push(format!("{:<12} found at {}", field(&found, "kind"), field(&found, "path")));
    }
    if value.get("gh").and_then(Value::as_bool) != Some(true) {
        lines.push("github       gh not found (install the GitHub CLI to back up to GitHub)".into());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use orbweave_core::{BackupTarget, CardEntry, VaultEntry};

    use super::*;

    struct Shared(Vec<(String, orbweave_backup::targets::RemoteBundle)>);

    impl Destination for Shared {
        fn describe(&self) -> String {
            "folder:/shared".into()
        }
        fn upload(&self, _bundle: &Path) -> orbweave_backup::Result<String> {
            unreachable!()
        }
        fn list(&self) -> orbweave_backup::Result<Vec<orbweave_backup::targets::RemoteBundle>> {
            Ok(Vec::new())
        }
        fn download(&self, _name: &str, _into: &Path) -> orbweave_backup::Result<PathBuf> {
            unreachable!()
        }
        fn remove(&self, _name: &str) -> orbweave_backup::Result<()> {
            unreachable!()
        }
        fn list_all(&self) -> orbweave_backup::Result<Vec<(String, orbweave_backup::targets::RemoteBundle)>> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn every_backup_command_names_its_target_flag_target() {
        for command in commands() {
            let names: Vec<&str> = command.spec.params.iter().map(|field| field.name).collect();
            assert!(!names.contains(&"from"), "{} still takes --from", command.spec.id);
        }
        for id in ["backup.run", "backup.list", "backup.verify", "backup.restore", "backup.prune"] {
            let command = commands().into_iter().find(|command| command.spec.id == id).expect("backup command");
            assert!(command.spec.param("target").is_some(), "{id} takes --target");
        }
    }

    #[test]
    fn latest_points_at_other_devices_when_only_they_have_backups() {
        let empty = no_backups(&Shared(Vec::new()));
        assert_eq!(empty.message, "no backups in folder:/shared");
        assert_eq!(empty.hint, "backup_run");
        let bundle = orbweave_backup::targets::RemoteBundle { name: "orbweave-x.owbk".into(), created_ms: 1, size: None };
        let error = no_backups(&Shared(vec![("laptop".into(), bundle)]));
        assert!(error.message.contains("from this device"), "{}", error.message);
        assert!(error.hint.contains("--all-devices") && error.hint.contains('1'), "{}", error.hint);
    }

    #[test]
    fn targets_resolve_by_id_kind_or_spec() {
        let mut policy = BackupPolicy::default();
        policy.targets.push(NamedTarget { id: "nas".into(), target: BackupTarget::Folder { path: "/nas".into() } });
        policy.targets.push(NamedTarget { id: "gh".into(), target: BackupTarget::Github { repo: "ada/orbweave-backup".into() } });
        assert_eq!(resolve_target(&policy, None).unwrap(), Target::Local);
        assert_eq!(resolve_target(&policy, Some("nas")).unwrap(), Target::Folder("/nas".into()));
        assert_eq!(resolve_target(&policy, Some("github")).unwrap(), Target::GitHub("ada/orbweave-backup".into()));
        assert_eq!(resolve_target(&policy, Some("folder:/tmp/x")).unwrap(), Target::Folder("/tmp/x".into()));
        assert!(resolve_target(&policy, Some("floppy")).is_err());
        assert!(resolve_target(&BackupPolicy::default(), Some("github")).is_err());
    }

    #[test]
    fn parts_follow_the_policy_and_flags() {
        let policy = BackupPolicy::default();
        let all = parts(&policy, &[], &[]).unwrap();
        assert!(all.sessions && all.history && !all.site_data);
        let trimmed = parts(&policy, &["site-data".into()], &["sessions".into()]).unwrap();
        assert!(!trimmed.sessions && trimmed.site_data);
        assert!(parts(&policy, &["passwords".into()], &[]).is_err());
    }

    fn agent() -> Caller {
        Caller::Agent(crate::command::Agent { id: "codex".into(), client: "cli".into(), connection: 1 })
    }

    #[test]
    fn agents_back_up_only_to_targets_the_user_set_up_and_never_with_a_password() {
        let mut policy = BackupPolicy::default();
        policy.targets.push(NamedTarget { id: "nas".into(), target: BackupTarget::Folder { path: "/nas".into() } });
        policy.schedules.push(orbweave_core::BackupSchedule {
            id: "1".into(),
            cron: "0 3 * * *".into(),
            target: "folder:/nightly".into(),
            ..Default::default()
        });
        let nas = Target::Folder("/nas".into());
        let nightly = Target::Folder("/nightly".into());
        let elsewhere = Target::Folder("/tmp/agent".into());
        assert!(guard_agent(&agent(), &policy, &nas, &json!({})).is_ok());
        assert!(guard_agent(&agent(), &policy, &nightly, &json!({})).is_ok());
        assert!(guard_agent(&agent(), &policy, &Target::Local, &json!({})).is_ok());
        let denied = guard_agent(&agent(), &policy, &elsewhere, &json!({})).unwrap_err();
        assert_eq!(denied.code, ErrorCode::DeniedByPolicy);
        let password = guard_agent(&agent(), &policy, &nas, &json!({ "password": "hunter2" })).unwrap_err();
        assert_eq!(password.code, ErrorCode::DeniedByPolicy);
        let human = Caller::Human(crate::command::Surface::Terminal);
        assert!(guard_agent(&human, &policy, &elsewhere, &json!({ "password": "hunter2" })).is_ok());
    }

    #[derive(Default)]
    struct TestKeychain(std::cell::RefCell<Option<Vec<u8>>>);

    impl Keychain for TestKeychain {
        fn get(&self) -> Result<Option<Vec<u8>>, String> {
            Ok(self.0.borrow().clone())
        }

        fn set(&self, code: &str) -> Result<(), String> {
            *self.0.borrow_mut() = Some(code.as_bytes().to_vec());
            Ok(())
        }
    }

    #[test]
    fn a_new_key_stays_after_a_failed_run_and_its_code_is_told_by_the_next() {
        let keychain = TestKeychain::default();
        let mut key = NewKey::default();
        assert_eq!(key.read_or_make(&keychain, false).err().as_deref(), Some(NO_KEY_YET));
        let first = key.read_or_make(&keychain, true).unwrap();
        let next = key.read_or_make(&keychain, true).unwrap();
        assert_eq!((&next.password, &next.recovery), (&first.password, &first.recovery));
        assert!(next.recovery.is_some());
        assert!(key.read_or_make(&keychain, false).unwrap().recovery.is_none(), "an agent never sees the code");
        key.untold = None;
        let later = key.read_or_make(&keychain, true).unwrap();
        assert_eq!((later.password, later.recovery), (first.password, None));
    }

    #[test]
    fn a_backup_from_another_kind_of_computer_says_so() {
        for what in ["cipher 1 with kdf 1", "aes-256-gcm-dpapi cannot be opened on this OS"] {
            let failure = backup_failure(&BackupError::Crypto(CryptoError::Unsupported(what.into())));
            assert!(failure.line().contains("made on another kind of computer"), "{}", failure.line());
        }
    }

    #[test]
    fn keys_given_or_not_needed_never_touch_the_keychain() {
        let given = writing_key(Some("pw".into()), true, false).unwrap();
        assert_eq!((given.password.as_deref(), given.source, given.recovery), (Some("pw"), "password", None));
        let plain = writing_key(None, false, false).unwrap();
        assert_eq!((plain.password, plain.source), (None, "none"));
    }

    #[test]
    fn agent_restores_never_widen_agent_access() {
        assert_eq!(no_wider(Some(AgentAccess::Full), AgentAccess::ReadOnly), None);
        assert_eq!(no_wider(Some(AgentAccess::Off), AgentAccess::Full), Some(AgentAccess::Off));
        assert_eq!(no_wider(None, AgentAccess::Off), None);
        let mut current = State::default();
        let bank = current.add_space("Bank", "");
        current.space_mut(&bank).unwrap().policy.agent_access = Some(AgentAccess::Off);
        let mut bundle = current.clone();
        bundle.space_mut(&bank).unwrap().policy.agent_access = Some(AgentAccess::Full);
        let extra = bundle.add_space("Extra", "");
        bundle.space_mut(&extra).unwrap().policy.agent_access = Some(AgentAccess::Full);
        keep_agent_access(&current, &mut bundle, AgentAccess::ReadOnly);
        assert_eq!(bundle.space(&bank).unwrap().policy.agent_access, Some(AgentAccess::Off));
        assert_eq!(bundle.space(&extra).unwrap().policy.agent_access, None);
    }

    #[test]
    fn fingerprints_ignore_run_bookkeeping_and_cookie_order() {
        let cookie = |name: &str| CookieRecord {
            name: name.into(),
            value: "v".into(),
            domain: "a.test".into(),
            path: "/".into(),
            expires: None,
            secure: false,
            http_only: false,
            same_site: None,
        };
        let mut input = BackupInput {
            settings: Some(Settings::default()),
            state: Some(State::default()),
            history: None,
            cookies: vec![SpaceCookies { space_id: "s1".into(), cookies: vec![cookie("a"), cookie("b")] }],
            website_data: Vec::new(),
        };
        let first = fingerprint(&input, &Target::Local, true);
        input.cookies[0].cookies.reverse();
        if let Some(settings) = &mut input.settings {
            settings.backup.last_backup_ms = Some(5);
        }
        assert_eq!(fingerprint(&input, &Target::Local, true), first);
        assert_ne!(fingerprint(&input, &Target::Local, false), first);
        input.cookies[0].cookies[0].value = "changed".into();
        assert_ne!(fingerprint(&input, &Target::Local, true), first);
    }

    #[test]
    fn unchanged_runs_need_the_same_fingerprint_and_the_bundle_still_there() {
        let dir = std::env::temp_dir().join(format!("ow-unchanged-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = "orbweave-20261224T131530.042Z.owbk";
        let destination = FolderDestination::new(dir.clone());
        let runs = json!({ "local": { "fingerprint": "abc", "name": name } });
        assert_eq!(unchanged(&runs, "local", "abc", &destination), None);
        std::fs::write(dir.join(name), b"OWBK\x01\x00\x00\x00bundle").unwrap();
        assert_eq!(unchanged(&runs, "local", "abc", &destination).as_deref(), Some(name));
        std::fs::write(dir.join(name), b"").unwrap();
        assert_eq!(unchanged(&runs, "local", "abc", &destination), None, "a damaged bundle is written again");
        std::fs::write(dir.join(name), b"OWBK\x01\x00\x00\x00bundle").unwrap();
        assert_eq!(unchanged(&runs, "local", "abd", &destination), None);
        assert_eq!(unchanged(&runs, "icloud", "abc", &destination), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pre_restore_bundles_stay_for_thirty_days() {
        let dir = std::env::temp_dir().join(format!("ow-pre-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = 1_798_118_130_042;
        let day = orbweave_backup::retention::DAY_MS;
        let name = |ago: i64| orbweave_backup::retention::bundle_file_name(now - ago * day);
        for ago in [1, 29, 31, 90] {
            std::fs::write(dir.join(name(ago)), b"bundle").unwrap();
        }
        let destination = FolderDestination::new(dir.clone());
        let removed = prune_pre_restore(&destination, now).unwrap();
        assert_eq!(removed, vec![name(31), name(90)]);
        std::fs::remove_file(dir.join(name(1))).unwrap();
        std::fs::remove_file(dir.join(name(29))).unwrap();
        std::fs::write(dir.join(name(60)), b"bundle").unwrap();
        assert!(prune_pre_restore(&destination, now).unwrap().is_empty(), "the newest pre-restore bundle always stays");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_codes_are_grouped_hex() {
        let code = recovery_code(&[0xab; 8]);
        assert_eq!(code, "abababab-abababab");
    }

    #[test]
    fn target_ids_stay_unique_and_reuse_known_targets() {
        let mut policy = BackupPolicy::default();
        let icloud = Target::Cloud(targets::Provider::ICloud);
        let id = unique_target_id(&policy, "icloud", &icloud);
        let first = remember_target(&mut policy, id, &icloud, true);
        assert_eq!(first["id"], "icloud");
        assert_eq!(first["default"], true);
        assert_eq!(unique_target_id(&policy, "icloud", &icloud), "icloud");
        let nas = Target::Folder("/nas".into());
        assert_eq!(unique_target_id(&policy, "icloud", &nas), "icloud-2");
        let listed = describe_targets(&policy);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["target"], "icloud");
    }

    #[test]
    fn restored_settings_keep_this_machine_backup_setup() {
        let mut current = Settings::default();
        current.backup.targets.push(NamedTarget { id: "nas".into(), target: BackupTarget::Folder { path: "/nas".into() } });
        current.backup.target = BackupTarget::Icloud;
        let mut restored = Settings::default();
        restored.tabs.sleep_after_minutes = 99;
        let merged = merge_settings(&current, restored);
        assert_eq!(merged.tabs.sleep_after_minutes, 99);
        assert_eq!(merged.backup.target, BackupTarget::Icloud);
        assert_eq!(merged.backup.targets.len(), 1);
    }

    #[test]
    fn a_restore_keeps_the_logins_and_cards_saved_since_and_doubles_none() {
        let login = |id: &str, username: &str| VaultEntry {
            id: id.into(),
            origin: "https://example.com".into(),
            username: username.into(),
            ..Default::default()
        };
        let card = |id: &str| CardEntry { id: id.into(), ..Default::default() };
        let (mut current, mut restored) = (Settings::default(), Settings::default());
        current.page.vault = vec![login("1", "ada"), login("4", "bob")];
        restored.page.vault = vec![login("1", "ada"), login("2", "bob"), login("3", "cleo")];
        current.page.cards = vec![card("c1")];
        restored.page.cards = vec![card("c2")];
        let merged = merge_settings(&current, restored.clone()).page;
        assert_eq!(merged.vault.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), ["1", "4", "3"]);
        assert_eq!(merged.cards.len(), 2);
        assert_eq!(merge_settings(&Settings::default(), restored.clone()).page.vault, restored.page.vault);
    }

    #[test]
    fn spaces_in_a_bundle_are_found_by_id_or_name() {
        let mut state = State::default();
        let id = state.add_space("Reading", "");
        assert_eq!(find_in(&state, &id).map(|s| s.name.as_str()), Some("Reading"));
        assert_eq!(find_in(&state, "reading").map(|s| s.id.clone()), Some(id));
        assert!(find_in(&state, "Play").is_none());
    }

    #[test]
    fn cookies_round_trip_between_the_bundle_and_the_platform() {
        let cookie = Cookie {
            name: "sid".into(),
            value: "1".into(),
            domain: ".a.test".into(),
            path: "/".into(),
            expires: Some(2e9),
            secure: true,
            http_only: true,
            same_site: Some("Lax".into()),
        };
        assert_eq!(to_cookie(to_record(cookie.clone())), cookie);
    }

    #[test]
    fn lines_summarise_results() {
        let run =
            json!({ "name": "orbweave-x.owbk", "target": "local", "size": 2_100_000, "sealed": true, "key": "keychain", "spaces": 3 });
        assert_eq!(run_line(&run), "ok backup orbweave-x.owbk local 2.1 MB sealed (keychain) 3 Spaces");
        assert_eq!(list_lines(&json!({ "target": "icloud", "bundles": [] })), "no backups in icloud");
        assert_eq!(format_ms(1_798_081_200_000), "2026-12-24 03:00 UTC");
        let dry = json!({ "bundle": "b", "dryRun": true, "spaces": ["Work"], "cookies": 4 });
        assert_eq!(restore_line(&dry), "would restore Work from b (4 cookies, 0 visits)");
        let done = json!({ "bundle": "b", "dryRun": false, "scope": "space", "spaces": ["Work"], "undo": "orbweave-u.owbk" });
        assert_eq!(restore_line(&done), "ok restore Work from b (undo: orbweave backup restore orbweave-u.owbk)");
    }
}
