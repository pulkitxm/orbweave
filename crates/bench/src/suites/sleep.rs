use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::memory::{median_of, window};
use super::{launch, sleep_s, wait_loaded};
use crate::browsers::Browser;
use crate::probe::TreeSample;
use crate::report::{Metric, Run};
use crate::{Ctx, machine};

pub fn reclaim_ratio(awake: f64, asleep: f64, one: f64) -> Option<f64> {
    let cost = awake - one;
    (cost > 0.0).then_some((awake - asleep) / cost)
}

pub fn time_to_reclaim(series: &[(u64, u64)], start_ns: u64, awake: u64, asleep: u64) -> Option<u64> {
    if awake <= asleep {
        return None;
    }
    let target = awake - (awake - asleep) * 9 / 10;
    series.iter().filter(|(t, _)| *t >= start_ns).find(|(_, bytes)| *bytes <= target).map(|(t, _)| t - start_ns)
}

fn settings() -> Value {
    json!({"tabs": {"sleep_enabled": true, "max_awake_tabs": 1000}})
}

struct Round {
    awake: f64,
    asleep: f64,
    one: f64,
    slept: usize,
    reclaim_ns: Option<u64>,
    processes_awake: f64,
    processes_asleep: f64,
    conditions: Value,
    flags: Vec<String>,
}

fn round(ctx: &Ctx, tabs: usize) -> Result<Round, String> {
    let tag = ctx.tag("sleep");
    let conditions = machine::conditions();
    let sleep_after = ctx.options.sleep_after_s.max(5);
    let env = vec![("ORBWEAVE_BENCH_TAB_SLEEP_AFTER_S".to_string(), sleep_after.to_string())];
    let page_urls: Vec<String> = (0..tabs).map(|i| ctx.server.url(ctx.page(i), &tag, i)).collect();
    let visible = page_urls.last().cloned().unwrap_or_default();
    let session = launch(ctx, Browser::Orbweave, page_urls, Some(settings()), env.clone())?;
    let loaded = wait_loaded(ctx, &tag, tabs);
    sleep_s(3);
    let mut flags = Vec::new();
    let awake_samples = window(|| session.members(), 5);
    let early = session.log_events().iter().filter(|e| e["ev"] == "tab_slept").count();
    if early > 0 {
        flags.push(format!("{early} tabs slept before the awake sample finished"));
    }
    let awake = median_of(&awake_samples, |s| s.footprint() as f64);
    let processes_awake = median_of(&awake_samples, |s| s.count() as f64);
    let deadline = Instant::now() + Duration::from_secs(sleep_after + 90);
    let mut series: Vec<(u64, u64)> = Vec::new();
    let mut all_slept_at: Option<Instant> = None;
    while Instant::now() < deadline {
        let sample = TreeSample::take(&session.members());
        series.push((sample.t_ns, sample.footprint()));
        let slept = session.log_events().iter().filter(|e| e["ev"] == "tab_slept").count();
        if slept + 1 >= tabs && all_slept_at.is_none() {
            all_slept_at = Some(Instant::now());
        }
        if all_slept_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(10)) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let asleep_samples = window(|| session.members(), 5);
    let asleep = median_of(&asleep_samples, |s| s.footprint() as f64);
    let processes_asleep = median_of(&asleep_samples, |s| s.count() as f64);
    let events = session.log_events();
    let slept = events.iter().filter(|e| e["ev"] == "tab_slept").count();
    let first_sleep = events.iter().filter(|e| e["ev"] == "tab_slept").filter_map(|e| e["t_ns"].as_u64()).min();
    let stop = session.stop();
    if loaded < tabs {
        flags.push(format!("only {loaded} of {tabs} pages reported load"));
    }
    if slept + 1 < tabs {
        flags.push(format!("only {slept} of {} hidden tabs went to sleep", tabs - 1));
    }
    if stop["all_gone"] != true {
        flags.push(format!("processes left after stop: {stop}"));
    }
    sleep_s(2);
    let one_tag = ctx.tag("sleep1");
    let one_url = format!("{}&one={one_tag}", visible.replace(&format!("run={tag}"), &format!("run={one_tag}")));
    let session = launch(ctx, Browser::Orbweave, vec![one_url], Some(settings()), env)?;
    wait_loaded(ctx, &one_tag, 1);
    sleep_s(3);
    let one_samples = window(|| session.members(), 5);
    let one = median_of(&one_samples, |s| s.footprint() as f64);
    session.stop();
    let reclaim_ns = first_sleep.and_then(|start| time_to_reclaim(&series, start, awake as u64, asleep as u64));
    sleep_s(2);
    Ok(Round { awake, asleep, one, slept, reclaim_ns, processes_awake, processes_asleep, conditions, flags })
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let tabs = ctx.options.tabs.as_ref().and_then(|t| t.first().copied()).unwrap_or(20).max(2);
    let mut run = Run::new(
        "sleep",
        ctx.machine.clone(),
        ctx.preflight.clone(),
        ctx.config(json!({
            "runs": runs,
            "tabs": tabs,
            "sleep_after_s": ctx.options.sleep_after_s.max(5),
            "orbweave_settings": settings(),
            "method": "open N corpus tabs (last one visible), sample tree footprint while all are awake, let the bench sleep timer put the N-1 hidden tabs to sleep, sample again, then a fresh launch with only the visible tab gives M_one",
        })),
    );
    run.browsers = ctx.browser_info().into_iter().filter(|b| b["id"] == "orbweave").collect();
    if !ctx.has(Browser::Orbweave) {
        return Err("the sleep suite needs orbweave in --browsers".into());
    }
    let mut rounds = Vec::new();
    for i in 0..runs {
        eprintln!("sleep: {tabs} tabs run {}/{runs}", i + 1);
        rounds.push(round(ctx, tabs)?);
    }
    let conditions: Vec<Value> = rounds.iter().map(|r| r.conditions.clone()).collect();
    let flags: Vec<String> = rounds.iter().flat_map(|r| r.flags.iter().cloned()).collect();
    let column = |f: &dyn Fn(&Round) -> Option<f64>| rounds.iter().filter_map(f).collect::<Vec<f64>>();
    let entries: Vec<(&str, &str, Vec<f64>)> = vec![
        ("sleep.mem_awake_bytes", "bytes", column(&|r| Some(r.awake))),
        ("sleep.mem_asleep_bytes", "bytes", column(&|r| Some(r.asleep))),
        ("sleep.mem_one_bytes", "bytes", column(&|r| Some(r.one))),
        ("sleep.reclaim_ratio", "ratio", column(&|r| reclaim_ratio(r.awake, r.asleep, r.one))),
        ("sleep.residual_per_tab_bytes", "bytes", column(&|r| (r.slept > 0).then_some((r.asleep - r.one) / r.slept as f64))),
        ("sleep.time_to_reclaim_ns", "ns", column(&|r| r.reclaim_ns.map(|ns| ns as f64))),
        ("sleep.processes_awake", "count", column(&|r| Some(r.processes_awake))),
        ("sleep.processes_asleep", "count", column(&|r| Some(r.processes_asleep))),
        ("sleep.tabs_slept", "count", column(&|r| Some(r.slept as f64))),
    ];
    let scenario = format!("sleep_reclaim_{tabs}");
    for (metric, unit, samples) in entries {
        let smaller = !matches!(metric, "sleep.reclaim_ratio" | "sleep.tabs_slept");
        run.add(
            Metric { metric, scenario: &scenario, browser: "orbweave", unit, smaller_is_better: smaller },
            &samples,
            &conditions,
            json!({"flags": flags}),
        );
    }
    run.skip(
        "sleep_reclaim",
        "chrome",
        "Chrome Memory Saver timers cannot be set in seconds; a 30 minute default-policy comparison is not part of this run",
    );
    run.skip("memory pressure warn step", "orbweave", "not run on a shared machine");
    run.skip("sleep.wake_latency and sleep.restore_fidelity", "orbweave", "not implemented in this harness yet");
    ctx.finish(&run).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reclaim_ratio_compares_with_a_one_tab_browser() {
        assert_eq!(reclaim_ratio(500.0, 150.0, 100.0), Some(0.875));
        assert_eq!(reclaim_ratio(100.0, 90.0, 100.0), None);
    }

    #[test]
    fn time_to_reclaim_finds_ninety_percent_of_the_drop() {
        let series = vec![(10, 500), (20, 500), (30, 300), (40, 150), (50, 140)];
        assert_eq!(time_to_reclaim(&series, 20, 500, 140), Some(20));
        assert_eq!(time_to_reclaim(&series, 20, 140, 500), None);
    }
}
