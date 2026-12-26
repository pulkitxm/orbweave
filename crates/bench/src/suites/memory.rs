use serde_json::{Value, json};

use super::{Table, give_up, launch_loaded, median_of, push_kinds, report_failure, sleep_s, stop, window, with};
use crate::browsers::Browser;
use crate::probe::{self, TreeSample};
use crate::{Ctx, machine};

fn no_sleep_settings() -> Value {
    json!({"tabs": {"sleep_enabled": false}})
}

fn measure(ctx: &Ctx, browser: Browser, tabs: usize, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("mem");
    let scenario = format!("mem_{tabs}");
    let conditions = machine::conditions();
    let helpers_before = probe::webkit_helpers(&probe::processes());
    let (session, _) = launch_loaded(ctx, browser, &tag, ctx.urls(&tag, tabs), Some(no_sleep_settings()), Vec::new())?;
    sleep_s(ctx.options.settle_s.unwrap_or(10));
    let samples = window(&session, ctx.options.window_s);
    let helpers_after = probe::webkit_helpers(&probe::processes());
    let attribution = browser.is_orbweave().then(|| probe::attribution(&helpers_before, &helpers_after, &session.members()));
    if !session.running() {
        return Err(give_up(session, "the browser did not stay open"));
    }
    let Some(memory) = median_of(&samples, TreeSample::memory) else {
        return Err(give_up(session, "the memory of some processes could not be read"));
    };
    let peak = samples.iter().filter_map(TreeSample::memory).max();
    let conditions = with(with(conditions, "peak_memory_bytes", json!(peak)), "attribution", json!(attribution));
    let breakdown = samples[samples.len() / 2].breakdown();
    let mut push = |metric: &str, value: Option<f64>, detail: Value| table.push(&scenario, browser, metric, value, &conditions, detail);
    push("mem.tree.memory_bytes", Some(memory), breakdown);
    push("mem.tree.rss_bytes", median_of(&samples, TreeSample::resident), Value::Null);
    push("mem.tree.processes", median_of(&samples, |s| Some(s.count() as u64)), Value::Null);
    push_kinds(table, &scenario, browser, "mem", &samples, &conditions);
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let tab_counts = ctx.options.tabs.clone().unwrap_or_else(|| vec![1, 10, 30]);
    let browsers = ctx.compared();
    let mut run = ctx.new_run(
        "memory",
        &browsers,
        json!({
            "runs": runs,
            "tabs": tab_counts,
            "settle_s": ctx.options.settle_s.unwrap_or(10),
            "window_s": ctx.options.window_s,
            "own_sites": ctx.options.own_sites,
            "orbweave_settings": no_sleep_settings(),
            "other_browsers": "default settings",
            "pages": "mem_1 is blank-ntp; larger counts cycle through the corpus pages with distinct query strings",
            "metrics": {
                "mem.tree.memory_bytes": "the headline: memory of every process of the browser, median of one sample per second over the window",
                "mem.main.memory_bytes": "the same for the main process alone",
                "mem.network.memory_bytes": "the same for the network process; mem.gpu, mem.web and mem.sandbox are the GPU, page and sandbox helper processes",
                "mem.web.each_bytes": "average of one page process, the interface of orbweave included",
                "mem.tree.rss_bytes": "resident size summed over the processes; counts shared pages more than once, never a headline",
            },
        }),
    );
    let mut table = Table::default();
    for round in 0..runs {
        for &tabs in &tab_counts {
            for browser in ctx.shuffled(round * 31 + tabs, &browsers) {
                eprintln!("memory: {tabs} tabs {} run {}/{runs}", browser.id(), round + 1);
                let outcome = measure(ctx, browser, tabs, &mut table);
                report_failure(&mut run, &format!("memory with {tabs} tabs"), browser, outcome);
            }
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}
