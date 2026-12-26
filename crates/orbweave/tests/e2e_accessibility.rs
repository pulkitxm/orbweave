#![cfg(target_os = "linux")]

mod screen;
mod support;

use screen::{ALT, CONTROL, EXPANDED, FOCUSABLE, Node, SHIFT, SHOWING, Screen, focus_in, on_page, role, states, words};
use support::Fixture;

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
    assert_eq!(words("([(':1.1', objectpath '/a/b'), (':1.7', '/c')],)"), [":1.1", "/a/b", ":1.7", "/c"]);
    assert_eq!(role("(uint32 43,)").as_deref(), Some("push button"));
    assert_eq!(role("(uint32 9999,)").as_deref(), Some("role 9999"));
    assert_eq!(states("([uint32 4096, 0],)"), 4096);
    assert_eq!(states("([uint32 0, 0],)"), 0);
}

#[test]
fn every_control_has_a_role_and_a_name() {
    let fixture = Fixture::start();
    let Some(screen) = Screen::open() else { return };
    screen.ask(&["tab", "open", &fixture.url("/")]);
    screen.ask(&["favorite", "add", "https://example.com/"]);
    screen.ask(&["folder", "create", "Trips"]);
    for (role, name) in [
        ("push button", "Go back"),
        ("push button", "Toggle sidebar"),
        ("entry", "Address"),
        ("push button", "Open example.com"),
        ("tree", "Pinned tabs"),
        ("tree item", "Trips, 0 tabs"),
        ("tree", "Tabs from today"),
        ("push button", "Clear Today"),
        ("tool bar", "Spaces"),
        ("push button", "Open settings"),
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
    assert!(names.contains(&"New tab") && names.contains(&"Open settings"), "Tab skipped a control: {names:?}");
}
