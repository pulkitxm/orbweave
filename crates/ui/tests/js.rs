#[path = "../../engine/tests/shell/mod.rs"]
mod shell;

use std::path::{Path, PathBuf};
use std::process::Command;

const LOGIC_MODULES: [&str; 16] = [
    "bridge.js",
    "format.js",
    "theme.js",
    "layout.js",
    "diff.js",
    "tree.js",
    "palette.js",
    "gesture.js",
    "agents.js",
    "privacy.js",
    "settings-fields.js",
    "settings-model.js",
    "start.js",
    "tasks.js",
    "import.js",
    "library.js",
];

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn test_files() -> Vec<PathBuf> {
    let dir = crate_dir().join("tests/js");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("tests/js exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.to_string_lossy().ends_with(".test.js"))
        .collect();
    files.sort();
    files
}

#[test]
fn logic_modules_pass_under_jsc() {
    let Some(jsc) = shell::javascript_shell("the logic suite of the browser interface") else {
        return;
    };
    let mut args = vec![crate_dir().join("tests/js/harness.js")];
    args.extend(LOGIC_MODULES.iter().map(|m| crate_dir().join("assets").join(m)));
    args.push(crate_dir().join("tests/js/fixtures.js"));
    args.extend(test_files());
    args.push(crate_dir().join("tests/js/run.js"));
    let output = Command::new(&jsc).args(&args).output().expect("jsc runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("{stdout}");
    let summary = stdout.lines().find(|l| l.starts_with("js tests: ")).unwrap_or_else(|| panic!("no summary from jsc\n{stdout}\n{stderr}"));
    assert!(output.status.success(), "jsc failed\n{stdout}\n{stderr}");
    assert!(summary.ends_with(" 0 failed"), "{stdout}");
    assert!(!summary.starts_with("js tests: 0 passed"), "{stdout}");
}

#[test]
fn no_function_of_a_file_replaces_another() {
    for entry in std::fs::read_dir(crate_dir().join("assets")).expect("assets exist") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_none_or(|extension| extension != "js") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("a script");
        let named = |line: &str| {
            let line = line.strip_prefix("  ")?;
            let rest = line.strip_prefix("async ").unwrap_or(line).strip_prefix("function ")?;
            rest.split_once('(').map(|(name, _)| name.to_owned())
        };
        let mut names = std::collections::HashSet::new();
        for name in source.lines().filter_map(named) {
            assert!(names.insert(name.clone()), "{} has two functions called {name}", path.display());
        }
    }
}

#[test]
fn every_logic_module_is_a_served_asset() {
    for module in LOGIC_MODULES {
        assert!(orbweave_ui::asset(module).is_some(), "{module} is not served");
    }
}
