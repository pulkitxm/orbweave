#![cfg(target_os = "linux")]

mod screen;
mod support;

use std::time::{Duration, Instant};

use screen::bus::{Item, read};
use screen::{ALT, CONTROL, EXPANDED, FOCUSABLE, Node, SHIFT, SHOWING, Screen, focus_in, on_page, role};
use serde_json::json;
use support::Fixture;

const TAB: u32 = 23;
const SIDEBAR: u32 = 26;

const CONTROLS: [&str; 14] = [
    "push button",
    "toggle button",
    "check box",
    "combo box",
    "entry",
    "password text",
    "link",
    "list item",
    "tree item",
    "menu item",
    "check menu item",
    "radio menu item",
    "separator",
    "alert",
];

fn check(screen: &Screen, place: &str) -> Vec<String> {
    let tree = screen.tree();
    let mut wrong = Vec::new();
    for node in tree.iter().filter(|node| node.is(SHOWING)) {
        let Node { role, name, .. } = node;
        if node.is(FOCUSABLE) && !["document web", "heading", "panel", "section", "scroll pane", "table"].contains(&role.as_str()) {
            if !CONTROLS.contains(&role.as_str()) {
                wrong.push(format!("{place}: a {role} takes the keyboard: {name:?}"));
            }
            if name.is_empty() {
                wrong.push(format!("{place}: a {role} has no name"));
            }
        }
        if ["tree", "list box", "menu", "tool bar", "dialog", "alert", "table"].contains(&role.as_str()) && name.is_empty() {
            wrong.push(format!("{place}: a {role} has no name"));
        }
    }
    wrong
}

#[test]
fn answers_of_the_accessibility_bus_are_read() {
    let text = |text: &str| Item::Text(text.to_owned());
    let children = b"\x1f\0\0\0\0\0\0\0\x02\0\0\0:1\0\0\x02\0\0\0/a\0\0\x02\0\0\0:7\0\0\x02\0\0\0/c\0";
    let listed = Item::List(vec![Item::List(vec![text(":1"), text("/a")]), Item::List(vec![text(":7"), text("/c")])]);
    assert_eq!(read("a(so)", children, 0), Some(vec![listed]));
    assert_eq!(read("v", b"\x01s\0\0\x02\0\0\0it\0", 0), Some(vec![text("it")]));
    assert_eq!(read("(ii)", b"\xff\xff\xff\xff\x07\0\0\0", 0), Some(vec![Item::List(vec![Item::Number(-1), Item::Number(7)])]));
    assert_eq!(read("au", b"\0\0\0\0", 0), Some(vec![Item::List(Vec::new())]));
    assert_eq!(read("s", b"\x09\0\0\0cut", 0), None);
    assert_eq!((role(43), role(9999)), ("push button".to_owned(), "role 9999".to_owned()));
}

#[test]
fn every_control_has_a_role_and_a_name() {
    let fixture = Fixture::start();
    let Some(screen) = Screen::open() else { return };
    screen.ask(&["tab", "open", &fixture.url("/")]);
    screen.ask(&["favorite", "add", "https://example.com/"]);
    screen.ask(&["folder", "create", "Trips"]);
    for (role, name) in [
        ("push button", "Back"),
        ("push button", "Show or hide sidebar"),
        ("entry", "Address"),
        ("push button", "Open example.com"),
        ("tree", "Pinned tabs"),
        ("tree item", "Trips, 0 tabs"),
        ("tree", "Tabs from today"),
        ("push button", "Clear Today"),
        ("tool bar", "Spaces"),
        ("push button", "Settings"),
    ] {
        screen.see(role, name);
    }
    let mut wrong = check(&screen, "main window");
    for (command, title) in [
        (["settings", "show", "general"], "Settings"),
        (["settings", "show", "privacy"], "Settings"),
        (["settings", "show", "shortcuts"], "Settings"),
        (["library", "show", ""], "Library"),
        (["tasks", "show", ""], "Task manager"),
    ] {
        screen.ask(&command[..if command[2].is_empty() { 2 } else { 3 }]);
        screen.see("document web", title);
        wrong.extend(check(&screen, title));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_screen_reader_that_starts_late_hears_where_the_keyboard_is() {
    let fixture = Fixture::start();
    let Some(screen) = Screen::open() else { return };
    let address = screen.see("entry", "Address");
    screen.open_tab(&fixture.url("/"));
    let page = screen
        .wait("the page", || screen.tree().into_iter().find(|node| node.is(FOCUSABLE) && node.role == "link" && node.bus != address.bus));
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    let mut reader = screen.reader([&page.bus, &address.bus]);
    assert!(reader.focus_after(&[], TAB, "the page").at("link", "Next"));
    assert_eq!(reader.focus_after(&[CONTROL, SHIFT], SIDEBAR, "the link").role, "tree item");
}

fn walk(places: &[(&str, serde_json::Value, usize)]) {
    let Some(screen) = Screen::open() else { return };
    for (n, name) in ["One", "Two"].iter().enumerate() {
        screen.person("reading.add", json!({ "url": format!("https://example.com/{n}"), "title": name }));
    }
    let interface = screen.see("entry", "Address").bus;
    for (command, args, least) in places {
        let place = format!("{command} {args}");
        let tab = screen.person(command, args.clone())["id"].clone();
        screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
        let page = screen.wait("the page", || {
            screen.tree().into_iter().find(|node| node.role == "document web" && node.is(SHOWING) && node.bus != interface)
        });
        let shown = Instant::now();
        let controls = || screen.tree().iter().filter(|node| node.bus == page.bus && CONTROLS.contains(&node.role.as_str())).count();
        while controls() < *least && shown.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut reader = screen.reader([&page.bus, &interface]);
        let mut stops: Vec<Node> = Vec::new();
        loop {
            let from = stops.last().map_or("the start".to_owned(), |node| format!("{} {:?}", node.role, node.name));
            let next = reader.focus_after(&[], TAB, &format!("{from} in {place}"));
            if next.bus == interface {
                assert!(next.at("push button", "Show or hide sidebar"), "{place}: Tab leaves the page for {:?}", next.name);
                break;
            }
            assert!(CONTROLS.contains(&next.role.as_str()), "{place}: Tab stops at a {} {:?}", next.role, next.name);
            assert!(!next.name.is_empty(), "{place}: Tab stops at a {} without a name", next.role);
            assert!(!stops.iter().any(|stop| stop.path == next.path), "{place}: Tab goes in circles at {from}");
            stops.push(next);
        }
        assert!(stops.len() >= *least, "{place}: Tab stops only at {stops:?}");
        let back = reader.focus_after(&[SHIFT], TAB, &format!("the interface back into {place}"));
        assert_eq!(back.bus, page.bus, "{place}: Shift+Tab goes to {:?}", back.name);
        drop(reader);
        screen.person("tab.close", json!({ "tab": tab }));
    }
}

#[test]
fn every_page_of_the_browser_can_be_walked_and_left_with_tab() {
    walk(&[
        ("history.show", json!({}), 0),
        ("reading.show", json!({}), 4),
        ("tab.open", json!({ "url": "orbweave://library#archive", "background": false }), 0),
        ("tab.open", json!({ "url": "orbweave://import", "background": false }), 1),
        ("tasks.show", json!({}), 1),
    ]);
}

#[test]
fn the_shortcut_settings_can_be_walked_and_left_with_tab() {
    walk(&[("settings.show", json!({ "section": "shortcuts" }), 60)]);
}

#[test]
fn the_first_settings_can_be_walked_and_left_with_tab() {
    walk(
        &["general", "appearance", "tabs", "search", "privacy", "updates"]
            .map(|section| ("settings.show", json!({ "section": section }), 13)),
    );
}

#[test]
fn the_other_settings_can_be_walked_and_left_with_tab() {
    walk(&["boosts", "passwords", "autofill", "agents", "backups"].map(|section| ("settings.show", json!({ "section": section }), 13)));
}

#[test]
fn the_keyboard_reaches_everything_and_comes_back() {
    let Some(screen) = Screen::open() else { return };
    let tab = screen.wait("the tab", || screen.tree().into_iter().find(|node| node.role == "tree item")).name;
    let chord = [CONTROL, SHIFT];
    let (escape, step, down, up) = (9, 23, 116, 111);
    screen.lands(&chord, 26, "tree item", &tab);
    screen.lands(&[SHIFT], 76, "menu item", "Pin tab");
    let mut wrong = check(&screen, "menu");
    screen.lands(&[], escape, "tree item", &tab);
    screen.lands(&[SHIFT], step, "push button", "Clear Today");
    screen.lands(&[], step, "tree item", &tab);

    screen.lands(&[CONTROL], 44, "push button", "Show history");
    assert!(screen.see("push button", "Show downloads").is(EXPANDED), "the Downloads button does not say it is open");
    wrong.extend(check(&screen, "downloads"));
    screen.lands(&[], escape, "tree item", &tab);

    screen.lands(&[CONTROL], 41, "entry", "Find in page");
    wrong.extend(check(&screen, "find bar"));
    screen.lands(&[], escape, "tree item", &tab);
    screen.key(&[], escape);
    screen.wait("the keyboard to go to the page", || on_page(&screen.tree()).then_some(()));

    screen.lands(&[CONTROL], 28, "combo box", "Command bar");
    wrong.extend(check(&screen, "command bar"));
    screen.key(&[], escape);
    screen.ask(&["folder", "create", "Trips"]);
    screen.see("tree item", "Trips, 0 tabs");
    screen.lands(&chord, 26, "tree item", &tab);
    screen.key(&[ALT], up);
    screen.hear("2 of 2 in Pinned");
    screen.key(&[ALT], up);
    screen.see("tree item", "Trips, 1 tab");
    screen.hear("1 of 1 in Trips");
    screen.lands(&[], up, "tree item", "Trips, 1 tab");
    screen.lands(&[], down, "tree item", &tab);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    screen.lands(&chord, 26, "tree item", &tab);
    let start = screen.focused();
    let mut stops: Vec<Node> = Vec::new();
    for _ in 0..30 {
        let last = stops.last().cloned().or_else(|| start.clone());
        screen.key(&[], step);
        let next = screen.wait("Tab to move the keyboard", || {
            let tree = screen.tree();
            if on_page(&tree) {
                return Some(None);
            }
            focus_in(&tree).filter(|node| Some(node) != last.as_ref()).map(Some)
        });
        let Some(next) = next else { break };
        assert!(!next.name.is_empty(), "Tab stops at a {} without a name", next.role);
        assert!(!stops.contains(&next), "Tab goes around the interface and never reaches the page: {stops:?}");
        stops.push(next);
    }
    let names: Vec<&str> = stops.iter().map(|node| node.name.as_str()).collect();
    assert!(names.contains(&"New tab") && names.contains(&"Settings"), "Tab skipped a control: {names:?}");
}
