use std::time::Duration;

use serde_json::{Value, json};

use super::{Table, extra_pages, give_up, launch, report_failure, stop, viewport, with};
use crate::browsers::{Browser, milestone};
use crate::{Ctx, machine};

const MILESTONES: [(&str, &str); 6] = [
    ("start.process_start_ns", "process_start"),
    ("start.event_loop_ready_ns", "event_loop_ready"),
    ("start.window_created_ns", "window_created"),
    ("start.tab_created_ns", "tab_created"),
    ("start.nav_finished_ns", "nav_finished"),
    ("start.chrome_ready_ns", "chrome_ready"),
];

fn once(ctx: &Ctx, browser: Browser, scenario: &str, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("st");
    let conditions = machine::conditions();
    if scenario == "cold" {
        machine::drop_file_caches()?;
    }
    let session = launch(ctx, browser, ctx.urls(&tag, 1), None, Vec::new())?;
    let wait = |kind| ctx.server.wait_page(&tag, 0, kind, Duration::from_secs(60), || session.running());
    let (paint, frame) = (wait("paint"), wait("frame"));
    let (Some(paint), Some(frame)) = (paint, frame) else {
        return Err(give_up(session, "the first page did not report a paint and a frame"));
    };
    let content_paint = ctx.server.wait_page(&tag, 0, "fcp", Duration::from_secs(1), || true);
    if let Some(problem) = extra_pages(ctx, &tag, 1) {
        return Err(give_up(session, &problem));
    }
    let events = session.log_events();
    let since_spawn = |t_ns: u64| t_ns.checked_sub(session.spawn_ns).map(|ns| ns as f64);
    let conditions = with(conditions, "viewport", viewport(&paint));
    let mut push = |metric: &str, value: Option<f64>| table.push(scenario, browser, metric, value, &conditions, Value::Null);
    push("start.first_paint_ns", since_spawn(paint.t_ns));
    push("start.loaded_frame_ns", since_spawn(frame.t_ns));
    let content_wall_ms = content_paint.and_then(|beacon| beacon.page_paint_wall_ms());
    push("start.content_paint_ns", content_wall_ms.map(|ms| ms * 1e6 - session.spawn_wall_us as f64 * 1e3));
    for (metric, ev) in MILESTONES {
        push(metric, milestone(&events, ev).and_then(since_spawn));
    }
    stop(session, table);
    Ok(())
}

fn cli_version(ctx: &Ctx, runs: usize, table: &mut Table) -> Result<(), String> {
    let conditions = machine::conditions();
    for i in 0..runs + 3 {
        let start = orbweave_sys::clock::monotonic_ns();
        let out = std::process::Command::new(&ctx.setup.app).arg("--version").output().map_err(|e| e.to_string())?;
        let spent = orbweave_sys::clock::monotonic_ns() - start;
        if !out.status.success() {
            return Err(format!("orbweave --version failed: {}", out.status));
        }
        if i >= 3 {
            table.push("cli_version", Browser::Orbweave, "start.cli_version_ns", Some(spent as f64), &conditions, Value::Null);
        }
    }
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(10);
    let warmup = ctx.warmup(2);
    let cold = ctx.options.cold;
    let mut run = ctx.new_run(
        "startup",
        &ctx.browsers,
        json!({
            "runs": runs,
            "warmup": warmup,
            "cold_runs": cold,
            "start_page": "blank-ntp.html from the local corpus server",
            "scenarios": {
                "cold": "the file cache of the machine is dropped before each launch, fresh profile",
                "warm": "launches after the discarded warmup launches, fresh profile each time, file cache warm",
                "cli_version": "orbweave --version, spawn to exit, after 3 discarded calls",
            },
            "metrics": {
                "start.loaded_frame_ns": "spawn to the message sent two animation frames after the load event",
                "start.first_paint_ns": "spawn to the first paint message reaching the harness",
                "start.content_paint_ns": "spawn to first-contentful-paint as the page reports it, wall clock",
                "start.<milestone>_ns": "orbweave only: spawn to that bench log milestone",
            },
        }),
    );
    let mut table = Table::default();
    let cold_ready = if cold == 0 { Err("not asked for: pass --cold N".to_owned()) } else { machine::drop_file_caches() };
    match cold_ready {
        Ok(()) => {
            for round in 0..cold {
                for browser in ctx.shuffled(round, &ctx.browsers) {
                    eprintln!("startup: cold {} run {}/{cold}", browser.id(), round + 1);
                    let outcome = once(ctx, browser, "cold", &mut table);
                    report_failure(&mut run, "cold start", browser, outcome);
                }
            }
        }
        Err(why) => run.skip("cold start", "all", &why),
    }
    let mut discarded = Table::default();
    for round in 0..warmup + runs {
        let measured = round >= warmup;
        for browser in ctx.shuffled(round + 100, &ctx.browsers) {
            eprintln!("startup: {} {} run {}/{}", if measured { "warm" } else { "warmup" }, browser.id(), round + 1, warmup + runs);
            let outcome = once(ctx, browser, "warm", if measured { &mut table } else { &mut discarded });
            report_failure(&mut run, "warm start", browser, outcome);
        }
    }
    if ctx.has(Browser::Orbweave) {
        let outcome = cli_version(ctx, runs, &mut table);
        report_failure(&mut run, "orbweave --version", Browser::Orbweave, outcome);
    }
    table.write(&mut run);
    ctx.finish(&run)
}
