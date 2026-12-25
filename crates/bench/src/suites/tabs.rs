use std::process::Child;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Table, give_up, launch_loaded, report_failure, sleep_s, stop};
use crate::browsers::Browser;
use crate::{BLANK, Ctx, machine};

fn finish(mut child: Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn measure(ctx: &Ctx, browser: Browser, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("tab");
    let conditions = machine::conditions();
    let (session, _) = launch_loaded(ctx, browser, &tag, ctx.urls(&tag, 1), None, Vec::new())?;
    sleep_s(2);
    for index in 1..=ctx.options.opens {
        let (start, child) = match ctx.setup.open_tab(&session, &ctx.server.url(BLANK, &tag, index)) {
            Ok(opened) => opened,
            Err(error) => return Err(give_up(session, &error)),
        };
        let loaded = ctx.server.wait_page(&tag, index, "load", Duration::from_secs(20), || session.running());
        finish(child);
        let (Some(loaded), Some(requested)) = (loaded, ctx.server.requested_at(&tag, index)) else {
            return Err(give_up(session, "a tab opened by a second launch did not load"));
        };
        let since = |t_ns: u64| t_ns.checked_sub(start).map(|ns| ns as f64);
        table.push("tab_open", browser, "tab.open_to_request_ns", since(requested), &conditions, Value::Null);
        table.push("tab_open", browser, "tab.open_to_load_ns", since(loaded.t_ns), &conditions, Value::Null);
        std::thread::sleep(Duration::from_millis(500));
    }
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(5);
    let browsers = ctx.compared();
    let mut run = ctx.new_run(
        "tabs",
        &browsers,
        json!({
            "runs": runs,
            "opens_per_run": ctx.options.opens,
            "page": BLANK,
            "method": "start the browser command a second time with a URL and the same temporary profile; the running browser opens it in a new tab",
            "metrics": {
                "tab.open_to_request_ns": "second launch to the request for the page reaching the corpus server",
                "tab.open_to_load_ns": "second launch to the load message of the page",
            },
        }),
    );
    let mut table = Table::default();
    let (able, unable): (Vec<Browser>, Vec<Browser>) = browsers.iter().partition(|b| b.tab_handoff().is_ok());
    for browser in unable {
        run.skip("tab open", browser.id(), browser.tab_handoff().err().unwrap_or_default());
    }
    for round in 0..runs {
        for browser in ctx.shuffled(round * 13 + 5, &able) {
            eprintln!("tabs: {} run {}/{runs}", browser.id(), round + 1);
            let outcome = measure(ctx, browser, &mut table);
            report_failure(&mut run, "tab open", browser, outcome);
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}
