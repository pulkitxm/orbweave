#![cfg(not(target_os = "macos"))]

mod support;

use std::path::{Component, Path};

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::Value;
use support::Browser;

struct Sample {
    parts: usize,
    opened: usize,
}

const WHOLE: Sample = Sample { parts: 1, opened: 1 };
const SCENES: Sample = if cfg!(target_os = "linux") { Sample { parts: 4, opened: 4 } } else { Sample { parts: 13, opened: 1 } };
const RANDOM: Sample = if cfg!(target_os = "linux") { Sample { parts: 4, opened: 4 } } else { Sample { parts: 4, opened: 1 } };
const SHOWN: usize = 40;
const LOOKS: usize = 120;
const REPORT: &str = "return new Promise((done) => { const end = Date.now() + 5000; const look = () => { const report = document.getElementById('report'); if (report || Date.now() > end) done(report && report.textContent); else setTimeout(look, 100); }; look(); })";

fn asset(path: &str) -> Response {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui");
    let inside = Path::new(path).components().all(|part| matches!(part, Component::Normal(_)));
    let Some(body) = std::fs::read(root.join(path)).ok().filter(|_| inside) else {
        return Response::new(404);
    };
    let kind = match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "text/javascript; charset=utf-8",
    };
    Response::new(200).header("Content-Type", kind).header("Cache-Control", "max-age=3600").body(body)
}

fn report(browser: &Browser, tab: &str) -> Value {
    let look = || browser.json(&["evaluate", REPORT, "--tab", tab, "--max-bytes", "1048576"])["value"].take();
    let text = std::iter::repeat_with(look).take(LOOKS).find(Value::is_string).unwrap_or_default();
    text.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
}

fn passes(page: &str, Sample { parts, opened }: Sample) {
    let files =
        Router::new().get("/{*path}", |req: Request, ex: &mut Exchange<'_>| ex.respond(asset(req.param("path").unwrap_or_default())));
    let server = Server::bind("127.0.0.1:0", ServerConfig::default(), files).expect("the fixture server starts");
    let browser = Browser::launch();
    browser.json(&["space", "create", "layout", "--ephemeral"]);
    let open = |part: usize| {
        let url = format!("http://{}/tests/layout/{page}.html?{part}/{parts}", server.local_addr());
        browser.json(&["tab", "open", &url, "--space", "layout", "--wait-until", "commit"])["tab"].as_str().expect("a tab id").to_owned()
    };
    let tabs: Vec<String> = (0..opened).map(open).collect();
    let mut found = 0;
    let mut problems = Vec::new();
    for tab in &tabs {
        browser.json(&["tab", "show", tab]);
        let report = report(&browser, tab);
        assert!(report["ran"].as_u64().is_some_and(|ran| ran > 0), "{page} checked nothing: {report}");
        found += report["found"].as_u64().unwrap_or_default();
        problems.extend(report["problems"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
    }
    let first: Vec<&str> = problems.iter().take(SHOWN).map(String::as_str).collect();
    assert!(found == 0, "{found} problems, starting with\n{}", first.join("\n"));
}

#[test]
fn every_surface_fits_at_every_size() {
    passes("scenes", SCENES);
}

#[test]
fn every_page_fits_at_every_width_and_text_size() {
    passes("pages", WHOLE);
}

#[test]
fn nothing_moves_when_pages_load_and_counts_change() {
    passes("steady", WHOLE);
}

#[test]
fn surfaces_drags_and_renames_end_where_they_should() {
    passes("uses", WHOLE);
}

#[test]
fn random_use_keeps_the_interface_true_to_the_browser() {
    passes("random", RANDOM);
}
