use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{launch, sleep_s, urls, wait_loaded};
use crate::browsers::Browser;
use crate::probe::{self, TreeSample};
use crate::report::{Metric, Run};
use crate::{Ctx, machine};

type Scope = (&'static str, fn(&str) -> bool);

#[derive(Default)]
struct Series {
    samples: Vec<f64>,
    conditions: Vec<Value>,
    series: Vec<Value>,
    flags: Vec<String>,
}

pub fn per_second(samples: &[TreeSample], filter: impl Fn(&str) -> bool + Copy) -> (Vec<f64>, Vec<f64>) {
    samples
        .windows(2)
        .map(|pair| {
            let a = probe::activity(&pair[0], &pair[1], filter);
            (machine::round2(a.cpu_pct() * 1000.0) / 1000.0, machine::round2(a.wakeups_per_s()))
        })
        .unzip()
}

fn measure(
    ctx: &Ctx,
    browser: Browser,
    scenario: &str,
    tabs: usize,
    table: &mut BTreeMap<(String, &'static str, &'static str), Series>,
) -> Result<(), String> {
    let tag = ctx.tag("idle");
    let conditions_before = machine::conditions();
    let session = launch(ctx, browser, urls(ctx, &tag, tabs), None, Vec::new())?;
    let loaded = wait_loaded(ctx, &tag, tabs);
    sleep_s(ctx.options.settle_s.unwrap_or(15));
    let ticks_before = probe::cpu_ticks();
    let duration = Duration::from_secs(ctx.options.duration_s.max(2));
    let start = Instant::now();
    let mut samples = vec![TreeSample::take(&session.members())];
    let mut step = 1;
    while start.elapsed() < duration {
        let next = start + Duration::from_secs(step);
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        samples.push(TreeSample::take(&session.members()));
        step += 1;
    }
    let system_idle = ticks_before.zip(probe::cpu_ticks()).and_then(|(a, b)| probe::idle_pct(a, b)).map(machine::round2);
    let stop = session.stop();
    let first = &samples[0];
    let last = &samples[samples.len() - 1];
    let mut conditions = conditions_before;
    conditions["cpu_idle_pct_during_window"] = json!(system_idle);
    let mut flags = Vec::new();
    if loaded < tabs {
        flags.push(format!("only {loaded} of {tabs} pages reported load"));
    }
    if stop["all_gone"] != true {
        flags.push(format!("processes left after stop: {stop}"));
    }
    let filters: [Scope; 2] = [("tree", |_| true), ("main", |kind| kind == "main")];
    for (scope, filter) in filters {
        let total = probe::activity(first, last, filter);
        let (cpu_series, wake_series) = per_second(&samples, filter);
        let metrics: [(&'static str, f64, Vec<f64>); 2] = [
            (if scope == "tree" { "idle.tree.cpu_pct" } else { "idle.main.cpu_pct" }, total.cpu_pct(), cpu_series),
            (if scope == "tree" { "idle.tree.wakeups_per_s" } else { "idle.main.wakeups_per_s" }, total.wakeups_per_s(), wake_series),
        ];
        for (metric, value, series) in metrics {
            let entry = table.entry((scenario.to_owned(), browser.id(), metric)).or_default();
            entry.samples.push(value);
            entry.conditions.push(conditions.clone());
            entry.series.push(json!(series));
            entry.flags.extend(flags.iter().cloned());
        }
    }
    let entry = table.entry((scenario.to_owned(), browser.id(), "idle.tree.processes")).or_default();
    entry.samples.push(last.count() as f64);
    entry.conditions.push(conditions.clone());
    entry.series.push(last.breakdown());
    sleep_s(2);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let browsers: Vec<Browser> = ctx.browsers.iter().copied().filter(|b| *b != Browser::OrbweaveOpen).collect();
    let scenarios: [(&str, usize); 2] = [("idle_blank", 1), ("idle_corpus_10", 10)];
    let mut run = Run::new(
        "idle",
        ctx.machine.clone(),
        ctx.preflight.clone(),
        ctx.config(json!({
            "runs": runs,
            "duration_s": ctx.options.duration_s,
            "settle_s": ctx.options.settle_s.unwrap_or(15),
            "sampling": "proc_pid_rusage every second over the whole process tree (children by parent pid plus WebKit XPC helpers whose responsible pid is the browser)",
            "scenarios": {"idle_blank": "one blank-ntp tab", "idle_corpus_10": "10 corpus pages, the last one visible"},
            "window": "offscreen window for both browsers; orbweave turns occlusion detection off in hidden mode, Chrome gets --disable-backgrounding-occluded-windows",
        })),
    );
    run.browsers = ctx.browser_info();
    let mut table = BTreeMap::new();
    for round in 0..runs {
        for (scenario, tabs) in scenarios {
            for browser in ctx.shuffled(round * 7 + tabs, &browsers) {
                eprintln!("idle: {scenario} {} run {}/{runs}", browser.id(), round + 1);
                measure(ctx, browser, scenario, tabs, &mut table)?;
            }
        }
    }
    for ((scenario, browser, metric), series) in &table {
        let unit = if metric.ends_with("cpu_pct") {
            "pct"
        } else if metric.ends_with("per_s") {
            "per_s"
        } else {
            "count"
        };
        run.add(
            Metric { metric, scenario, browser, unit, smaller_is_better: true },
            &series.samples,
            &series.conditions,
            json!({"per_run_series": series.series, "flags": series.flags}),
        );
    }
    run.notes.push(
        "cpu_pct is CPU time over wall time as a percentage of one core; wakeups are ri_interrupt_wkups plus ri_pkg_idle_wkups".into(),
    );
    run.skip("idle", "safari", "Safari is never launched: it cannot run without the owner's real profile");
    ctx.finish(&run).map(|_| ())
}
