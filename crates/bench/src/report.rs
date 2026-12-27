use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::machine;
use crate::stats;

pub struct Metric<'a> {
    pub metric: &'a str,
    pub scenario: &'a str,
    pub browser: &'a str,
    pub unit: &'a str,
    pub smaller_is_better: bool,
}

pub struct Run {
    pub suite: String,
    pub started_secs: i64,
    pub machine: Value,
    pub preflight: Value,
    pub config: Value,
    pub browsers: Vec<Value>,
    pub results: Vec<Value>,
    pub notes: Vec<String>,
    pub not_measured: Vec<Value>,
}

impl Run {
    pub fn new(suite: &str, started_secs: i64, machine: Value, preflight: Value, config: Value) -> Run {
        Run {
            suite: suite.to_owned(),
            started_secs,
            machine,
            preflight,
            config,
            browsers: Vec::new(),
            results: Vec::new(),
            notes: Vec::new(),
            not_measured: Vec::new(),
        }
    }

    pub fn add(&mut self, metric: Metric<'_>, samples: &[f64], conditions: &[Value], extra: Value) {
        let mut entry = Map::new();
        entry.insert("metric".into(), json!(metric.metric));
        entry.insert("scenario".into(), json!(metric.scenario));
        entry.insert("browser".into(), json!(metric.browser));
        entry.insert("unit".into(), json!(metric.unit));
        entry.insert("direction".into(), json!(if metric.smaller_is_better { "smaller_is_better" } else { "bigger_is_better" }));
        entry.insert("samples".into(), json!(samples));
        entry.insert("summary".into(), stats::summary(samples));
        entry.insert("sample_conditions".into(), Value::Array(conditions.to_vec()));
        if let Value::Object(extra) = extra {
            for (key, value) in extra {
                entry.insert(key, value);
            }
        }
        self.results.push(Value::Object(entry));
    }

    pub fn is_empty(&self) -> bool {
        self.results.iter().all(|r| r["samples"].as_array().is_none_or(Vec::is_empty))
    }

    pub fn skip(&mut self, what: &str, browser: &str, why: &str) {
        let entry = json!({ "what": what, "browser": browser, "why": why });
        if !self.not_measured.contains(&entry) {
            self.not_measured.push(entry);
        }
    }

    pub fn to_json(&self) -> Value {
        let date = machine::iso_utc(self.started_secs);
        let git = machine::git();
        let id = self.machine["id"].as_str().unwrap_or("unknown");
        json!({
            "schema": "bench-result/v1",
            "suite": self.suite,
            "run_id": format!("{date}-{id}-{}", git["sha"].as_str().unwrap_or("nogit")),
            "started": date,
            "finished": machine::iso_utc(orbweave_sys::now_secs()),
            "git": git,
            "machine": self.machine,
            "preflight": self.preflight,
            "harness": {"version": env!("CARGO_PKG_VERSION"), "profile": if cfg!(debug_assertions) { "debug" } else { "release" }},
            "config": self.config,
            "browsers": self.browsers,
            "results": self.results,
            "not_measured": self.not_measured,
            "notes": self.notes,
        })
    }

    pub fn write(&self, out: &Path) -> std::io::Result<PathBuf> {
        let time = machine::iso_utc(self.started_secs).replace(':', "");
        let dir = out.join(format!("{time}-{}", self.machine["id"].as_str().unwrap_or("unknown")));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.json", self.suite));
        let doc = self.to_json();
        std::fs::write(&path, format!("{doc:#}\n"))?;
        std::fs::write(path.with_extension("md"), markdown(&doc))?;
        Ok(path)
    }
}

pub fn scale(unit: &str) -> (f64, &'static str) {
    match unit {
        "ns" => (1e6, "ms"),
        "bytes" => (1_048_576.0, "MiB"),
        "pct" => (1.0, "%"),
        "per_s" => (1.0, "/s"),
        "ratio" => (1.0, ""),
        "count" => (1.0, ""),
        _ => (1.0, ""),
    }
}

pub fn format_value(value: Option<f64>, unit: &str) -> String {
    let Some(value) = value else { return "n/a".into() };
    let (divisor, suffix) = scale(unit);
    let scaled = value / divisor;
    let digits = if scaled.abs() >= 100.0 {
        0
    } else if scaled.abs() >= 10.0 {
        1
    } else if scaled.abs() >= 0.1 {
        2
    } else {
        3
    };
    let number = format!("{scaled:.digits$}");
    if suffix.is_empty() {
        number
    } else if suffix == "%" || suffix == "/s" {
        format!("{number}{suffix}")
    } else {
        format!("{number} {suffix}")
    }
}

const COLUMNS: [&str; 9] = ["Scenario", "Metric", "Browser", "Samples", "Median", "Min", "Max", "MAD", "95% CI of median"];

pub fn rows(results: &[Value]) -> Vec<[String; 9]> {
    results
        .iter()
        .map(|r| {
            let unit = r["unit"].as_str().unwrap_or("");
            let s = &r["summary"];
            let ci = s["ci95"].as_array().map_or("n/a".to_string(), |ci| {
                format!(
                    "{} to {}",
                    format_value(ci.first().and_then(Value::as_f64), unit),
                    format_value(ci.get(1).and_then(Value::as_f64), unit)
                )
            });
            [
                r["scenario"].as_str().unwrap_or("").to_owned(),
                r["metric"].as_str().unwrap_or("").to_owned(),
                r["browser"].as_str().unwrap_or("").to_owned(),
                s["n"].to_string(),
                format_value(s["median"].as_f64(), unit),
                format_value(s["min"].as_f64(), unit),
                format_value(s["max"].as_f64(), unit),
                format_value(s["mad"].as_f64(), unit),
                ci,
            ]
        })
        .collect()
}

fn list<'a>(doc: &'a Value, key: &str) -> &'a [Value] {
    doc[key].as_array().map_or(&[], Vec::as_slice)
}

pub fn markdown(doc: &Value) -> String {
    let word = |value: &Value| value.as_str().unwrap_or("unknown").to_owned();
    let machine = &doc["machine"];
    let mut text = format!(
        "## {}\n\n{}, {}, {}, started {}\n",
        word(&doc["suite"]),
        word(&machine["model"]),
        word(&machine["cpu"]),
        word(&machine["os"]),
        word(&doc["started"])
    );
    let versions: Vec<String> = list(doc, "browsers").iter().map(|b| format!("{}: {}", word(&b["id"]), word(&b["version"]))).collect();
    text.push_str(&format!("\nBrowsers: {}\n", versions.join("; ")));
    if let Some(measure) = doc["config"]["memory_measure"].as_str() {
        text.push_str(&format!("\nMemory is {measure} summed over every process of the browser.\n"));
    }
    text.push_str(&format!("\n| {} |\n|{}\n", COLUMNS.join(" | "), "---|".repeat(COLUMNS.len())));
    for row in rows(list(doc, "results")) {
        text.push_str(&format!("| {} |\n", row.join(" | ")));
    }
    for skipped in list(doc, "not_measured") {
        text.push_str(&format!("\nNot measured: {} ({}): {}\n", word(&skipped["what"]), word(&skipped["browser"]), word(&skipped["why"])));
    }
    text
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn cell(result: &Value) -> String {
    let unit = result["unit"].as_str().unwrap_or("");
    let s = &result["summary"];
    let n = s["n"].as_u64().unwrap_or(0);
    if n == 0 {
        return "not measured".into();
    }
    let median = format_value(s["median"].as_f64(), unit);
    if n == 1 {
        return median;
    }
    format!("{median} ({} to {}, n={n})", format_value(s["min"].as_f64(), unit), format_value(s["max"].as_f64(), unit))
}

pub fn comparison_html(doc: &Value) -> String {
    let results = list(doc, "results");
    let mut browsers: Vec<String> = Vec::new();
    let mut rows: Vec<(String, String)> = Vec::new();
    for r in results {
        let browser = r["browser"].as_str().unwrap_or("").to_owned();
        if !browsers.contains(&browser) {
            browsers.push(browser);
        }
        let key = (r["scenario"].as_str().unwrap_or("").to_owned(), r["metric"].as_str().unwrap_or("").to_owned());
        if !rows.contains(&key) {
            rows.push(key);
        }
    }
    let mut text = String::from("<table>\n<thead><tr><th>Scenario</th><th>Metric</th>");
    for browser in &browsers {
        text.push_str(&format!("<th>{}</th>", escape(browser)));
    }
    text.push_str("</tr></thead>\n<tbody>\n");
    for (scenario, metric) in &rows {
        text.push_str(&format!("<tr><td><code>{}</code></td><td><code>{}</code></td>", escape(scenario), escape(metric)));
        for browser in &browsers {
            let found = results
                .iter()
                .find(|r| r["scenario"] == scenario.as_str() && r["metric"] == metric.as_str() && r["browser"] == browser.as_str());
            text.push_str(&format!("<td>{}</td>", found.map_or_else(|| "n/a".to_string(), |r| escape(&cell(r)))));
        }
        text.push_str("</tr>\n");
    }
    text.push_str("</tbody>\n</table>\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_scaled_for_reading() {
        assert_eq!(format_value(Some(182_400_000.0), "ns"), "182 ms");
        assert_eq!(format_value(Some(1_500_000.0), "ns"), "1.50 ms");
        assert_eq!(format_value(Some(5_701_984.0), "bytes"), "5.44 MiB");
        assert_eq!(format_value(Some(0.042), "pct"), "0.042%");
        assert_eq!(format_value(Some(12.34), "per_s"), "12.3/s");
        assert_eq!(format_value(None, "ns"), "n/a");
    }

    #[test]
    fn a_run_keeps_raw_samples_and_a_summary() {
        let mut run = Run::new("startup", 1_798_243_200, json!({"id": "dev-mac", "model": "Mac16,7"}), json!({}), json!({}));
        let metric = Metric { metric: "t.paint", scenario: "warm", browser: "orbweave", unit: "ns", smaller_is_better: true };
        run.add(metric, &[3.0, 1.0, 2.0], &[json!({"load_1m": 1.0})], json!({"flags": ["x"]}));
        assert!(!run.is_empty());
        run.skip("cold", "chrome", "needs root");
        run.skip("cold", "chrome", "needs root");
        let doc = run.to_json();
        assert_eq!(doc["schema"], "bench-result/v1");
        let result = &doc["results"][0];
        assert_eq!(result["samples"], json!([3.0, 1.0, 2.0]));
        assert_eq!(result["summary"]["median"], 2.0);
        assert_eq!(result["flags"], json!(["x"]));
        assert_eq!(result["direction"], "smaller_is_better");
        let md = markdown(&doc);
        assert!(md.contains("| warm | t.paint | orbweave | 3 |"), "{md}");
        assert_eq!(doc["not_measured"].as_array().map(Vec::len), Some(1));
        assert!(md.contains("Not measured: cold (chrome): needs root"));
        let compared = comparison_html(&doc);
        assert!(compared.contains("<th>orbweave</th>"));
        assert!(compared.contains("<td>0.000 ms (0.000 ms to 0.000 ms, n=3)</td>"), "{compared}");
    }
}
