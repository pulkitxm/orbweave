#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const BENCH: &str = env!("CARGO_BIN_EXE_bench");

struct Results(PathBuf);

impl Results {
    fn new(name: &str) -> Results {
        let dir = std::env::temp_dir().join(format!("bench-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Results(dir)
    }

    fn json(&self, suite: &str) -> (Value, String) {
        let run = std::fs::read_dir(&self.0).unwrap().flatten().next().expect("a results directory").path();
        let doc = std::fs::read_to_string(run.join(format!("{suite}.json"))).unwrap();
        (serde_json::from_str(&doc).unwrap(), std::fs::read_to_string(run.join(format!("{suite}.md"))).unwrap())
    }
}

impl Drop for Results {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn orbweave() -> PathBuf {
    let app = Path::new(BENCH).with_file_name("orbweave");
    assert!(app.is_file(), "{} is missing: run cargo build -p orbweave, or test the whole workspace", app.display());
    app
}

fn bench(suite: &str, args: &[&str]) -> Results {
    let results = Results::new(suite);
    let out = Command::new(BENCH)
        .arg(suite)
        .args(["--runs", "1", "--warmup", "0", "--browsers", "orbweave,brave", "--browser-path", "brave=/nonexistent/brave"])
        .args(args)
        .arg("--app")
        .arg(orbweave())
        .arg("--out")
        .arg(&results.0)
        .output()
        .unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "bench {suite} failed\n{stdout}\n{stderr}");
    assert!(stdout.contains(&format!("Not measured: {suite} (brave): nothing at /nonexistent/brave")), "{stdout}");
    results
}

fn median(doc: &Value, scenario: &str, metric: &str) -> f64 {
    let result = doc["results"].as_array().unwrap().iter().find(|r| r["scenario"] == scenario && r["metric"] == metric);
    let result = result.unwrap_or_else(|| panic!("no {scenario} {metric} in {doc:#}"));
    assert_eq!(result["summary"]["n"], result["samples"].as_array().unwrap().len());
    result["summary"]["median"].as_f64().unwrap()
}

#[test]
fn page_loads_are_measured_over_the_local_corpus() {
    let results = bench("load", &["--pages", "2"]);
    let (doc, table) = results.json("load");
    assert_eq!(doc["schema"], "bench-result/v1");
    assert!(doc["machine"]["cores"].as_u64().is_some_and(|cores| cores > 0));
    assert!(doc["machine"]["os"].is_string() && doc["machine"]["kernel"].is_string());
    assert!(doc["browsers"][0]["version"].as_str().is_some_and(|version| version.starts_with("orbweave ")));
    let pages = median(&doc, "article-1", "load.load_event_ns") + median(&doc, "docs", "load.load_event_ns");
    let total = median(&doc, "all_pages", "load.load_event_total_ns");
    assert!((total - pages).abs() < 1.0, "{total} is not the sum of the pages, {pages}");
    assert!(median(&doc, "article-1", "load.request_to_load_ns") > 0.0);
    assert!(table.contains("| all_pages | load.load_event_total_ns | orbweave | 1 |"), "{table}");
}

#[test]
fn memory_is_measured_before_and_after_tabs_sleep() {
    let results = bench("sleep", &["--tabs", "3", "--sleep-after", "20"]);
    let (doc, _) = results.json("sleep");
    assert_eq!(doc["config"]["memory_measure"], "PSS");
    assert_eq!(median(&doc, "sleep_3", "sleep.tabs_slept"), 2.0);
    assert!(median(&doc, "sleep_3", "sleep.processes_asleep") < median(&doc, "sleep_3", "sleep.processes_awake"));
    assert!(median(&doc, "sleep_3", "sleep.asleep_bytes") > 0.0);
}
