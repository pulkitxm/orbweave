use orbweave_platform::App;
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{spec, tab_field, target_tab};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};

pub const LEVELS: &[f64] = &[0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

pub fn site_key(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host =
        if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or(host) } else { host.split(':').next().unwrap_or(host) };
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

pub fn step(current: f64, direction: i32) -> f64 {
    let index = LEVELS.iter().position(|level| (level - current).abs() < 0.005);
    match (index, direction.signum()) {
        (_, 0) => 1.0,
        (Some(i), 1) => LEVELS[(i + 1).min(LEVELS.len() - 1)],
        (Some(i), _) => LEVELS[i.saturating_sub(1)],
        (None, 1) => LEVELS.iter().copied().find(|level| *level > current).unwrap_or(LEVELS[LEVELS.len() - 1]),
        (None, _) => LEVELS.iter().rev().copied().find(|level| *level < current).unwrap_or(LEVELS[0]),
    }
}

pub fn effective(browser: &Browser, space: &str, url: &str) -> f64 {
    let Some(key) = site_key(url) else {
        return 1.0;
    };
    browser.state.space(space).and_then(|space| space.zoom.get(&key).copied()).unwrap_or(1.0)
}

pub fn apply_saved(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return;
    };
    let level = effective(browser, &space.id.clone(), &entry.url.clone());
    if let Some(webview) = browser.tabs.webview(tab) {
        app.set_zoom(webview, level);
    }
}

pub fn commands() -> Vec<Command> {
    vec![zoom_in(), zoom_out(), zoom_reset()]
}

fn zoom_shape() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id", Shape::string()),
        Field::required("zoom", "Zoom level, 1 is 100 percent", Shape::number()),
        Field::optional("site", "Site the level is remembered for in this Space", Shape::string()),
    ])
}

fn zoom_text(value: &Value) -> String {
    let percent = (value.get("zoom").and_then(Value::as_f64).unwrap_or(1.0) * 100.0).round();
    format!("{} zoom {percent}%", value.get("tab").and_then(Value::as_str).unwrap_or_default())
}

fn zoom_in() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: zoom_shape(),
        examples: &[ex!("Zoom in on the current tab", "{}", "zoom in")],
        ..spec(
            "zoom.in",
            &["zoom", "in"],
            "view",
            "Zoom in",
            "Make the page in a tab larger; the level is remembered for the site in this Space",
            "Use when text is too small to read",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| run(ctx, &args, responder, 1)).with_text(zoom_text)
}

fn zoom_out() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: zoom_shape(),
        examples: &[ex!("Zoom out of the current tab", "{}", "zoom out")],
        ..spec(
            "zoom.out",
            &["zoom", "out"],
            "view",
            "Zoom out",
            "Make the page in a tab smaller; the level is remembered for the site in this Space",
            "Use to fit more of a page on screen",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| run(ctx, &args, responder, -1)).with_text(zoom_text)
}

fn zoom_reset() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: zoom_shape(),
        examples: &[ex!("Reset the zoom of the current tab", "{}", "zoom reset")],
        ..spec(
            "zoom.reset",
            &["zoom", "reset"],
            "view",
            "Actual size",
            "Return a tab to 100 percent zoom and forget the site's level",
            "Use after zooming in or out to get back to normal",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| run(ctx, &args, responder, 0)).with_text(zoom_text)
}

fn run(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, direction: i32) {
    let tab = match target_tab(ctx, args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some((space, entry)) = ctx.browser.state.find_tab(&tab) else {
        return responder.fail(super::util::no_tab(&tab));
    };
    let (space, url) = (space.id.clone(), entry.url.clone());
    let level = step(effective(ctx.browser, &space, &url), direction);
    let site = site_key(&url);
    if let (Some(key), Some(record)) = (&site, ctx.browser.state.space_mut(&space)) {
        if (level - 1.0).abs() < f64::EPSILON {
            record.zoom.remove(key);
        } else {
            record.zoom.insert(key.clone(), level);
        }
    }
    let same_site: Vec<String> = ctx
        .browser
        .state
        .space(&space)
        .map(|record| {
            record.tabs().iter().filter(|other| site.is_some() && site_key(&other.url) == site).map(|other| other.id.clone()).collect()
        })
        .unwrap_or_default();
    for other in same_site.iter().chain(std::iter::once(&tab)) {
        if let Some(webview) = ctx.browser.tabs.webview(other) {
            ctx.app.set_zoom(webview, level);
        }
    }
    ctx.browser.changed();
    let percent = (level * 100.0).round();
    super::window::toast(ctx.browser, ctx.app, &format!("{percent}%"));
    responder.ok(json!({ "tab": tab, "zoom": level, "site": site }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_walk_the_level_list() {
        assert_eq!(step(1.0, 1), 1.1);
        assert_eq!(step(1.0, -1), 0.9);
        assert_eq!(step(5.0, 1), 5.0);
        assert_eq!(step(0.25, -1), 0.25);
        assert_eq!(step(1.3, 1), 1.5);
        assert_eq!(step(1.3, -1), 1.25);
        assert_eq!(step(2.0, 0), 1.0);
    }

    #[test]
    fn site_keys_are_hosts_without_www_or_ports() {
        assert_eq!(site_key("https://www.Example.com:8443/a?b").as_deref(), Some("example.com"));
        assert_eq!(site_key("http://user@127.0.0.1:9000/").as_deref(), Some("127.0.0.1"));
        assert_eq!(site_key("about:blank"), None);
        assert_eq!(site_key("file:///tmp/a.html"), None);
    }
}
