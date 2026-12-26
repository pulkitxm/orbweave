mod support;

use serde_json::json;
use support::{Browser, Fixture};

#[test]
fn a_second_process_opens_a_tab_and_gets_json_back() {
    let fixture = Fixture::start();
    let browser = Browser::launch();
    let url = fixture.url("/page/hello");
    let opened = browser.json(&["tab", "open", &url]);
    let tab = opened["tab"].as_str().expect("tab id");
    assert!(tab.starts_with('t'), "unexpected tab id {tab}");
    assert_eq!(opened["url"], json!(url));
    assert_eq!(opened["title"], json!("hello"));
    let listed = browser.json(&["tabs", "list", "--scope", "mine"]);
    let ids: Vec<&str> = listed["tabs"].as_array().expect("tabs").iter().filter_map(|t| t["tab"].as_str()).collect();
    assert!(ids.contains(&tab), "{tab} missing from {listed}");
}

#[test]
fn errors_print_one_line_and_map_to_exit_codes() {
    let browser = Browser::launch();
    let usage = browser.cli(&["tab", "open"]);
    assert_eq!(usage.status, Some(2), "stderr: {}", usage.stderr);
    let missing = browser.cli(&["tabs", "list", "--space", "nowhere"]);
    assert_eq!(missing.status, Some(1));
    assert_eq!(missing.stderr.trim().lines().count(), 1, "stderr: {}", missing.stderr);
    assert!(missing.stderr.starts_with("not_found: "), "stderr: {}", missing.stderr);
    assert!(missing.stderr.contains("; try "), "stderr: {}", missing.stderr);
}

#[test]
fn mcp_answers_initialize_and_lists_the_core_profile() {
    let browser = Browser::launch();
    let replies = browser.mcp(
        &[],
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "e2e", "version": "1" }
            }}),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        ],
    );
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], json!("orbweave"));
    let names: Vec<&str> = replies[1]["result"]["tools"].as_array().expect("tools").iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"tab_open"), "tools: {names:?}");
    assert!(names.contains(&"tabs_list"), "tools: {names:?}");
}

#[test]
fn a_second_browser_launch_hands_its_url_to_the_running_one() {
    let fixture = Fixture::start();
    let browser = Browser::launch();
    let url = fixture.url("/page/handoff");
    let status = support::command(browser.data_dir()).arg(&url).status().expect("second launch");
    assert!(status.success());
    let started = std::time::Instant::now();
    loop {
        let listed = browser.json(&["tabs", "list", "--scope", "user"]);
        let found = listed["tabs"].as_array().expect("tabs").iter().any(|t| t["url"].as_str() == Some(url.as_str()));
        if found {
            break;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "handoff tab never appeared: {listed}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[test]
fn the_data_dir_flag_finds_the_browser_of_that_directory() {
    let browser = Browser::launch();
    let elsewhere = support::TempDir::new("elsewhere");
    let output = support::command(elsewhere.path())
        .arg("--data-dir")
        .arg(browser.data_dir())
        .args(["tabs", "list", "--json", "--no-launch"])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the cli");
    assert_eq!(output.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let listed: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert!(listed["tabs"].is_array(), "{listed}");
    let relative =
        support::command(elsewhere.path()).args(["--data-dir", "relative", "tabs", "list", "--no-launch"]).output().expect("run");
    assert_eq!(relative.status.code(), Some(2), "stderr: {}", String::from_utf8_lossy(&relative.stderr));
}

#[test]
fn history_reads_page_by_page_newest_first() {
    let fixture = Fixture::start();
    let browser = Browser::launch();
    for name in ["one", "two", "three"] {
        let url = fixture.url(&format!("/page/{name}"));
        assert!(support::command(browser.data_dir()).arg(&url).status().expect("hand over the page").success());
    }
    let page = |offset: &str| browser.json(&["history", "search", "--order", "recent", "--limit", "2", "--offset", offset]);
    let started = std::time::Instant::now();
    while page("1")["entries"].as_array().is_none_or(|found| found.len() < 2) {
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "visits never arrived: {}", page("0"));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let mut times = Vec::new();
    for offset in ["0", "2"] {
        times.extend(page(offset)["entries"].as_array().expect("entries").iter().filter_map(|entry| entry["last_ms"].as_i64()));
    }
    assert_eq!(times.len(), 3, "{times:?}");
    assert!(times.is_sorted_by(|a, b| a >= b), "{times:?}");
}
