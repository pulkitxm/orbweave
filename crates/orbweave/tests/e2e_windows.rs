#![cfg(target_os = "linux")]

mod screen;
mod support;

use screen::Screen;
use serde_json::json;
use support::Fixture;

fn on_view(screen: &Screen, tab: &str, shown: bool) {
    let wanted = if shown { "visible" } else { "hidden" };
    screen.wait(&format!("{tab} to be {wanted}"), || (screen.evaluate(tab, "document.visibilityState") == wanted).then_some(()));
}

fn second_window(screen: &Screen, url: &str) -> String {
    let opened = screen.person("window.new", json!({}));
    let tab = opened["tab"].as_str().expect("the tab of the second window").to_owned();
    screen.person("navigate", json!({ "tab": tab, "url": url }));
    screen.click(900, 500);
    tab
}

#[test]
fn an_empty_space_shows_in_the_window_in_use_and_leaves_the_other_alone() {
    let pages = Fixture::start();
    let Some(screen) = Screen::open() else { return };
    let first = screen.open_tab(&pages.url("/"));
    let second = second_window(&screen, &pages.url("/"));
    on_view(&screen, &first, true);
    on_view(&screen, &second, true);
    screen.person("space.create", json!({ "name": "Empty", "ephemeral": false, "switch": true }));
    on_view(&screen, &second, false);
    on_view(&screen, &first, true);
}

#[test]
fn closing_the_tab_of_one_window_takes_no_tab_from_the_other() {
    let pages = Fixture::start();
    let Some(screen) = Screen::open() else { return };
    let spare = screen.open_tab(&pages.url("/"));
    let first = screen.open_tab(&pages.url("/"));
    let second = second_window(&screen, &pages.url("/"));
    on_view(&screen, &first, true);
    on_view(&screen, &spare, false);
    screen.person("tab.close", json!({ "tab": second }));
    on_view(&screen, &first, true);
    on_view(&screen, &spare, true);
}

#[test]
fn a_restored_backup_fills_every_window() {
    let pages = Fixture::start();
    let Some(screen) = Screen::open() else { return };
    let first = screen.open_tab(&pages.url("/"));
    let second = second_window(&screen, &pages.url("/"));
    on_view(&screen, &first, true);
    let target = format!("folder:{}", screen.data_dir().join("copies").display());
    screen.person("backup.run", json!({ "target": target, "exclude": ["sessions"], "password": "synthetic" }));
    screen.person("backup.restore", json!({ "bundle": "latest", "target": target, "password": "synthetic" }));
    for tab in [&first, &second] {
        screen.wait(&format!("{tab} to be loaded for its window"), || (screen.listed(tab)["sleeping"] == false).then_some(()));
    }
}
