use serde_json::{Value, json};

use super::{Table, every_second, give_up, launch_loaded, report_failure, sleep_s, stop, with};
use crate::browsers::Browser;
use crate::probe::{self, TreeSample};
use crate::{Ctx, machine};

fn measure(ctx: &Ctx, browser: Browser, scenario: &str, tabs: usize, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("idle");
    let conditions = machine::conditions();
    let (session, _) = launch_loaded(ctx, browser, &tag, ctx.urls(&tag, tabs), None, Vec::new())?;
    sleep_s(ctx.options.settle_s.unwrap_or(15));
    let ticks_before = probe::cpu_ticks();
    let samples = every_second(&session, ctx.options.duration_s.max(1) + 1, TreeSample::cpu);
    let system_idle = ticks_before.zip(probe::cpu_ticks()).and_then(|(a, b)| probe::idle_pct(a, b)).map(machine::round2);
    if !session.running() {
        return Err(give_up(session, "the browser did not stay open"));
    }
    if samples.iter().any(|s| !s.unreadable.is_empty()) {
        return Err(give_up(session, "the CPU time of some processes could not be read"));
    }
    let conditions = with(conditions, "cpu_idle_pct_during_window", json!(system_idle));
    let started = samples[0].cpu_ns().map(|ns| ns as f64);
    table.push(scenario, browser, "cpu.tree.start_and_load_ns", started, &conditions, Value::Null);
    for scope in ["tree", "main"] {
        let filter = |kind: &str| scope == "tree" || kind == "main";
        let total = probe::activity(&samples, filter);
        let seconds: Vec<Option<f64>> =
            samples.windows(2).map(|pair| probe::activity(pair, filter).cpu_pct().map(machine::round2)).collect();
        table.push(scenario, browser, &format!("idle.{scope}.cpu_pct"), total.cpu_pct(), &conditions, json!(seconds));
        table.push(scenario, browser, &format!("idle.{scope}.wakeups_per_s"), total.wakeups_per_s(), &conditions, Value::Null);
    }
    let count = samples.last().map(|s| s.count() as f64);
    table.push(scenario, browser, "idle.tree.processes", count, &conditions, Value::Null);
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let browsers = ctx.compared();
    let many = ctx.options.pages.max(2);
    let scenarios = [("idle_blank".to_owned(), 1), (format!("idle_corpus_{many}"), many)];
    let mut run = ctx.new_run(
        "idle",
        &browsers,
        json!({
            "runs": runs,
            "duration_s": ctx.options.duration_s.max(1),
            "settle_s": ctx.options.settle_s.unwrap_or(15),
            "scenarios": {"idle_blank": "one blank-ntp tab", "idle_corpus_N": "N corpus pages in N tabs"},
            "metrics": {
                "idle.tree.cpu_pct": "CPU time of every process of the browser over wall time, as a percentage of one core",
                "idle.main.cpu_pct": "the same for the main process alone",
                "idle.tree.wakeups_per_s": "macOS: idle and interrupt wakeups; Linux: voluntary context switches of every thread",
                "cpu.tree.start_and_load_ns": "CPU time of the processes alive when the idle window starts, counted since each one started",
            },
        }),
    );
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        run.skip("wakeups per second", "all", "this system does not report them per process");
    }
    let mut table = Table::default();
    for round in 0..runs {
        for (scenario, tabs) in &scenarios {
            for browser in ctx.shuffled(round * 7 + tabs, &browsers) {
                eprintln!("idle: {scenario} {} run {}/{runs}", browser.id(), round + 1);
                let outcome = measure(ctx, browser, scenario, *tabs, &mut table);
                report_failure(&mut run, scenario, browser, outcome);
            }
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}
