use orbweave_backup::bundle::read_header;
use orbweave_backup::contents::{BackupInput, CookieRecord, SpaceCookies, WebsiteData};
use orbweave_backup::targets::{Destination, FolderDestination};
use orbweave_backup::{BackupOptions, Error, create_backup, restore_latest, run_backup};
use orbweave_core::{Section, Settings, State, Tab};
use std::path::{Path, PathBuf};

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ow-it-{tag}-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn sample_state() -> State {
    let mut state = State::default();
    let space = state.active_space.clone();
    let folder = state.create_folder(&space, "Research", Section::Pinned, None).unwrap();
    state.open_tab(&space, Tab::new("https://example.com/docs"), Section::Pinned, Some(&folder), None).unwrap();
    state.open_tab(&space, Tab::new("https://example.org"), Section::Today, None, None).unwrap();
    state
}

fn sample_input(website: &Path, state: &State) -> BackupInput {
    let mut settings = Settings::default();
    settings.backup.keep = 3;
    write(&website.join("LocalStorage/localstorage.sqlite3"), b"local storage bytes");
    write(&website.join("IndexedDB/https_example.com_0/db.sqlite3"), &vec![42u8; 2_000_000]);
    write(&website.join("NetworkCache/Version 17/Blobs/abc"), b"cache that must not travel");
    let cookie = CookieRecord {
        name: "sid".into(),
        value: "synthetic-session-value".into(),
        domain: ".example.com".into(),
        path: "/".into(),
        expires: Some(1_900_000_000.0),
        secure: true,
        http_only: true,
        same_site: Some("Lax".into()),
    };
    BackupInput {
        settings: Some(settings),
        state: Some(state.clone()),
        history: Some(serde_json::json!({ "entries": [{ "url": "https://example.com", "visits": 3 }] })),
        cookies: vec![SpaceCookies { space_id: state.spaces[0].id.clone(), cookies: vec![cookie] }],
        website_data: vec![WebsiteData { space_id: state.spaces[0].id.clone(), dir: website.to_path_buf() }],
    }
}

#[test]
fn encrypted_backup_restores_everything() {
    let root = temp("full");
    let state = sample_state();
    let input = sample_input(&root.join("site-data"), &state);
    let destination = FolderDestination::new(root.join("cloud").join("orbweave"));
    let options = BackupOptions { password: Some("a long synthetic passphrase".into()), compress: true };

    let report = run_backup(&input, &destination, &options, 3).unwrap();
    assert!(report.manifest.holds_sessions());
    assert!(report.manifest.sealing.is_some());
    assert!(report.skipped.iter().any(|s| s.reason == "cache"));
    let stored = destination.dir().join(&report.name);
    let header = read_header(&stored).unwrap();
    assert!(header.sealed && header.compressed);
    let raw = std::fs::read(&stored).unwrap();
    assert!(!raw.windows(23).any(|w| w == b"synthetic-session-value"));
    assert!(raw.len() < 200_000);

    assert!(matches!(restore_latest(&destination, None, &root.join("nope")), Err(Error::PasswordRequired)));
    assert!(restore_latest(&destination, Some("not the passphrase"), &root.join("nope")).is_err());
    assert!(!root.join("nope").exists());

    let staging = root.join("staging");
    let restored = restore_latest(&destination, Some("a long synthetic passphrase"), &staging).unwrap();
    assert_eq!(restored.dir, staging);
    assert_eq!(restored.state.as_ref().unwrap().spaces, state.spaces);
    assert_eq!(restored.settings.as_ref().unwrap().backup.keep, 3);
    assert_eq!(restored.history.as_ref().unwrap()["entries"][0]["visits"], 3);
    assert_eq!(restored.cookies.len(), 1);
    assert_eq!(restored.cookies[0].cookies[0].value, "synthetic-session-value");
    assert!(restored.cookies[0].cookies[0].http_only);
    assert_eq!(restored.website_data.len(), 1);
    let (space, dir) = &restored.website_data[0];
    assert_eq!(space, &state.spaces[0].id);
    assert_eq!(std::fs::read(dir.join("LocalStorage/localstorage.sqlite3")).unwrap(), b"local storage bytes");
    assert_eq!(std::fs::read(dir.join("IndexedDB/https_example.com_0/db.sqlite3")).unwrap().len(), 2_000_000);
    assert!(!dir.join("NetworkCache").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sessions_require_a_password_but_settings_do_not() {
    let root = temp("pw");
    let state = sample_state();
    let input = sample_input(&root.join("site-data"), &state);
    assert!(matches!(create_backup(&input, &root, &BackupOptions::default()), Err(Error::PasswordRequired)));
    let settings_only = BackupInput { settings: Some(Settings::default()), state: Some(state.clone()), ..Default::default() };
    let created = create_backup(&settings_only, &root, &BackupOptions { password: None, compress: true }).unwrap();
    assert!(!read_header(&created.path).unwrap().sealed);
    let restored = orbweave_backup::restore::restore(&created.path, None, &root.join("staging")).unwrap();
    assert_eq!(restored.state.unwrap().spaces, state.spaces);
    assert!(restored.cookies.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn retention_keeps_the_newest_bundles() {
    let root = temp("keep");
    let destination = FolderDestination::new(root.join("dest"));
    let input = BackupInput { settings: Some(Settings::default()), ..Default::default() };
    let mut names = Vec::new();
    for _ in 0..4 {
        names.push(run_backup(&input, &destination, &BackupOptions::default(), 2).unwrap().name);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let left: Vec<String> = destination.list().unwrap().into_iter().map(|b| b.name).collect();
    assert_eq!(left, vec![names[3].clone(), names[2].clone()]);
    std::fs::remove_dir_all(root).unwrap();
}
