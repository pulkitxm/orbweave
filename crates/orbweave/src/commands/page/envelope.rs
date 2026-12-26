use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use orbweave_platform::App;
use serde_json::{Value, json};

use super::common::{Live, SETTLE_CAP, elapsed_ms, short_url, text};
use super::engine;
use crate::browser::Browser;
use crate::command::Responder;
use crate::commands::env::dangerous::refusal;
use crate::error::{ErrorCode, Failure};

const FIRST_LOOK: Duration = Duration::from_millis(120);
const AFTER_LOAD: Duration = Duration::from_millis(100);
const NETWORK_CAP: u64 = 5000;
const DIFF_TOKENS: u64 = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
    None,
    Auto,
    Network,
    Ms(u64),
}

pub fn parse_settle(raw: Option<&str>) -> Result<Settle, Failure> {
    match raw.unwrap_or("auto") {
        "auto" => Ok(Settle::Auto),
        "none" => Ok(Settle::None),
        "network" => Ok(Settle::Network),
        other => other
            .parse::<u64>()
            .map(|ms| Settle::Ms(ms.min(60_000)))
            .map_err(|_| Failure::Usage(format!("settle must be auto, none, network or milliseconds, got {other:?}"))),
    }
}

#[derive(Debug, Clone, Default)]
pub struct Marks {
    pub navigations: u64,
    pub dialogs: usize,
    pub popups: usize,
    pub downloads: usize,
}

pub fn marks(browser: &mut Browser, tab: &str) -> Marks {
    let state = browser.page.tab(tab);
    Marks { navigations: state.navigations, dialogs: state.dialogs.len(), popups: state.popups.len(), downloads: state.downloads.len() }
}

pub struct Action {
    pub name: &'static str,
    pub label: String,
    pub input: &'static str,
    pub settle: Settle,
    pub quiet: bool,
    pub started: Instant,
    pub marks: Marks,
    pub live: Live,
}

impl Action {
    pub fn new(browser: &mut Browser, live: Live, name: &'static str, label: String, args: &Value) -> Result<Action, Failure> {
        let settle = parse_settle(text(args, "settle"))?;
        let quiet = args.get("quiet").and_then(Value::as_bool).unwrap_or(false);
        let marks = marks(browser, &live.tab);
        if !name.starts_with("wait_") {
            browser.page.tab(&live.tab).recent = Some(marks.clone());
        }
        Ok(Action { name, label, input: "js", settle, quiet, started: Instant::now(), marks, live })
    }

    pub fn native(mut self, native: bool) -> Self {
        if native {
            self.input = "native";
        }
        self
    }
}

type Settled = Box<dyn FnOnce(&mut Browser, &mut App, u64)>;

struct Once(Rc<RefCell<Option<Settled>>>);

impl Once {
    fn new(then: Settled) -> Once {
        Once(Rc::new(RefCell::new(Some(then))))
    }

    fn share(&self) -> Once {
        Once(Rc::clone(&self.0))
    }

    fn fire(&self, browser: &mut Browser, app: &mut App, ms: u64) {
        let then = self.0.borrow_mut().take();
        if let Some(then) = then {
            then(browser, app, ms);
        }
    }
}

fn navigated(browser: &mut Browser, tab: &str, marks: &Marks) -> bool {
    browser.page.tab(tab).navigations != marks.navigations || browser.tabs.live(tab).is_some_and(|live| live.loading)
}

pub fn settle(browser: &mut Browser, app: &mut App, tab: &str, how: Settle, marks: Marks, then: Settled) {
    let started = Instant::now();
    let cap = match how {
        Settle::None => return then(browser, app, 0),
        Settle::Ms(ms) => {
            browser.timers.after(Duration::from_millis(ms), Box::new(move |browser, app| then(browser, app, ms)));
            return;
        }
        Settle::Auto => SETTLE_CAP,
        Settle::Network => NETWORK_CAP,
    };
    let once = Once::new(then);
    let fallback = once.share();
    browser.timers.after(Duration::from_millis(cap + 2000), Box::new(move |browser, app| fallback.fire(browser, app, elapsed_ms(started))));
    let settling = Settling { tab: tab.to_owned(), marks, cap, started, once };
    browser.timers.after(
        FIRST_LOOK,
        Box::new(move |browser, app| {
            if super::dialog_blocks(browser, &settling.tab).is_some() {
                return settling.done(browser, app);
            }
            if navigated(browser, &settling.tab, &settling.marks) {
                return settling.arrive(browser, app);
            }
            let limit = settling.left().max(100);
            settling.quiet_network(browser, app, limit, |settling, browser, app| {
                if navigated(browser, &settling.tab, &settling.marks) {
                    settling.arrive(browser, app);
                } else {
                    settling.done(browser, app);
                }
            });
        }),
    );
}

struct Settling {
    tab: String,
    marks: Marks,
    cap: u64,
    started: Instant,
    once: Once,
}

impl Settling {
    fn left(&self) -> u64 {
        self.cap.saturating_sub(elapsed_ms(self.started))
    }

    fn done(self, browser: &mut Browser, app: &mut App) {
        self.once.fire(browser, app, elapsed_ms(self.started));
    }

    fn arrive(self, browser: &mut Browser, app: &mut App) {
        let tab = self.tab.clone();
        let quiet = move |browser: &mut Browser, app: &mut App| {
            let limit = self.left().max(200);
            self.quiet_network(browser, app, limit, Settling::done);
        };
        let loaded = move |browser: &mut Browser, _: &mut App, _: Result<String, String>| {
            browser.timers.after(AFTER_LOAD, Box::new(quiet));
        };
        browser.when_loaded(app, &tab, Box::new(loaded));
    }

    fn quiet_network(self, browser: &mut Browser, app: &mut App, limit: u64, then: fn(Settling, &mut Browser, &mut App)) {
        let tab = self.tab.clone();
        let args = json!({ "network_idle": true, "idle_ms": 150, "timeout_ms": limit });
        engine::call(browser, app, &tab, "wait", args, Box::new(move |browser, app, _| then(self, browser, app)));
    }
}

pub type Diffed = Box<dyn FnOnce(&mut Browser, &mut App, Option<String>)>;

pub fn diff(browser: &mut Browser, app: &mut App, tab: &str, marks: &Marks, then: Diffed) {
    if super::dialog_blocks(browser, tab).is_some() {
        return then(browser, app, None);
    }
    let moved = browser.page.tab(tab).navigations != marks.navigations;
    let base = if moved { None } else { engine::base_for(browser, tab) };
    let args = engine::snapshot_args(true, base, if base.is_some() { 0 } else { DIFF_TOKENS });
    let id = tab.to_owned();
    engine::call(
        browser,
        app,
        tab,
        "snapshot",
        args,
        Box::new(move |browser, app, result| match result {
            Ok(value) => {
                engine::remember(browser, &id, &value);
                let body = engine::label_snapshot(value.get("text").and_then(Value::as_str).unwrap_or_default(), &id);
                let text = if moved { format!("diff {id} full (navigated)\n{body}") } else { body };
                then(browser, app, Some(text));
            }
            Err(_) => then(browser, app, None),
        }),
    );
}

fn event_lines(browser: &mut Browser, tab: &str, marks: &Marks) -> Vec<String> {
    let state = browser.page.tab(tab);
    let mut lines = Vec::new();
    for dialog in state.dialogs.iter().skip(marks.dialogs) {
        let field = |key: &str| dialog.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        lines.push(format!("dialog {} {:?} {}", field("kind"), field("message"), field("result")));
    }
    let popups: Vec<String> = state.popups.iter().skip(marks.popups).cloned().collect();
    for download in state.downloads.iter().skip(marks.downloads) {
        let field = |key: &str| download.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        lines.push(format!("download {} started {:?}", field("id"), field("name")));
    }
    for popup in popups {
        let url = browser.tab_url(&popup);
        lines.push(format!("popup {popup} {}", short_url(&url)));
    }
    lines
}

pub fn finish(browser: &mut Browser, app: &mut App, action: Action, outcome: Result<Value, Failure>, responder: Responder) {
    let tab = action.live.tab.clone();
    let outcome = match outcome {
        Err(Failure::Command(error))
            if error.code == ErrorCode::DialogOpen && browser.page.tab(&tab).dialogs.len() > action.marks.dialogs =>
        {
            Ok(json!({ "dialog": error.message }))
        }
        other => other,
    };
    let result = match outcome {
        Ok(result) => result,
        Err(failure) => return responder.send(Err(failure)),
    };
    let ms = elapsed_ms(action.started);
    let marks = action.marks.clone();
    let how = action.settle;
    settle(
        browser,
        app,
        &tab.clone(),
        how,
        marks,
        Box::new(move |browser, app, settle_ms| {
            if let Some(refusal) = refusal(browser, &tab) {
                return responder.fail(refusal);
            }
            let marks = action.marks.clone();
            let mut envelope = json!({
                "ok": true,
                "action": action.name,
                "tab": tab,
                "input": action.input,
                "ms": ms,
                "settleMs": settle_ms,
                "result": tidy(result),
            });
            if !action.label.is_empty() {
                envelope["target"] = json!(action.label);
            }
            let events = event_lines(browser, &tab, &marks);
            if !events.is_empty() {
                envelope["events"] = json!(events);
            }
            if browser.page.tab(&tab).navigations != marks.navigations {
                envelope["nav"] = json!(browser.tab_url(&tab));
            }
            if action.live.woke {
                envelope["woke"] = json!(true);
            }
            if action.quiet {
                return responder.ok(envelope);
            }
            diff(
                browser,
                app,
                &tab,
                &marks,
                Box::new(move |_browser, _app, text| {
                    if let Some(text) = text {
                        envelope["diff"] = json!(text);
                    }
                    responder.ok(envelope);
                }),
            );
        }),
    );
}

fn is_ref(text: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match text.strip_prefix('f').and_then(|rest| rest.split_once('e')) {
        Some((frame, element)) => digits(frame) && digits(element),
        None => text.strip_prefix('e').is_some_and(digits),
    }
}

const REF_KEYS: &[&str] = &["ref", "focused", "target", "from", "to", "form"];

fn tidy(mut value: Value) -> Value {
    if let Some(map) = value.as_object_mut() {
        map.remove("point");
    }
    mark_refs(&mut value);
    value
}

fn mark_refs(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(mark_refs),
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                match item {
                    Value::String(text) if REF_KEYS.contains(&key.as_str()) && is_ref(text) => text.insert(0, '@'),
                    other => mark_refs(other),
                }
            }
        }
        _ => {}
    }
}

fn outcome_line(action: &str, result: &Value) -> Option<String> {
    let field = |key: &str| result.get(key).and_then(Value::as_str);
    let number = |key: &str| result.get(key).and_then(Value::as_i64);
    match action {
        "press" => field("focused").map(|focused| format!("focus {focused}")),
        "upload" => {
            let files: Vec<&str> = result.get("files")?.as_array()?.iter().filter_map(Value::as_str).collect();
            Some(format!("attached {} to {}", files.join(", "), field("ref").unwrap_or("the file chooser")))
        }
        "drag" if result.get("accepted") == Some(&json!(false)) => Some("the drop target did not accept the drop".into()),
        "scroll" => match (field("target"), number("steps")) {
            (Some(found), _) => Some(format!("found {found}")),
            (None, Some(steps)) => {
                let end = if result.get("reached") == Some(&json!(true)) { "reached the end" } else { "not reached yet, scroll again" };
                Some(format!("{end} after {steps} steps at y={}/{}", number("y")?, number("height")?))
            }
            _ => Some(format!("at y={}/{}", number("y")?, number("scroll_height")?)),
        },
        _ => None,
    }
}

pub fn envelope_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    let target = field("target");
    let mut head = format!("ok {}", field("action"));
    if !target.is_empty() {
        head.push(' ');
        head.push_str(&target);
    }
    head.push_str(&format!(" {} {}ms settle {}ms", field("input"), number("ms"), number("settleMs")));
    if value.get("woke").and_then(Value::as_bool) == Some(true) {
        head.push_str(" (woke)");
    }
    let mut lines = vec![head];
    if let Some(note) = value.get("result").and_then(|result| result.get("note")).and_then(Value::as_str) {
        lines.push(note.to_owned());
    }
    lines.extend(value.get("result").and_then(|result| outcome_line(&field("action"), result)));
    let nav = field("nav");
    if !nav.is_empty() {
        lines.push(format!("nav {}", short_url(&nav)));
    }
    if let Some(events) = value.get("events").and_then(Value::as_array) {
        lines.extend(events.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    let diff = field("diff");
    if !diff.is_empty() {
        lines.push(diff);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settle_values_parse() {
        assert_eq!(parse_settle(None).unwrap(), Settle::Auto);
        assert_eq!(parse_settle(Some("none")).unwrap(), Settle::None);
        assert_eq!(parse_settle(Some("network")).unwrap(), Settle::Network);
        assert_eq!(parse_settle(Some("250")).unwrap(), Settle::Ms(250));
        assert!(matches!(parse_settle(Some("soon")), Err(Failure::Usage(_))));
    }

    #[test]
    fn refs_in_results_can_be_used_as_they_are() {
        let result =
            json!({ "ref": "e4", "focused": "f2e7", "target": "exit", "point": { "x": 1 }, "closed": [{ "ref": "@e5" }, { "ref": "e6" }] });
        let expected = json!({ "ref": "@e4", "focused": "@f2e7", "target": "exit", "closed": [{ "ref": "@e5" }, { "ref": "@e6" }] });
        assert_eq!(tidy(result), expected);
    }

    #[test]
    fn outcomes_that_the_diff_cannot_show_are_printed() {
        let line = |action: &str, result: Value| outcome_line(action, &result).unwrap_or_default();
        assert_eq!(line("press", json!({ "focused": "@e3" })), "focus @e3");
        assert_eq!(line("upload", json!({ "ref": "@e2", "files": ["a.csv", "b.csv"] })), "attached a.csv, b.csv to @e2");
        assert_eq!(
            line("scroll", json!({ "steps": 3, "reached": true, "y": 900, "height": 1200 })),
            "reached the end after 3 steps at y=900/1200"
        );
        assert_eq!(line("scroll", json!({ "steps": 1, "reached": true, "target": "@e9" })), "found @e9");
        assert_eq!(line("drag", json!({ "accepted": false })), "the drop target did not accept the drop");
        assert_eq!(line("click", json!({ "ref": "@e1" })), "");
    }

    #[test]
    fn envelopes_print_like_the_docs() {
        let value = json!({
            "action": "click", "target": "@e6", "input": "native", "ms": 41, "settleMs": 180,
            "nav": "https://github.com/acme/app/compare", "events": ["download d3 started \"report.csv\""],
            "diff": "diff t3 full (navigated)\npage t3 s1 \"C\" github.com/acme/app/compare",
        });
        assert_eq!(
            envelope_text(&value),
            "ok click @e6 native 41ms settle 180ms\nnav github.com/acme/app/compare\ndownload d3 started \"report.csv\"\ndiff t3 full (navigated)\npage t3 s1 \"C\" github.com/acme/app/compare"
        );
    }
}
