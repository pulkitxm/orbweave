use std::path::{Path, PathBuf};
use std::time::Duration;

use orbweave_core::{BackupTarget, Settings};
use orbweave_platform::{App, FileType, Pick, Reply, WindowId};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::settings::{read, store};
use super::{Spec, field, flag, invalid, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::commands::browse::navigation::expand_home;
use crate::commands::browse::util::caller_window;
use crate::commands::env::util::folder_setting;
use crate::error::{CommandError, ErrorCode, Failure};

const DOWNLOADS: &str = "general.downloads_dir";
const AGENT_FILES: &str = "env.downloads_dir";
const RECORDINGS: &str = "env.recordings_dir";
const UPLOADS: &str = "page.upload_roots";
const BACKUPS: &str = "backup.target";
const PASSWORDS_IN: &str = "passwords.import";
const PASSWORDS_OUT: &str = "passwords.export";
const BOOKMARKS_IN: &str = "bookmarks.import";
const FILES: &[&str] = &[PASSWORDS_IN, PASSWORDS_OUT, BOOKMARKS_IN];
const PLACES: &[&str] = &[DOWNLOADS, AGENT_FILES, RECORDINGS, UPLOADS, BACKUPS, PASSWORDS_IN, PASSWORDS_OUT, BOOKMARKS_IN];
const EXPORT_NAME: &str = "passwords.csv";

const STAND_IN: &str = "ORBWEAVE_TEST_PICK";
const STAND_IN_POLL: Duration = Duration::from_millis(20);

pub fn commands() -> Vec<Command> {
    let spec = Spec {
        id: "settings.choose",
        title: "Choose folder or file",
        summary: "Open the system dialog for a setting that holds a folder and store the answer",
        when_to_use: "Only for people, who pick a place by hand; agents set the value with settings_set",
        group: "settings",
        cli: &["settings", "choose"],
        positionals: &["key"],
        params: vec![
            Field::required("key", "Setting to choose for; the password and bookmark places only return a file", Shape::one_of(PLACES)),
            Field::optional("reveal", "Show the stored folder in the file manager instead of choosing", Shape::Bool)
                .with_default(json!(false)),
        ],
        output: Shape::object(vec![
            Field::required("key", "The setting named", Shape::string()),
            Field::optional("path", "The chosen or shown place, left out when the dialog was closed", Shape::string()),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[
            Example {
                summary: "Choose where downloads go",
                args: r#"{"key":"general.downloads_dir"}"#,
                cli: "settings choose general.downloads_dir",
            },
            Example {
                summary: "Show the recordings folder",
                args: r#"{"key":"env.recordings_dir","reveal":true}"#,
                cli: "settings choose env.recordings_dir --reveal",
            },
        ],
    };
    vec![Command::new(spec.build(), choose).with_text(|value| match field(value, "path") {
        "" => "ok nothing chosen".to_owned(),
        path => format!("ok {} {path}", field(value, "key")),
    })]
}

fn stored_folder(settings: &Settings, key: &str) -> Option<PathBuf> {
    match key {
        DOWNLOADS => folder_setting(settings.general.downloads_dir.as_deref()),
        AGENT_FILES => folder_setting(settings.env.downloads_dir.as_deref()),
        RECORDINGS => folder_setting(settings.env.recordings_dir.as_deref()),
        UPLOADS => settings.page.upload_roots.last().map(|folder| expand_home(folder)),
        BACKUPS => match &settings.backup.target {
            BackupTarget::Folder { path } => Some(expand_home(path)),
            _ => None,
        },
        _ => None,
    }
}

fn csv() -> Vec<FileType> {
    vec![FileType { name: "CSV files".into(), extensions: vec!["csv".into()] }]
}

fn pick_for(settings: &Settings, key: &str) -> Pick {
    match key {
        PASSWORDS_IN => Pick::Files { multiple: false, types: csv() },
        BOOKMARKS_IN => Pick::Files { multiple: false, types: Vec::new() },
        PASSWORDS_OUT => Pick::Save { suggested: orbweave_sys::paths::home_dir().join(EXPORT_NAME), types: csv() },
        _ => Pick::Folder { start: stored_folder(settings, key) },
    }
}

fn value_for(settings: &Settings, key: &str, path: &str) -> Result<Option<Value>, Failure> {
    Ok(match key {
        file if FILES.contains(&file) => None,
        BACKUPS => Some(json!({ "kind": "folder", "path": path })),
        UPLOADS => {
            let mut folders = read(settings, key)?.as_array().cloned().unwrap_or_default();
            if !folders.contains(&json!(path)) {
                folders.push(json!(path));
            }
            Some(json!(folders))
        }
        _ => Some(json!(path)),
    })
}

fn problem(message: impl Into<String>) -> Failure {
    Failure::Command(CommandError::new(ErrorCode::NotActionable, message))
}

fn reveal(ctx: &mut Ctx<'_>, key: &str) -> Result<Value, Failure> {
    if FILES.contains(&key) {
        return Err(invalid(format!("{key} holds no folder to show")));
    }
    let missing = |message: String| Failure::Command(CommandError::not_found(message).with_hint(format!("settings choose {key}")));
    let folder = stored_folder(&ctx.browser.settings, key).ok_or_else(|| missing(format!("no folder is chosen for {key}")))?;
    if !folder.is_dir() {
        return Err(missing(format!("there is no folder at {}", folder.display())));
    }
    ctx.app.reveal_path(&folder);
    Ok(json!({ "key": key, "path": folder.display().to_string() }))
}

fn choose(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let key = text(&args, "key").unwrap_or_default().to_owned();
    if flag(&args, "reveal").unwrap_or_default() {
        return responder.send(reveal(ctx, &key));
    }
    if ctx.browser.data.choosing {
        return responder
            .fail(CommandError::new(ErrorCode::DialogOpen, "another folder or file dialog is open").with_hint("answer or close it first"));
    }
    let Some(window) = caller_window(ctx.browser, ctx.caller) else {
        return responder.send(Err(problem("choosing a folder or file needs an open window")));
    };
    ctx.browser.data.choosing = true;
    let pick = pick_for(&ctx.browser.settings, &key);
    let caller = ctx.caller.clone();
    let reply: Reply<Vec<PathBuf>> = Box::new(move |app, paths| {
        crate::browser::with(app, move |browser, app| {
            browser.data.choosing = false;
            let mut ctx = Ctx { app, browser, caller: &caller };
            responder.send(answered(&mut ctx, &key, paths));
        });
    });
    match std::env::var_os(STAND_IN).filter(|_| cfg!(debug_assertions)) {
        Some(folder) => pretend(ctx.browser, ctx.app, window, folder.into(), &pick, reply),
        None => ctx.app.pick(Some(window), pick, reply),
    }
}

fn answered(ctx: &mut Ctx<'_>, key: &str, paths: Result<Vec<PathBuf>, String>) -> Result<Value, Failure> {
    let paths = paths.map_err(problem)?;
    let Some(path) = paths.first() else {
        return Ok(json!({ "key": key }));
    };
    let name = path.to_str().ok_or_else(|| problem(format!("the name of {} is not valid text", path.display())))?;
    if key == PASSWORDS_OUT && path.exists() {
        return Err(problem(format!("{name} already exists; choose a new name")));
    }
    if let Some(value) = value_for(&ctx.browser.settings, key, name)? {
        store(ctx, key, value)?;
    }
    Ok(json!({ "key": key, "path": name }))
}

fn described(pick: &Pick) -> Value {
    match pick {
        Pick::Folder { start } => json!({ "pick": "folder", "start": start }),
        Pick::Files { multiple, types } => json!({ "pick": "files", "multiple": multiple, "types": extensions(types) }),
        Pick::Save { suggested, types } => json!({ "pick": "save", "start": suggested, "types": extensions(types) }),
    }
}

fn extensions(types: &[FileType]) -> Vec<&String> {
    types.iter().flat_map(|kind| &kind.extensions).collect()
}

fn pretend(browser: &mut Browser, app: &mut App, window: WindowId, folder: PathBuf, pick: &Pick, reply: Reply<Vec<PathBuf>>) {
    let _ = std::fs::write(folder.join("asked.json"), described(pick).to_string());
    wait_for_answer(browser, app, window, folder, reply);
}

fn take_answer(folder: &Path) -> Option<Vec<PathBuf>> {
    let file = folder.join("answer.json");
    let answer = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
    let _ = std::fs::remove_file(file);
    Some(answer)
}

fn wait_for_answer(browser: &mut Browser, app: &mut App, window: WindowId, folder: PathBuf, reply: Reply<Vec<PathBuf>>) {
    let closed = browser.windows.by_id(window).is_none().then(Vec::new);
    if let Some(paths) = closed.or_else(|| take_answer(&folder)) {
        let _ = std::fs::remove_file(folder.join("asked.json"));
        return reply(app, Ok(paths));
    }
    browser.timers.after(STAND_IN_POLL, Box::new(move |browser, app| wait_for_answer(browser, app, window, folder, reply)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_but_the_files_is_a_setting() {
        for key in PLACES.iter().filter(|key| !FILES.contains(key)) {
            assert!(read(&Settings::default(), key).is_ok(), "{key}");
            assert!(matches!(pick_for(&Settings::default(), key), Pick::Folder { start: None }), "{key}");
        }
    }

    #[test]
    fn a_dialog_starts_at_the_stored_folder() {
        let mut settings = Settings::default();
        settings.general.downloads_dir = Some("~/web".into());
        settings.backup.target = BackupTarget::Folder { path: "/nas".into() };
        let home = orbweave_sys::paths::home_dir().join("web");
        assert_eq!(pick_for(&settings, DOWNLOADS), Pick::Folder { start: Some(home) });
        assert_eq!(pick_for(&settings, BACKUPS), Pick::Folder { start: Some("/nas".into()) });
    }

    #[test]
    fn answers_take_the_shape_of_their_setting() {
        let mut settings = Settings::default();
        settings.page.upload_roots = vec!["/a".into()];
        let value = |key: &str, path: &str| value_for(&settings, key, path).unwrap();
        assert_eq!(value(UPLOADS, "/b"), Some(json!(["/a", "/b"])));
        assert_eq!(value(UPLOADS, "/a"), Some(json!(["/a"])));
        assert_eq!(value(BACKUPS, "/nas"), Some(json!({ "kind": "folder", "path": "/nas" })));
        assert_eq!(value(RECORDINGS, "/r"), Some(json!("/r")));
        assert_eq!(value(PASSWORDS_IN, "/p.csv"), None);
    }
}
