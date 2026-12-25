use std::time::Duration;

use serde_json::{Value, json};

use super::{Table, extra_pages, give_up, launch, report_failure, stop, viewport, with};
use crate::browsers::Browser;
use crate::{Ctx, machine};

fn ms(value: f64) -> f64 {
    value * 1e6
}

fn measure(ctx: &Ctx, browser: Browser, table: &mut Table) -> Result<(), String> {
    let tag = ctx.tag("load");
    let conditions = machine::conditions();
    let pages: Vec<&str> = (0..ctx.options.pages).map(|i| ctx.page(i)).collect();
    ctx.server.chain(&tag, pages.iter().enumerate().map(|(i, page)| ctx.server.url(page, &tag, i + 1)).collect());
    let session = launch(ctx, browser, ctx.urls(&tag, 1), None, Vec::new())?;
    let timeout = Duration::from_secs(30 + 5 * pages.len() as u64);
    let frames = ctx.server.wait_pages(&tag, "frame", pages.len() + 1, timeout, || session.running());
    let loads = ctx.server.wait_pages(&tag, "load", pages.len() + 1, Duration::ZERO, || true);
    if frames.len() <= pages.len() || loads.len() <= pages.len() {
        return Err(give_up(session, &format!("only {} of {} pages finished", loads.len().saturating_sub(1), pages.len())));
    }
    if let Some(problem) = extra_pages(ctx, &tag, pages.len() + 1) {
        return Err(give_up(session, &problem));
    }
    let mut total = Some(0.0);
    for (index, page) in pages.iter().enumerate().map(|(i, page)| (i + 1, page)) {
        let scenario = page.trim_end_matches(".html");
        let load = &loads[index];
        let conditions = with(conditions.clone(), "viewport", viewport(load));
        let event = load.number("load").filter(|value| *value > 0.0).map(ms);
        let served = ctx.server.requested_at(&tag, index).and_then(|at| load.t_ns.checked_sub(at)).map(|ns| ns as f64);
        let paint = ctx.server.wait_page(&tag, index, "fcp", Duration::ZERO, || true);
        table.push(scenario, browser, "load.load_event_ns", event, &conditions, Value::Null);
        table.push(scenario, browser, "load.request_to_load_ns", served, &conditions, Value::Null);
        table.push(scenario, browser, "load.content_paint_ns", paint.and_then(|p| p.number("fcp")).map(ms), &conditions, Value::Null);
        total = total.zip(event).map(|(sum, value)| sum + value);
    }
    table.push("all_pages", browser, "load.load_event_total_ns", total, &conditions, Value::Null);
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(5);
    let browsers = ctx.compared();
    let mut run = ctx.new_run(
        "load",
        &browsers,
        json!({
            "runs": runs,
            "pages": (0..ctx.options.pages).map(|i| ctx.page(i)).collect::<Vec<_>>(),
            "method": "one tab visits the corpus pages in order; each page moves on half a second after its load event",
            "metrics": {
                "load.load_event_ns": "navigation start to the end of the load event, from the Navigation Timing of the page",
                "load.content_paint_ns": "navigation start to first-contentful-paint, from the page",
                "load.request_to_load_ns": "page request reaching the corpus server to the load message arriving, on the harness clock",
                "load.load_event_total_ns": "sum of load.load_event_ns over the pages of one run",
            },
        }),
    );
    let mut table = Table::default();
    for round in 0..runs {
        for browser in ctx.shuffled(round * 17 + 3, &browsers) {
            eprintln!("load: {} run {}/{runs}", browser.id(), round + 1);
            let outcome = measure(ctx, browser, &mut table);
            report_failure(&mut run, "page load", browser, outcome);
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}
