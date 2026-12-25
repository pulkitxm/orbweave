#![cfg(any(target_os = "macos", target_os = "linux"))]

mod page;
mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use page::{App, default_settings};
use serde_json::{Value, json};
use support::{BINARY, Run, command};

const PTY: &str = "import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], sys.argv[1:])
while True:
    try:
        chunk = os.read(fd, 65536)
    except OSError:
        break
    if not chunk:
        break
    os.write(1, chunk)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))";

const ROWS: &str = "name,url,username,password,note\r\n\
    Example,https://example.com/login,ada,\"synthetic,\"\"one\"\"\",\r\n\
    Other,https://other.test/,grace,=synthetic-two,\"a\nnote\"\r\n\
    Local,http://127.0.0.1:8000/,ada,\" synthetic three \",\r\n\
    Empty,https://empty.test/,ada,,\r\n";

const PASSWORDS: &[&str] = &["synthetic,\"one\"", "=synthetic-two", " synthetic three "];

fn as_person(app: &App, args: &[&str]) -> Run {
    let output = command(app.data_dir())
        .get_envs()
        .fold(&mut std::process::Command::new("python3"), |python, (key, value)| match value {
            Some(value) => python.env(key, value),
            None => python.env_remove(key),
        })
        .args(["-I", "-c", PTY, BINARY])
        .args(args)
        .arg("--no-launch")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("python3 runs the pty");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Run { status: output.status.code(), stdout: text.clone(), stderr: text }
}

fn person_json(app: &App, args: &[&str]) -> Value {
    let run = as_person(app, &[args, &["--json"]].concat());
    assert!(run.ok(), "{args:?} failed with {:?}: {}", run.status, run.stderr);
    run.json()
}

fn counts(added: u64, updated: u64, unchanged: u64, skipped: u64) -> Value {
    json!({ "added": added, "updated": updated, "unchanged": unchanged, "skipped": skipped })
}

fn path_text(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

fn app_with(rows: &str, name: &str) -> App {
    let app = App::launch_with(default_settings(), Some(json!({})));
    std::fs::write(app.file(name), rows).expect("write the CSV file");
    app
}

fn vault_size(app: &App) -> usize {
    app.json(&["vault", "list"])["entries"].as_array().map_or(0, Vec::len)
}

fn secrets(app: &App) -> Vec<String> {
    let stored: Value = serde_json::from_slice(&std::fs::read(app.file("vault.json")).expect("read the vault")).expect("vault JSON");
    let mut values: Vec<String> =
        stored.as_object().into_iter().flatten().filter_map(|(_, value)| value.as_str().map(str::to_owned)).collect();
    values.sort();
    values
}

fn saved_text(folder: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let kind = entry.file_type().expect("file type");
        if kind.is_dir() {
            text.push_str(&saved_text(&entry.path()));
        } else if kind.is_file() {
            text.push_str(&String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap_or_default()));
        }
    }
    text
}

fn wait_for_settings(app: &App, needle: &str) -> String {
    let started = Instant::now();
    loop {
        let settings = std::fs::read_to_string(app.data_dir().join("settings.json")).unwrap_or_default();
        if settings.contains(needle) {
            return settings;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "settings.json never held {needle}: {settings}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_person_imports_a_file_once_and_no_password_reaches_the_data_folder() {
    let app = app_with(ROWS, "in.csv");
    let file = app.file("in.csv");
    let file = path_text(&file);

    assert_eq!(person_json(&app, &["vault", "import", file, "--dry-run"]), counts(3, 0, 0, 1));
    assert_eq!(vault_size(&app), 0);
    assert!(secrets(&app).is_empty());

    assert_eq!(person_json(&app, &["vault", "import", file]), counts(3, 0, 0, 1));
    assert_eq!(vault_size(&app), 3);
    assert_eq!(secrets(&app), [PASSWORDS[2], PASSWORDS[1], PASSWORDS[0]]);

    assert_eq!(person_json(&app, &["vault", "import", file]), counts(0, 0, 3, 1));
    assert_eq!(vault_size(&app), 3);

    std::fs::write(file, ROWS.replace("=synthetic-two", "=synthetic-new")).expect("change the CSV file");
    assert_eq!(person_json(&app, &["vault", "import", file, "--dry-run"]), counts(0, 1, 2, 1));
    assert_eq!(person_json(&app, &["vault", "import", file]), counts(0, 1, 2, 1));

    let settings = wait_for_settings(&app, "https://other.test");
    assert!(!settings.contains("synthetic"), "{settings}");
    assert!(!app.cli(&["vault", "import", file]).ok());
    let audit = app.json(&["audit", "read"]).to_string();
    assert!(audit.contains("vault_import") && !audit.contains("synthetic"), "{audit}");
    assert!(!saved_text(app.data_dir()).contains("synthetic"));
}

#[test]
fn an_exported_file_imports_the_same_logins_elsewhere() {
    let exported = {
        let app = app_with(&format!("{ROWS}Bank,https://bank.test,ada,synthetic-four,\r\n"), "in.csv");
        person_json(&app, &["vault", "import", path_text(&app.file("in.csv"))]);
        person_json(
            &app,
            &["vault", "save", "bank.test", "--username", "ada", "--password", "synthetic-four", "--totp", "GEZDGNBVGY3TQOJQ"],
        );
        let out = app.file("out.csv");
        let written = person_json(&app, &["vault", "export", path_text(&out)]);
        assert_eq!(written, json!({ "path": path_text(&out), "logins": 4 }));
        assert_eq!(std::fs::metadata(&out).expect("the export").permissions().mode() & 0o777, 0o600);
        let exported = std::fs::read_to_string(&out).expect("read the export");
        let again = as_person(&app, &["vault", "export", path_text(&out)]);
        assert!(!again.ok(), "{}", again.stdout);
        assert_eq!(std::fs::read_to_string(&out).expect("read the export"), exported);
        assert_eq!(person_json(&app, &["vault", "import", path_text(&out)]), counts(0, 0, 4, 0));
        exported
    };
    let app = app_with(&exported, "moved.csv");
    assert_eq!(person_json(&app, &["vault", "import", path_text(&app.file("moved.csv"))]), counts(4, 0, 0, 0));
    assert_eq!(secrets(&app), [PASSWORDS[2], PASSWORDS[1], "GEZDGNBVGY3TQOJQ", PASSWORDS[0], "synthetic-four"]);
    let out = app.file("out.csv");
    person_json(&app, &["vault", "export", path_text(&out)]);
    assert_eq!(std::fs::read_to_string(&out).expect("read the export"), exported);
}

#[test]
fn agents_and_unusable_files_are_refused() {
    let app = app_with(ROWS, "in.csv");
    let (file, out) = (app.file("in.csv"), app.file("out.csv"));
    for args in [["vault", "import", path_text(&file)], ["vault", "export", path_text(&out)]] {
        let refused = app.cli(&args);
        assert!(!refused.ok(), "{}", refused.stdout);
        assert!(refused.stderr.contains("denied_by_policy"), "{}", refused.stderr);
    }
    assert!(!out.exists());
    assert_eq!(vault_size(&app), 0);

    let relative = as_person(&app, &["vault", "import", "in.csv"]);
    assert!(!relative.ok() && relative.stderr.contains("absolute"), "{}", relative.stderr);
    std::fs::write(&file, "https://example.com,ada,synthetic-secret\n").expect("write the CSV file");
    let unnamed = as_person(&app, &["vault", "import", path_text(&file)]);
    assert!(!unnamed.ok() && unnamed.stderr.contains("web address column"), "{}", unnamed.stderr);
    assert!(!unnamed.stderr.contains("synthetic"), "{}", unnamed.stderr);
}

#[test]
fn an_export_without_every_secret_leaves_no_file() {
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": { "vault": [
            { "id": "c1", "origin": "https://example.com", "username": "ada", "totp": false },
            { "id": "c2", "origin": "https://other.test", "username": "ada", "totp": false }
        ] }
    });
    let app = App::launch_with(settings, Some(json!({ "c1:password": "synthetic-one" })));
    let out = app.file("out.csv");
    let refused = as_person(&app, &["vault", "export", path_text(&out)]);
    assert!(!refused.ok() && refused.stderr.contains("c2"), "{}", refused.stderr);
    assert!(!refused.stderr.contains("synthetic"), "{}", refused.stderr);
    assert!(!out.exists());
}
