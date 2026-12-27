pub mod agent;
pub mod busy;
pub mod crowd;
pub mod idle;
pub mod load;
pub mod memory;
pub mod size;
pub mod sleep;
pub mod startup;
pub mod tabs;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::browsers::{Browser, Launch, Session};
use crate::probe::TreeSample;
use crate::report::{Metric, Run};
use crate::server::Beacon;
use crate::{Ctx, stats};

#[derive(Default)]
struct Series {
    samples: Vec<f64>,
    conditions: Vec<Value>,
    details: Vec<Value>,
}

#[derive(Default)]
pub struct Table {
    series: BTreeMap<(String, &'static str, String), Series>,
    notes: Vec<String>,
}

impl Table {
    pub fn push(&mut self, scenario: &str, browser: Browser, metric: &str, value: Option<f64>, conditions: &Value, detail: Value) {
        let Some(value) = value else { return };
        let series = self.series.entry((scenario.to_owned(), browser.id(), metric.to_owned())).or_default();
        series.samples.push(value);
        series.conditions.push(conditions.clone());
        if !detail.is_null() {
            series.details.push(detail);
        }
    }

    pub fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    pub fn write(self, run: &mut Run) {
        for ((scenario, browser, metric), series) in &self.series {
            let (unit, smaller_is_better) = unit_of(metric);
            let detail = if series.details.is_empty() { Value::Null } else { json!({"details": series.details}) };
            run.add(Metric { metric, scenario, browser, unit, smaller_is_better }, &series.samples, &series.conditions, detail);
        }
        run.notes.extend(self.notes);
    }
}

pub fn unit_of(metric: &str) -> (&'static str, bool) {
    const UNITS: [(&str, &str); 5] = [("_ns", "ns"), ("_bytes", "bytes"), ("_pct", "pct"), ("_per_s", "per_s"), ("_ratio", "ratio")];
    let unit = UNITS.iter().find(|(suffix, _)| metric.ends_with(suffix)).map_or("count", |(_, unit)| unit);
    (unit, unit != "ratio" && metric != "sleep.tabs_slept")
}

pub fn launch(
    ctx: &Ctx,
    browser: Browser,
    urls: Vec<String>,
    settings: Option<Value>,
    env: Vec<(String, String)>,
) -> Result<Session, String> {
    ctx.setup.launch(browser, Launch { urls, settings: settings.filter(|_| browser.is_orbweave()), env, files: Vec::new() })
}

pub fn launch_loaded(
    ctx: &Ctx,
    browser: Browser,
    tag: &str,
    urls: Vec<String>,
    settings: Option<Value>,
    env: Vec<(String, String)>,
) -> Result<(Session, Vec<Beacon>), String> {
    let tabs = urls.len();
    let session = launch(ctx, browser, urls, settings, env)?;
    let beacons = ctx.server.wait_pages(tag, "load", tabs, Duration::from_secs(30 + 2 * tabs as u64), || session.running());
    if beacons.len() < tabs {
        return Err(give_up(session, &format!("only {} of {tabs} pages reported a load", beacons.len())));
    }
    if let Some(problem) = extra_pages(ctx, tag, tabs) {
        return Err(give_up(session, &problem));
    }
    Ok((session, beacons))
}

pub fn extra_pages(ctx: &Ctx, tag: &str, expected: usize) -> Option<String> {
    let requests = ctx.server.requests(tag);
    (requests != expected).then(|| format!("{requests} page requests instead of {expected}, so the open tabs are not the ones asked for"))
}

pub fn give_up(session: Session, problem: &str) -> String {
    let exited = if session.running() { "" } else { ", the browser had exited" };
    if let Some(message) = session.last_message() {
        eprintln!("bench: last message from {}: {message}", session.browser.id());
    }
    session.stop();
    format!("{problem}{exited}")
}

pub fn stop(session: Session, table: &mut Table) {
    let browser = session.browser.id();
    let stopped = session.stop();
    if stopped["all_gone"] != true {
        table.note(format!("{browser} left processes behind: {stopped}"));
    }
    sleep_s(1);
}

pub fn viewport(beacon: &Beacon) -> Value {
    json!({
        "width": beacon.number("w"),
        "height": beacon.number("h"),
        "device_pixel_ratio": beacon.number("dpr"),
        "visibility": beacon.body["visibility"],
    })
}

pub fn with(mut conditions: Value, key: &str, value: Value) -> Value {
    conditions[key] = value;
    conditions
}

pub fn report_failure(run: &mut Run, what: &str, browser: Browser, outcome: Result<(), String>) {
    if let Err(why) = outcome {
        eprintln!("bench: {what} {}: {why}", browser.id());
        run.skip(what, browser.id(), &why);
    }
}

pub fn window(session: &Session, seconds: u64) -> Vec<TreeSample> {
    every_second(session, seconds.max(1), TreeSample::full)
}

pub fn every_second(session: &Session, count: u64, take: impl Fn(&[crate::probe::Member]) -> TreeSample) -> Vec<TreeSample> {
    let start = Instant::now();
    (0..count)
        .map(|step| {
            std::thread::sleep((start + Duration::from_secs(step)).saturating_duration_since(Instant::now()));
            take(&session.members())
        })
        .collect()
}

pub fn median_of(samples: &[TreeSample], value: impl Fn(&TreeSample) -> Option<u64>) -> Option<f64> {
    let values: Option<Vec<f64>> = samples.iter().map(|s| value(s).map(|v| v as f64)).collect();
    stats::median(&values?)
}

pub fn push_kinds(table: &mut Table, scenario: &str, browser: Browser, prefix: &str, samples: &[TreeSample], conditions: &Value) {
    for (name, kind) in [("main", "main"), ("network", "networking"), ("web", "webcontent"), ("gpu", "gpu"), ("sandbox", "sandbox")] {
        table.push(
            scenario,
            browser,
            &format!("{prefix}.{name}.memory_bytes"),
            median_of(samples, |s| s.memory_of(kind)),
            conditions,
            Value::Null,
        );
    }
    let each = median_of(samples, |s| s.memory_each("webcontent"));
    table.push(scenario, browser, &format!("{prefix}.web.each_bytes"), each, conditions, Value::Null);
}

pub fn sleep_s(seconds: u64) {
    std::thread::sleep(Duration::from_secs(seconds));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_come_from_the_metric_name() {
        assert_eq!(unit_of("tab.open_to_load_ns"), ("ns", true));
        assert_eq!(unit_of("mem.tree.memory_bytes"), ("bytes", true));
        assert_eq!(unit_of("sleep.reclaim_ratio"), ("ratio", false));
        assert_eq!(unit_of("mem.tree.processes"), ("count", true));
        assert_eq!(unit_of("sleep.tabs_slept"), ("count", false));
    }

    #[test]
    fn a_median_needs_every_sample_to_be_complete() {
        let complete = TreeSample {
            per_pid: [(1, crate::probe::Reading { kind: "main", name: "x".into(), usage: Default::default(), memory: Some(10) })].into(),
            ..TreeSample::default()
        };
        assert_eq!(median_of(&[complete.clone(), complete.clone()], TreeSample::memory), Some(10.0));
        assert_eq!(median_of(&[complete, TreeSample::default()], TreeSample::memory), None);
        assert_eq!(median_of(&[], TreeSample::memory), None);
    }

    #[test]
    fn values_that_were_not_measured_leave_no_sample() {
        let mut table = Table::default();
        table.push("s", Browser::Firefox, "a_ns", None, &json!({}), Value::Null);
        table.push("s", Browser::Firefox, "b_ns", Some(1.0), &json!({}), Value::Null);
        let mut run = Run::new("x", 0, json!({}), json!({}), json!({}));
        table.write(&mut run);
        assert_eq!(run.results.len(), 1);
        assert_eq!(run.results[0]["metric"], "b_ns");
    }
}
