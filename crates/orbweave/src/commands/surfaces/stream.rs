use std::time::Duration;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use super::{compact, int, strings, text};
use crate::browser::Browser;
use crate::browser::events::{BrowserEvent, EventFilter};
use crate::command::{Caller, Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const WAIT_LIMIT_MS: i64 = 120_000;

fn filter_params() -> Vec<Field> {
    vec![
        Field::optional("since", "Return events after this cursor, such as c41", Shape::string()),
        Field::optional(
            "types",
            "Event types to keep, such as load or tab_created; repeat the flag or pass a comma list",
            Shape::array(Shape::string()),
        ),
        Field::optional("tabs", "Tab ids to keep; repeat the flag", Shape::array(Shape::string())),
    ]
}

fn events_shape(extra: Vec<Field>) -> Shape {
    let mut fields = vec![
        Field::required(
            "events",
            "Events, oldest first",
            Shape::array(Shape::object(vec![
                Field::required("cursor", "Cursor of this event", Shape::string()),
                Field::required("kind", "Event type", Shape::string()),
                Field::required("at_ms", "When it happened", Shape::integer()),
                Field::required("data", "Event details such as tab and url", Shape::Any),
            ])),
        ),
        Field::required("cursor", "Pass back as cursor to get only newer events", Shape::string()),
    ];
    fields.extend(extra);
    Shape::object(fields)
}

pub fn filter_for(browser: &Browser, caller: &Caller, types: Vec<String>, tabs: Vec<String>) -> EventFilter {
    EventFilter {
        types,
        tabs,
        include_hidden: !caller.is_agent(),
        agent: caller.agent_id().map(str::to_owned),
        hidden_tabs: super::hidden_tabs(browser),
    }
}

pub fn listed(args: &Value, key: &str) -> Vec<String> {
    strings(args, key).iter().flat_map(|item| item.split(',')).map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect()
}

fn filter_of(ctx: &Ctx<'_>, args: &Value) -> EventFilter {
    filter_for(ctx.browser, ctx.caller, listed(args, "types"), listed(args, "tabs"))
}

pub fn event_json(event: &BrowserEvent) -> Value {
    let mut shown = json!({ "cursor": event.cursor, "kind": event.kind, "at_ms": event.at_ms, "data": compact(event.data.clone()) });
    crate::commands::page::secrecy::hide(&mut shown);
    shown
}

fn event_lines(value: &Value) -> String {
    let lines: Vec<String> = value["events"]
        .as_array()
        .map(|events| {
            events
                .iter()
                .map(|event| {
                    let data = &event["data"];
                    let tab = data["tab"].as_str().map(|tab| format!(" {tab}")).unwrap_or_default();
                    let url = data["url"].as_str().map(|url| format!(" {url}")).unwrap_or_default();
                    format!("{} {}{tab}{url}", event["cursor"].as_str().unwrap_or_default(), event["kind"].as_str().unwrap_or_default())
                })
                .collect()
        })
        .unwrap_or_default();
    if lines.is_empty() { format!("no events; cursor {}", value["cursor"].as_str().unwrap_or_default()) } else { lines.join("\n") }
}

pub fn events_read() -> Command {
    let mut params = filter_params();
    params.push(Field::optional("limit", "Most events to return", Shape::int_range(1, 1000)).with_default(json!(100)));
    let spec = CommandSpec {
        id: "events.read",
        title: "Read events",
        summary: "Read recent browser events such as navigations, loads, new tabs and approvals",
        when_to_use: "Use to catch up on what happened since your last cursor without waiting",
        group: "events",
        cli: &["events", "read"],
        positionals: &[],
        params,
        output: events_shape(Vec::new()),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example {
            summary: "Read load events after c10",
            args: r#"{"since":"c10","types":["load"]}"#,
            cli: "events read --since c10 --types load",
        }],
    };
    Command::new(spec, read).with_text(event_lines)
}

fn read(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let limit = int(&args, "limit").unwrap_or(100).max(1) as usize;
    let filter = filter_of(ctx, &args);
    let (events, cursor) = ctx.browser.events.read(text(&args, "since"), &filter, limit);
    responder.ok(json!({ "events": events.iter().map(event_json).collect::<Vec<_>>(), "cursor": cursor }));
}

pub fn events_wait() -> Command {
    let mut params = filter_params();
    params.push(
        Field::optional("timeout", "Milliseconds to wait, at most 120000", Shape::int_range(0, WAIT_LIMIT_MS)).with_default(json!(30_000)),
    );
    let spec = CommandSpec {
        id: "events.wait",
        title: "Wait for events",
        summary: "Wait until a matching browser event happens and return it",
        when_to_use: "Use instead of polling: wait for a page load, a new tab, a download or an approval answer",
        group: "events",
        cli: &["events", "wait"],
        positionals: &[],
        params,
        output: events_shape(vec![Field::required("timed_out", "Nothing matched before the timeout", Shape::Bool)]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example {
            summary: "Wait for the next load in tab t3",
            args: r#"{"types":["load"],"tabs":["t3"]}"#,
            cli: "events wait --types load --tabs t3",
        }],
    };
    Command::new(spec, wait).with_text(event_lines)
}

fn wait(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let cursor = text(&args, "since").map(str::to_owned).unwrap_or_else(|| ctx.browser.events.cursor());
    let deliver = Box::new(move |found: Option<(Vec<BrowserEvent>, String)>| {
        let Some((events, cursor)) = found else {
            return responder.fail(stopped());
        };
        let timed_out = events.is_empty();
        responder.ok(json!({ "events": events.iter().map(event_json).collect::<Vec<_>>(), "cursor": cursor, "timed_out": timed_out }));
    });
    let filter = filter_of(ctx, &args);
    let agent = ctx.caller.agent_id().map(str::to_owned);
    let Some(id) = ctx.browser.events.wait(Some(&cursor), filter, agent, deliver) else {
        return;
    };
    let timeout = int(&args, "timeout").unwrap_or(30_000).clamp(0, WAIT_LIMIT_MS) as u64;
    ctx.browser.timers.after(
        Duration::from_millis(timeout),
        Box::new(move |browser: &mut Browser, _app: &mut App| {
            if let Some(deliver) = browser.events.take_waiter(id) {
                let cursor = browser.events.cursor();
                deliver(Some((Vec::new(), cursor)));
            }
        }),
    );
}

fn stopped() -> CommandError {
    CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop and tell the user")
}

pub fn commands() -> Vec<Command> {
    vec![events_read(), events_wait()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_lines_name_the_tab_and_url() {
        let value = json!({
            "events": [{ "cursor": "c4", "kind": "load", "at_ms": 0, "data": { "tab": "t2", "url": "https://a.test/" } }],
            "cursor": "c4",
        });
        assert_eq!(event_lines(&value), "c4 load t2 https://a.test/");
        assert_eq!(event_lines(&json!({ "events": [], "cursor": "c9" })), "no events; cursor c9");
    }

    #[test]
    fn filters_take_repeated_values_or_comma_lists() {
        let args = json!({ "types": ["load,navigation", " tab_created "], "tabs": [] });
        assert_eq!(listed(&args, "types"), vec!["load", "navigation", "tab_created"]);
        assert!(listed(&args, "tabs").is_empty());
    }

    #[test]
    fn event_json_drops_empty_fields() {
        let event =
            BrowserEvent { cursor: "c1".into(), kind: "load".into(), at_ms: 5, data: json!({ "tab": "t1", "error": null }), hidden: false };
        assert_eq!(event_json(&event), json!({ "cursor": "c1", "kind": "load", "at_ms": 5, "data": { "tab": "t1" } }));
    }
}
