use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{launch, sleep_s, urls, wait_loaded};
use crate::browsers::Browser;
use crate::probe::{self, TreeSample};
use crate::report::{Metric, Run};
use crate::{Ctx, machine, stats};

#[derive(Default)]
struct Series {
    samples: Vec<f64>,
    conditions: Vec<Value>,
    breakdown: Vec<Value>,
    flags: Vec<String>,
}

pub fn window(members: impl Fn() -> Vec<crate::probe::Member>, seconds: u64) -> Vec<TreeSample> {
    let start = Instant::now();
    let mut samples = Vec::new();
    for step in 0..seconds.max(1) {
        if let Some(wait) = (start + Duration::from_secs(step)).checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        samples.push(TreeSample::take(&members()));
    }
    samples
}

pub fn median_of(samples: &[TreeSample], value: impl Fn(&TreeSample) -> f64) -> f64 {
    stats::median(&samples.iter().map(value).collect::<Vec<_>>()).unwrap_or(0.0)
}

pub fn no_sleep_settings() -> Value {
    json!({"tabs": {"sleep_enabled": false}})
}

type Table = BTreeMap<(String, &'static str, &'static str), Series>;

fn measure(ctx: &Ctx, browser: Browser, tabs: usize, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("mem");
    let scenario = format!("mem_{tabs}");
    let conditions = machine::conditions();
    let helpers_before = probe::webkit_helpers(&probe::processes());
    let session = launch(ctx, browser, urls(ctx, &tag, tabs), Some(no_sleep_settings()), Vec::new())?;
    let loaded = wait_loaded(ctx, &tag, tabs);
    sleep_s(ctx.options.settle_s.unwrap_or(10));
    let samples = window(|| session.members(), ctx.options.window_s);
    let attribution =
        browser.is_orbweave().then(|| probe::attribution(&helpers_before, &probe::webkit_helpers(&probe::processes()), &session.members()));
    let stop = session.stop();
    let peak = samples.iter().map(TreeSample::footprint).max().unwrap_or(0);
    let mut flags = Vec::new();
    if loaded < tabs {
        flags.push(format!("only {loaded} of {tabs} pages reported load"));
    }
    if stop["all_gone"] != true {
        flags.push(format!("processes left after stop: {stop}"));
    }
    let middle = &samples[samples.len() / 2];
    let values: [(&'static str, f64); 4] = [
        ("mem.tree.footprint_bytes", median_of(&samples, |s| s.footprint() as f64)),
        ("mem.tree.rss_bytes", median_of(&samples, |s| s.resident() as f64)),
        ("mem.main.footprint_bytes", median_of(&samples, |s| s.footprint_of("main") as f64)),
        ("mem.tree.processes", median_of(&samples, |s| s.count() as f64)),
    ];
    for (metric, value) in values {
        let entry = table.entry((scenario.clone(), browser.id(), metric)).or_default();
        entry.samples.push(value);
        entry
            .conditions
            .push(json!({"conditions": conditions, "peak_footprint_bytes": peak, "loaded": loaded, "attribution": attribution}));
        entry.breakdown.push(middle.breakdown());
        entry.flags.extend(flags.iter().cloned());
    }
    sleep_s(2);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let tab_counts = ctx.options.tabs.clone().unwrap_or_else(|| vec![1, 10, 30]);
    let browsers: Vec<Browser> = ctx.browsers.iter().copied().filter(|b| *b != Browser::OrbweaveOpen).collect();
    let mut run = Run::new(
        "memory",
        ctx.machine.clone(),
        ctx.preflight.clone(),
        ctx.config(json!({
            "runs": runs,
            "tabs": tab_counts,
            "settle_s": ctx.options.settle_s.unwrap_or(10),
            "window_s": ctx.options.window_s,
            "headline": "sum of phys_footprint over the process tree, median of one sample per second over the window",
            "orbweave_settings": no_sleep_settings(),
            "chrome_settings": "defaults (Memory Saver as shipped)",
            "pages": "mem_1 is blank-ntp; larger counts cycle through the 10 corpus pages with distinct query strings",
        })),
    );
    run.browsers = ctx.browser_info();
    let mut table = Table::new();
    for round in 0..runs {
        for &tabs in &tab_counts {
            for browser in ctx.shuffled(round * 31 + tabs, &browsers) {
                eprintln!("memory: {tabs} tabs {} run {}/{runs}", browser.id(), round + 1);
                measure(ctx, browser, tabs, &mut table)?;
            }
        }
    }
    for ((scenario, browser, metric), series) in &table {
        let unit = if metric.ends_with("processes") { "count" } else { "bytes" };
        let mut flags = series.flags.clone();
        if *metric == "mem.tree.rss_bytes" {
            flags.push("RSS summed over processes overcounts shared pages; never a headline".into());
        }
        run.add(
            Metric { metric, scenario, browser, unit, smaller_is_better: true },
            &series.samples,
            &series.conditions,
            json!({"breakdown_per_run": series.breakdown, "flags": flags}),
        );
    }
    run.skip(
        "post-pressure sample (memory_pressure -S -l warn)",
        "all",
        "not run on a shared machine: it would push other people's processes to purge",
    );
    run.skip("memory", "safari", "Safari is never launched: it cannot run without the owner's real profile");
    ctx.finish(&run).map(|_| ())
}
