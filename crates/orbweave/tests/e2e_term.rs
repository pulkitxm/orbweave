#![cfg(any(target_os = "macos", target_os = "linux"))]

mod support;

use serde_json::{Value, json};
use support::{BINARY, Browser, Fixture};

fn drive(browser: &Browser, url: &str, mode: &str) -> Value {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/term/drive.py");
    let run = std::process::Command::new("python3")
        .arg("-I")
        .arg(script)
        .arg(BINARY)
        .arg(url)
        .arg(mode)
        .env("ORBWEAVE_DATA_DIR", browser.data_dir())
        .env("ORBWEAVE_HIDDEN", "1")
        .env("ORBWEAVE_FILTER_DOWNLOADS", "off")
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .env_remove("ORBWEAVE_AGENT")
        .output()
        .expect("python3 runs the pty driver");
    let report: Value = serde_json::from_slice(&run.stdout)
        .unwrap_or_else(|error| panic!("driver output is not JSON ({error}): {}", String::from_utf8_lossy(&run.stderr)));
    report
}

fn browse_in_images(mode: &str) {
    let fixture = Fixture::start();
    let browser = Browser::launch();
    let report = drive(&browser, &fixture.url("/term"), mode);
    for step in report["steps"].as_array().into_iter().flatten() {
        assert_eq!(step["ok"], json!(true), "{report}");
    }
    assert_eq!(report["exit"], json!(0), "{report}");
    let tabs = browser.json(&["tabs", "list"]);
    assert!(!tabs.to_string().contains("/term"), "the terminal tab is closed: {tabs}");
}

#[test]
fn the_terminal_view_paints_frames_and_forwards_clicks_and_typing() {
    browse_in_images("kitty");
}

#[test]
fn iterm_images_repaint_only_what_changed() {
    browse_in_images("iterm");
}

#[test]
fn sixel_images_repaint_only_what_changed() {
    browse_in_images("sixel");
}

#[test]
fn sixel_is_picked_from_the_device_attributes() {
    browse_in_images("detect-sixel");
}

#[test]
fn text_mode_reads_the_page_and_opens_addresses() {
    let fixture = Fixture::start();
    let browser = Browser::launch();
    let report = drive(&browser, &fixture.url("/"), "text");
    for step in report["steps"].as_array().into_iter().flatten() {
        assert_eq!(step["ok"], json!(true), "{report}");
    }
    assert_eq!(report["exit"], json!(0), "{report}");
}
