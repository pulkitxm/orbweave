use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Table, give_up, launch_loaded, median_of, push_kinds, report_failure, sleep_s, stop, window};
use crate::browsers::{Browser, Session};
use crate::probe::TreeSample;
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

fn slept(session: &Session) -> Vec<u64> {
    session.log_events().iter().filter(|e| e["ev"] == "tab_slept").filter_map(|e| e["t_ns"].as_u64()).collect()
}

fn one_tab(ctx: &Ctx, tabs: usize, env: Vec<(String, String)>, table: &mut Table) -> Result<f64, String> {
    let tag = ctx.tag("sleep");
    let url = ctx.server.url(ctx.page(tabs - 1), &tag, 0);
    let (session, _) = launch_loaded(ctx, Browser::Orbweave, &tag, vec![url], Some(settings()), env)?;
    sleep_s(3);
    let Some(one) = median_of(&window(&session, 3), TreeSample::memory) else {
        return Err(give_up(session, "the memory of some processes could not be read"));
    };
    stop(session, table);
    Ok(one)
}

fn measure(ctx: &Ctx, tabs: usize, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("sleep");
    let conditions = machine::conditions();
    let after = ctx.options.sleep_after_s;
    let env = vec![("ORBWEAVE_BENCH_TAB_SLEEP_AFTER_S".to_string(), after.to_string())];
    let one = one_tab(ctx, tabs, env.clone(), table)?;
    let (session, _) = launch_loaded(ctx, Browser::Orbweave, &tag, ctx.urls(&tag, tabs), Some(settings()), env)?;
    sleep_s(3);
    let awake_samples = window(&session, 3);
    if !slept(&session).is_empty() {
        return Err(give_up(session, "tabs slept before the awake sample was taken; raise --sleep-after"));
    }
    let deadline = Instant::now() + Duration::from_secs(after + 60);
    let mut series = Vec::new();
    while slept(&session).len() + 1 < tabs && Instant::now() < deadline && session.running() {
        series.push(TreeSample::full(&session.members()));
        std::thread::sleep(Duration::from_millis(500));
    }
    let times = slept(&session);
    if times.len() + 1 < tabs {
        return Err(give_up(session, &format!("only {} of {} hidden tabs went to sleep", times.len(), tabs - 1)));
    }
    series.extend(window(&session, 5));
    let asleep_samples = window(&session, 3);
    let (Some(awake), Some(asleep)) = (median_of(&awake_samples, TreeSample::memory), median_of(&asleep_samples, TreeSample::memory))
    else {
        return Err(give_up(session, "the memory of some processes could not be read"));
    };
    let timeline: Vec<(u64, u64)> = series.iter().filter_map(|s| Some((s.t_ns, s.memory()?))).collect();
    let reclaimed = times.iter().min().and_then(|first| time_to_reclaim(&timeline, *first, awake as u64, asleep as u64));
    let scenario = format!("sleep_{tabs}");
    let processes = |samples: &[TreeSample]| median_of(samples, |s| Some(s.count() as u64));
    for (metric, value) in [
        ("sleep.awake_bytes", Some(awake)),
        ("sleep.asleep_bytes", Some(asleep)),
        ("sleep.one_tab_bytes", Some(one)),
        ("sleep.reclaim_ratio", reclaim_ratio(awake, asleep, one)),
        ("sleep.left_per_tab_bytes", Some((asleep - one) / times.len() as f64)),
        ("sleep.time_to_reclaim_ns", reclaimed.map(|ns| ns as f64)),
        ("sleep.processes_awake", processes(&awake_samples)),
        ("sleep.processes_asleep", processes(&asleep_samples)),
        ("sleep.tabs_slept", Some(times.len() as f64)),
    ] {
        table.push(&scenario, Browser::Orbweave, metric, value, &conditions, Value::Null);
    }
    push_kinds(table, &scenario, Browser::Orbweave, "sleep.awake", &awake_samples, &conditions);
    push_kinds(table, &scenario, Browser::Orbweave, "sleep.asleep", &asleep_samples, &conditions);
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    if !ctx.has(Browser::Orbweave) {
        return Err("the sleep suite needs orbweave in --browsers".into());
    }
    let runs = ctx.runs(3);
    let tabs = ctx.options.tabs.as_ref().and_then(|t| t.iter().copied().max()).unwrap_or(20).max(2);
    let mut run = ctx.new_run(
        "sleep",
        &[Browser::Orbweave],
        json!({
            "runs": runs,
            "tabs": tabs,
            "sleep_after_s": ctx.options.sleep_after_s,
            "own_sites": ctx.options.own_sites,
            "orbweave_settings": settings(),
            "metrics": {
                "sleep.awake_bytes": "memory with every tab awake",
                "sleep.asleep_bytes": "memory after every hidden tab went to sleep",
                "sleep.one_tab_bytes": "memory of a separate launch with the visible tab only",
                "sleep.reclaim_ratio": "share of the memory cost of the hidden tabs that sleeping gave back",
                "sleep.left_per_tab_bytes": "memory above the one tab launch, per sleeping tab",
                "sleep.time_to_reclaim_ns": "first tab asleep to 90% of the drop, sampled about twice a second",
            },
        }),
    );
    for browser in ctx.compared().into_iter().filter(|b| !b.is_orbweave()) {
        run.skip("memory after sleeping tabs", browser.id(), "its tab sleep timer cannot be set or observed from outside");
    }
    let mut table = Table::default();
    for round in 0..runs {
        eprintln!("sleep: {tabs} tabs run {}/{runs}", round + 1);
        let outcome = measure(ctx, tabs, &mut table);
        report_failure(&mut run, "memory after sleeping tabs", Browser::Orbweave, outcome);
    }
    table.write(&mut run);
    ctx.finish(&run)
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
