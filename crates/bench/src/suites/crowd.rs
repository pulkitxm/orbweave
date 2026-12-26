use std::time::Duration;

use serde_json::{Value, json};

use super::{Table, extra_pages, give_up, report_failure, sleep_s, stop};
use crate::browsers::{Browser, Launch, Session, milestone};
use crate::probe::{self, TreeSample};
use crate::{BLANK, Ctx, machine};

const SPACE: &str = "s_bench";

fn state(tabs: usize, first: &str) -> Value {
    let now = orbweave_sys::now_ms();
    let today: Vec<Value> = (0..tabs)
        .map(|index| {
            let url = if index == 0 { first.to_owned() } else { format!("https://site{index}.example.com/") };
            json!({ "type": "tab", "id": format!("t{index}"), "url": url, "title": format!("Tab {index}"), "created_ms": now, "last_active_ms": now })
        })
        .collect();
    json!({
        "version": 1,
        "active_space": SPACE,
        "spaces": [{ "id": SPACE, "name": "Bench", "store_key": "0123456789abcdef0123456789abcdef", "today": today, "active_tab": "t0" }],
    })
}

fn history(entries: usize) -> String {
    let now = orbweave_sys::now_ms();
    (0..entries)
        .map(|index| {
            let url = format!("https://site{}.example.com/page/{index}", index % 700);
            let visit =
                json!({ "url": url, "title": format!("Page {index}"), "space": SPACE, "at_ms": now - (entries - index) as i64 * 60_000 });
            format!("{visit}\n")
        })
        .collect()
}

fn cpu_ns(session: &Session) -> Option<u64> {
    TreeSample::cpu(&session.members()).cpu_ns()
}

fn measure(ctx: &Ctx, tabs: usize, visits: usize, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("crowd");
    let conditions = machine::conditions();
    let scenario = format!("crowd_{tabs}");
    let launch = Launch {
        files: vec![("state.json", state(tabs, &ctx.server.url(BLANK, &tag, 0)).to_string()), ("history.jsonl", history(visits))],
        settings: Some(json!({ "tabs": { "sleep_enabled": false, "archive_enabled": false } })),
        ..Launch::default()
    };
    let session = ctx.setup.launch(Browser::Orbweave, launch)?;
    let loaded = |index: usize| ctx.server.wait_page(&tag, index, "load", Duration::from_secs(30), || session.running()).is_some();
    if !loaded(0) {
        return Err(give_up(session, "the restored tab did not load"));
    }
    sleep_s(6);
    if let Some(problem) = extra_pages(ctx, &tag, 1) {
        return Err(give_up(session, &problem));
    }
    let events = session.log_events();
    let ready = milestone(&events, "chrome_ready").and_then(|at| at.checked_sub(session.spawn_ns));
    table.push(&scenario, Browser::Orbweave, "crowd.chrome_ready_ns", ready.map(|ns| ns as f64), &conditions, Value::Null);
    let before = cpu_ns(&session);
    for index in 1..=ctx.options.opens {
        let mut child = match ctx.setup.open_tab(&session, &ctx.server.url(BLANK, &tag, index)) {
            Ok((_, child)) => child,
            Err(error) => return Err(give_up(session, &error)),
        };
        let opened = loaded(index);
        let _ = child.wait();
        if !opened {
            return Err(give_up(session, "an opened tab did not load"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let spent = cpu_ns(&session).zip(before).map(|(now, before)| now.saturating_sub(before) as f64 / ctx.options.opens as f64);
    table.push(&scenario, Browser::Orbweave, "crowd.open_tab_cpu_ns", spent, &conditions, Value::Null);
    sleep_s(5);
    let samples = super::every_second(&session, 11, TreeSample::cpu);
    let rest = probe::activity(&samples, |_| true);
    table.push(&scenario, Browser::Orbweave, "crowd.wakeups_per_s", rest.wakeups_per_s(), &conditions, Value::Null);
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    if !ctx.has(Browser::Orbweave) {
        return Err("the crowd suite needs orbweave in --browsers".into());
    }
    let runs = ctx.runs(5);
    let many = ctx.options.tabs.as_ref().and_then(|tabs| tabs.iter().copied().max()).unwrap_or(300).max(2);
    let scenarios = [(1, 0), (many, 50_000)];
    let mut run = ctx.new_run(
        "crowd",
        &[Browser::Orbweave],
        json!({
            "runs": runs,
            "opens_per_run": ctx.options.opens,
            "scenarios": {"crowd_1": "a profile with one tab", "crowd_N": "a profile with N tabs, all but one asleep, and 50000 visits in the history"},
            "metrics": {
                "crowd.chrome_ready_ns": "spawn to the interface being ready",
                "crowd.open_tab_cpu_ns": "CPU time of every process of the browser per opened tab, half a second after each load included",
                "crowd.wakeups_per_s": "wakeups of every process over ten seconds at rest",
            },
        }),
    );
    let mut table = Table::default();
    for round in 0..runs {
        for step in 0..scenarios.len() {
            let (tabs, visits) = scenarios[(round + step) % scenarios.len()];
            eprintln!("crowd: {tabs} tabs run {}/{runs}", round + 1);
            let outcome = measure(ctx, tabs, visits, &mut table);
            report_failure(&mut run, &format!("{tabs} tabs"), Browser::Orbweave, outcome);
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_holds_the_tabs_and_visits_asked_for() {
        let state = state(300, "http://127.0.0.1:1/");
        let today = state["spaces"][0]["today"].as_array().unwrap();
        assert_eq!(today.len(), 300);
        assert_eq!(today[0]["url"], "http://127.0.0.1:1/");
        assert_eq!(state["spaces"][0]["active_tab"], today[0]["id"]);
        let history = history(3);
        assert_eq!(history.lines().count(), 3);
        assert!(history.lines().all(|line| serde_json::from_str::<Value>(line).unwrap()["space"] == SPACE));
    }
}
