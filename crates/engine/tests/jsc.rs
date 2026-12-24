use std::path::{Path, PathBuf};
use std::process::Command;

const JSC: &str = "/System/Library/Frameworks/JavaScriptCore.framework/Versions/Current/Helpers/jsc";

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn fixtures() -> serde_json::Map<String, serde_json::Value> {
    let dir = crate_dir().join("tests/fixtures");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "html"))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), serde_json::Value::String(read(&path))))
        .collect()
}

fn bundle() -> String {
    let dir = crate_dir();
    let declare = |name: &str, value: &str| format!("const {name} = {value};\n");
    let mut source = read(&dir.join("tests/js/fake_dom.js"));
    source.push('\n');
    source.push_str(&declare("__agentSource", &serde_json::to_string(orbweave_engine::AGENT_JS).unwrap()));
    source.push_str(&declare("__shimSource", &serde_json::to_string(orbweave_engine::PAGE_SHIM_JS).unwrap()));
    source.push_str(&declare("__fixtures", &serde_json::Value::Object(fixtures()).to_string()));
    source.push_str(&declare("__expected", &read(&dir.join("tests/fixtures/expected.json"))));
    source.push_str(&read(&dir.join("tests/js/agent_test.js")));
    source
}

#[test]
fn agent_runtime_passes_the_javascript_suite() {
    if !Path::new(JSC).exists() {
        eprintln!("skipping: {JSC} is not available on this machine");
        return;
    }
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("orbweave-engine-agent-suite.js");
    std::fs::write(&path, bundle()).unwrap();
    let output = Command::new(JSC).arg(&path).output().expect("run jsc");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let summary = stdout.lines().rev().find(|line| line.starts_with("RESULT ")).unwrap_or("");
    assert!(output.status.success() && summary.starts_with("RESULT ok"), "javascript suite failed\n{stdout}\n{stderr}");
    let passed: u32 =
        summary.split("passed=").nth(1).and_then(|rest| rest.split_whitespace().next()).and_then(|n| n.parse().ok()).unwrap_or(0);
    assert!(passed >= 30, "suspiciously few javascript tests ran: {summary}");
    println!("{summary}");
}
