pub mod agent;
pub mod idle;
pub mod memory;
pub mod size;
pub mod sleep;
pub mod startup;

use std::time::Duration;

use serde_json::Value;

use crate::Ctx;
use crate::browsers::{Browser, Launch, Session};

pub fn urls(ctx: &Ctx, tag: &str, tabs: usize) -> Vec<String> {
    if tabs <= 1 {
        return vec![ctx.server.url("blank-ntp.html", tag, 0)];
    }
    (0..tabs).map(|i| ctx.server.url(ctx.page(i), tag, i)).collect()
}

pub fn launch(
    ctx: &Ctx,
    browser: Browser,
    urls: Vec<String>,
    settings: Option<Value>,
    env: Vec<(String, String)>,
) -> Result<Session, String> {
    ctx.setup.launch(browser, Launch { urls, settings: if browser.is_orbweave() { settings } else { None }, env })
}

pub fn wait_loaded(ctx: &Ctx, tag: &str, tabs: usize) -> usize {
    let timeout = Duration::from_secs(30 + 2 * tabs as u64);
    let beacons = ctx.server.wait(tag, "load", tabs, timeout);
    let mut pages: Vec<String> = beacons.iter().filter_map(|b| b.body.get("query").and_then(Value::as_str).map(str::to_owned)).collect();
    pages.sort();
    pages.dedup();
    pages.len()
}

pub fn sleep_s(seconds: u64) {
    std::thread::sleep(Duration::from_secs(seconds));
}
