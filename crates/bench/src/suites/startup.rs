use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value, json};

use super::{launch, urls};
use crate::browsers::{Browser, milestone};
use crate::report::{Metric, Run};
use crate::{Ctx, machine};

#[derive(Default)]
struct Series {
    samples: Vec<f64>,
    conditions: Vec<Value>,
    flags: Vec<String>,
}

type Table = BTreeMap<(String, String, &'static str), Series>;

fn push(table: &mut Table, scenario: &str, browser: Browser, metric: &'static str, value: Option<f64>, conditions: &Value) {
    if let Some(value) = value {
        let series = table.entry((scenario.to_owned(), browser.id().to_owned(), metric)).or_default();
        series.samples.push(value);
        series.conditions.push(conditions.clone());
    }
}

fn flag(table: &mut Table, scenario: &str, browser: Browser, metric: &'static str, text: String) {
    table.entry((scenario.to_owned(), browser.id().to_owned(), metric)).or_default().flags.push(text);
}

pub const ORBWEAVE_MILESTONES: [(&str, &str); 6] = [
    ("t.process_start", "process_start"),
    ("t.event_loop_ready", "event_loop_ready"),
    ("t.window_created", "window_created"),
    ("t.tab_created", "tab_created"),
    ("t.nav_finished", "nav_finished"),
    ("t.chrome_ready", "chrome_ready"),
];

fn once(ctx: &Ctx, browser: Browser, scenario: &str, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("st");
    let conditions = machine::conditions();
    let session = launch(ctx, browser, urls(ctx, &tag, 1), None, Vec::new())?;
    let paint = ctx.server.wait(&tag, "paint", 1, Duration::from_secs(25)).into_iter().next();
    let frame = ctx.server.wait(&tag, "frame", 1, Duration::from_secs(10)).into_iter().next();
    std::thread::sleep(Duration::from_millis(300));
    let events = session.log_events();
    let (spawn_ns, spawn_wall_us) = (session.spawn_ns, session.spawn_wall_us);
    let stop = session.stop();
    let Some(paint) = paint else {
        flag(table, scenario, browser, "t.first_paint_beacon", format!("no paint beacon within 25 s ({stop})"));
        return Ok(());
    };
    push(table, scenario, browser, "t.first_paint_beacon", Some(paint.t_ns.saturating_sub(spawn_ns) as f64), &conditions);
    push(table, scenario, browser, "t.loaded_frame_beacon", frame.as_ref().map(|f| f.t_ns.saturating_sub(spawn_ns) as f64), &conditions);
    let visibility = paint.body["visibility"].as_str().unwrap_or("unknown").to_owned();
    if visibility != "visible" {
        flag(table, scenario, browser, "t.first_paint_beacon", format!("page visibility was {visibility}"));
    }
    if paint.how() == "fcp"
        && let Some(wall_ms) = paint.page_paint_wall_ms()
    {
        push(table, scenario, browser, "t.content_fcp", Some(wall_ms * 1e6 - spawn_wall_us as f64 * 1e3), &conditions);
    } else {
        flag(table, scenario, browser, "t.content_fcp", format!("paint reported by {} instead of first-contentful-paint", paint.how()));
    }
    if browser.is_orbweave() {
        for (metric, ev) in ORBWEAVE_MILESTONES {
            push(table, scenario, browser, metric, milestone(&events, ev).map(|t| t.saturating_sub(spawn_ns) as f64), &conditions);
        }
        let main = milestone(&events, "main_entered").zip(milestone(&events, "process_start")).map(|(m, p)| m.saturating_sub(p) as f64);
        push(table, scenario, browser, "t.main", main, &conditions);
    }
    if stop["all_gone"] != true {
        flag(table, scenario, browser, "t.first_paint_beacon", format!("processes left after stop: {stop}"));
    }
    std::thread::sleep(Duration::from_secs(1));
    Ok(())
}

pub fn hyperfine_times(doc: &Value) -> Option<Vec<f64>> {
    let result = &doc["results"][0];
    if let Some(times) = result["times"].as_array() {
        return Some(times.iter().filter_map(Value::as_f64).map(|s| s * 1e9).collect());
    }
    let measurements = result["measurements"].as_array()?;
    Some(measurements.iter().filter_map(|m| m["time_wall_clock"]["value"].as_f64()).map(|s| s * 1e9).collect())
}

fn hyperfine_version(ctx: &Ctx, run: &mut Run) {
    let runs = ctx.runs(10).max(10);
    let export = ctx.setup.work.join("hyperfine-version.json");
    let app = ctx.setup.app.display().to_string();
    let conditions = machine::conditions();
    let status = std::process::Command::new("hyperfine")
        .args(["--warmup", "3", "--runs", &runs.to_string(), "-N", "--export-json"])
        .arg(&export)
        .arg(format!("{app} --version"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if !status.is_ok_and(|s| s.success()) {
        run.skip("cli_version", "orbweave", "hyperfine is not installed or failed");
        return;
    }
    let parsed = std::fs::read_to_string(&export)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|doc| hyperfine_times(&doc));
    match parsed {
        Some(samples) => {
            let conditions = vec![conditions; samples.len()];
            run.add(
                Metric { metric: "t.cli_version", scenario: "cli_version", browser: "orbweave", unit: "ns", smaller_is_better: true },
                &samples,
                &conditions,
                json!({"tool": machine::tool_version("hyperfine"), "flags": ["hyperfine -N, wall time of orbweave --version"]}),
            );
        }
        None => run.skip("cli_version", "orbweave", "hyperfine output could not be read"),
    }
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(10);
    let warmup = ctx.warmup(2);
    let mut run = Run::new(
        "startup",
        ctx.machine.clone(),
        ctx.preflight.clone(),
        ctx.config(json!({
            "runs": runs,
            "warmup": warmup,
            "start_page": "blank-ntp.html from the local corpus server",
            "scenarios": {
                "first": "the first launch of each browser in this session, fresh profile, no cache purge (cold-ish: dropping file caches needs sudo purge, which this run does not have)",
                "warm": "launches after warmup launches, fresh profile each time, caches hot",
            },
            "metrics": {
                "t.loaded_frame_beacon": "spawn to the beacon sent two animation frames after the load event; the like-for-like number for both browsers",
                "t.first_paint_beacon": "spawn to the paint beacon arriving at the harness (first-contentful-paint or double requestAnimationFrame, posted over loopback)",
                "t.content_fcp": "spawn to the page's own first-contentful-paint time (performance.timeOrigin plus the paint entry), wall clock",
                "t.main": "orbweave only: process start to main, from the bench log",
                "t.<milestone>": "orbweave only: spawn to that bench log milestone",
            },
        })),
    );
    run.browsers = ctx.browser_info();
    let mut table = Table::new();
    for (round, browser) in ctx.shuffled(0, &ctx.browsers).into_iter().enumerate() {
        eprintln!("startup: first launch {} ({}/{})", browser.id(), round + 1, ctx.browsers.len());
        once(ctx, browser, "first", &mut table)?;
    }
    let mut discard = Table::new();
    for round in 0..warmup {
        for browser in ctx.shuffled(round + 1, &ctx.browsers) {
            eprintln!("startup: warmup {} round {}", browser.id(), round + 1);
            once(ctx, browser, "warmup", &mut discard)?;
        }
    }
    for round in 0..runs {
        for browser in ctx.shuffled(round + 100, &ctx.browsers) {
            eprintln!("startup: warm {} run {}/{runs}", browser.id(), round + 1);
            once(ctx, browser, "warm", &mut table)?;
        }
    }
    for ((scenario, browser, metric), series) in &table {
        let flags = series.flags.clone();
        run.add(
            Metric { metric, scenario, browser, unit: "ns", smaller_is_better: true },
            &series.samples,
            &series.conditions,
            json!({"flags": flags}),
        );
    }
    if ctx.has(Browser::Orbweave) {
        hyperfine_version(ctx, &mut run);
    }
    run.skip("cold (sudo purge)", "all", "dropping the file cache needs sudo purge; not available on this machine");
    run.skip("startup", "safari", "Safari is never launched: it cannot run without the owner's real profile");
    run.notes.push("Chrome is launched through LaunchServices (open -g -n) so it never takes focus; orbweave is measured both by direct exec and through open -g -n for a like-for-like number".into());
    ctx.finish(&run).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_hyperfine_export_formats_are_read() {
        let old = json!({"results": [{"times": [0.001, 0.002]}]});
        assert_eq!(hyperfine_times(&old), Some(vec![1e6, 2e6]));
        let new = json!({"results": [{"measurements": [{"time_wall_clock": {"value": 0.003, "unit": "second"}}]}]});
        assert_eq!(hyperfine_times(&new), Some(vec![3e6]));
        assert_eq!(hyperfine_times(&json!({})), None);
    }
}
