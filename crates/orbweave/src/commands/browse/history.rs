use orbweave_core::history::{Hit, Query};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{int, readable_spaces, since_ms, spec, strings, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub fn record(browser: &mut Browser, tab: &str) {
    if !browser.settings.privacy.record_history {
        return;
    }
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return;
    };
    if space.ephemeral || entry.owner.is_some() || entry.background {
        return;
    }
    let (space, url, title) = (space.id.clone(), entry.url.clone(), entry.title.clone());
    if let Some(history) = browser.browse.history.as_mut() {
        let _ = history.record(orbweave_core::history::Visit { url, title, space, at_ms: orbweave_sys::now_ms() });
    }
}

pub fn hit_json(hit: &Hit) -> Value {
    json!({ "url": hit.url, "title": hit.title, "space": hit.space, "last_ms": hit.last_ms, "visits": hit.visits })
}

pub fn search_hits(browser: &Browser, text: &str, spaces: Vec<String>, since: Option<i64>, limit: usize) -> Vec<Hit> {
    let Some(history) = browser.browse.history.as_ref() else {
        return Vec::new();
    };
    history.search(&Query { text, spaces: Some(&spaces), since_ms: since, limit }, orbweave_sys::now_ms())
}

pub fn commands() -> Vec<Command> {
    vec![search(), show(), clear(), library()]
}

fn search() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["query"],
        params: vec![
            Field::optional("query", "Words that must all appear in the title or URL", Shape::string()).with_default(json!("")),
            Field::optional("since", "Only visits within this span, such as 30m, 12h or 7d", Shape::string()),
            Field::optional("limit", "Most pages to return", Shape::int_range(1, 500)).with_default(json!(20)),
            Field::optional("offset", "Skip this many pages, to read further down the list", Shape::integer()).with_default(json!(0)),
            Field::optional(
                "order",
                "best ranks by match, frequency and recency; recent puts the last visit first",
                Shape::one_of(&["best", "recent"]),
            )
            .with_default(json!("best")),
            Field::optional("space", "Only this Space; defaults to every Space you can read", Shape::string()),
        ],
        output: Shape::object(vec![Field::required(
            "entries",
            "Matching pages, best first",
            Shape::array(Shape::object(vec![
                Field::required("url", "Page URL", Shape::string()),
                Field::required("title", "Last title seen", Shape::string()),
                Field::required("space", "Space id of the visits", Shape::string()),
                Field::required("last_ms", "Last visit time", Shape::integer()),
                Field::required("visits", "How many visits", Shape::integer()),
            ])),
        )]),
        examples: &[
            ex!("Search history", r#"{"query":"invoice"}"#, "history search invoice"),
            ex!("Pages from the last day", r#"{"since":"1d","limit":50}"#, "history search --since 1d --limit 50"),
        ],
        ..spec(
            "history.search",
            &["history", "search"],
            "library",
            "Search history",
            "Find pages visited before by words in their title or URL, ranked by match, frequency and recency",
            "Use to get back to a page you or the user visited; open a result with tab_open",
            Permission::Read,
        )
    };
    Command::new(spec, run_search).with_text(|value| {
        value
            .get("entries")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| {
                        let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
                        format!("{:?} {}", field("title"), field("url"))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    })
}

fn run_search(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let since = match since_ms(&args, orbweave_sys::now_ms()) {
        Ok(since) => since,
        Err(error) => return responder.fail(error),
    };
    let spaces = match text(&args, "space") {
        Some(name) => match ctx.browser.resolve_space(Some(name)) {
            Ok(space) => vec![space],
            Err(error) => return responder.fail(error),
        },
        None => readable_spaces(ctx.browser, ctx.caller),
    };
    if spaces.is_empty() {
        return responder.ok(json!({ "entries": [] }));
    }
    let limit = int(&args, "limit").unwrap_or(20).clamp(1, 500) as usize;
    let offset = int(&args, "offset").unwrap_or(0).max(0) as usize;
    let recent = text(&args, "order") == Some("recent");
    let wanted = if recent { usize::MAX } else { offset.saturating_add(limit) };
    let mut hits = search_hits(ctx.browser, text(&args, "query").unwrap_or_default(), spaces, since, wanted);
    if recent {
        hits.sort_by(|a, b| b.last_ms.cmp(&a.last_ms).then_with(|| a.url.cmp(&b.url)));
    }
    responder.ok(json!({ "entries": hits.iter().skip(offset).take(limit).map(hit_json).collect::<Vec<_>>() }));
}

fn show() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: super::util::tab_shape(),
        examples: &[ex!("Show history", "{}", "history show")],
        ..spec(
            "history.show",
            &["history", "show"],
            "library",
            "Show history",
            "Open the history page in a tab",
            "Use when the user wants to browse or search their history by hand",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| super::window::show_page(ctx, responder, "library", Some("history")))
        .with_text(super::util::tab_text)
}

fn library() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: super::util::tab_shape(),
        examples: &[ex!("Show the library", "{}", "library show")],
        ..spec(
            "library.show",
            &["library", "show"],
            "library",
            "Show library",
            "Open the library page with history, downloads, the reading list and the archive",
            "Use when the user wants one place for history, downloads, saved pages and archived tabs",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| super::window::show_page(ctx, responder, "library", None)).with_text(super::util::tab_text)
}

fn clear() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![
            Field::optional("since", "Only visits within this span, such as 1h; leave out to clear everything", Shape::string()),
            Field::optional("url", "Only visits to these URLs", Shape::array(Shape::string())),
            Field::optional("space", "Only this Space; defaults to every Space", Shape::string()),
        ],
        output: Shape::object(vec![Field::required("removed", "How many visits were removed", Shape::integer())]),
        examples: &[
            ex!("Clear the last hour", r#"{"since":"1h"}"#, "history clear --since 1h"),
            ex!("Forget one page", r#"{"url":["https://example.com/"]}"#, "history clear --url https://example.com/"),
        ],
        ..spec(
            "history.clear",
            &["history", "clear"],
            "library",
            "Clear history",
            "Remove visits from history, everything or only a time span, Space or page",
            "Use when the user asks to forget some or all of their browsing",
            Permission::Sensitive,
        )
    };
    Command::new(spec, run_clear).with_text(|value| format!("removed {} visits", value.get("removed").unwrap_or(&Value::Null)))
}

fn run_clear(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let since = match since_ms(&args, orbweave_sys::now_ms()) {
        Ok(since) => since,
        Err(error) => return responder.fail(error),
    };
    let spaces = match text(&args, "space") {
        Some(name) => match ctx.browser.resolve_space(Some(name)) {
            Ok(space) => vec![space],
            Err(error) => return responder.fail(error),
        },
        None if ctx.caller.is_agent() => {
            let spaces = super::util::writable_spaces(ctx.browser, ctx.caller);
            if spaces.is_empty() {
                return responder.ok(json!({ "removed": 0 }));
            }
            spaces
        }
        None => Vec::new(),
    };
    let urls = strings(&args, "url");
    let Some(history) = ctx.browser.browse.history.as_mut() else {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "history is not open yet"));
    };
    let spaces = (!spaces.is_empty()).then_some(spaces);
    let result = if urls.is_empty() {
        history.clear(spaces.as_deref(), since, None)
    } else {
        urls.iter().try_fold(0, |total, url| history.clear(spaces.as_deref(), since, Some(url)).map(|removed| total + removed))
    };
    match result {
        Ok(removed) => {
            for space in spaces.unwrap_or_else(|| ctx.browser.state.spaces.iter().map(|space| space.id.clone()).collect()) {
                super::translate::clear(ctx.browser, &space);
            }
            ctx.browser.windows.mark_dirty();
            responder.ok(json!({ "removed": removed }));
        }
        Err(error) => responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cannot rewrite history: {error}"))),
    }
}
