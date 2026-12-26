use orbweave_core::{AgentAccess, Section, origin_host};
use orbweave_engine::{EvalArgs, Request};
use orbweave_platform::{App, Cookie, World};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{ACTION_TIMEOUT, NAV_TIMEOUT, agent_sees_space, collect, current_tab, space_access, spec, text, timeout, whole};
use super::{engine, tabs};
use crate::browser::Browser;
use crate::browser::tabs::OpenTab;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::env::dangerous::warned;
use crate::error::{CommandError, Failure};

pub const MODES: &[&str] = &["markdown", "text", "snapshot", "extract"];
const SESSION_WORDS: &[&str] =
    &["sess", "sid", "auth", "token", "login", "logged", "user", "remember", "jwt", "account", "identity", "csrf"];

pub fn commands() -> Vec<Command> {
    vec![session_info(), read(), tab_clone(), space_resolve()]
}

fn session_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
) -> CommandSpec {
    spec(id, cli, "agent-session", title, summary, when)
}

pub fn session_info() -> Command {
    let spec = CommandSpec {
        output: Shape::object(vec![
            Field::optional("agent", "Agent id", Shape::string()),
            Field::optional("tab", "Current tab", Shape::string()),
            Field::required("spaces", "Spaces with access levels", Shape::array(Shape::Any)),
            Field::required("platform", "Operating system", Shape::string()),
            Field::required("capabilities", "Capability flags", Shape::Any),
            Field::required("limits", "Limits", Shape::Any),
        ]),
        examples: &[Example { summary: "Who am I and what can I use", args: r#"{}"#, cli: "session info" }],
        ..session_spec(
            "session.info",
            &["session", "info"],
            "Session info",
            "Show the agent id, current tab, visible Spaces, platform, capabilities and limits",
            "Use first in a session to learn what is available",
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let browser = &*ctx.browser;
        let agent = ctx.caller.agent_id().map(str::to_owned);
        let tab = current_tab(browser, ctx.caller);
        let tabs_of = agent.as_deref().and_then(|agent| browser.agents.get(agent)).map(|session| session.tabs.clone()).unwrap_or_default();
        let spaces: Vec<Value> = browser
            .state
            .spaces
            .iter()
            .filter_map(|space| {
                let access = match ctx.caller.agent_id() {
                    Some(_) => space_access(browser, &space.id),
                    None => AgentAccess::Full,
                };
                let level = match access {
                    AgentAccess::Off => return None,
                    AgentAccess::ReadOnly => "read_only",
                    AgentAccess::Full => "full",
                };
                Some(json!({ "id": space.id, "name": space.name, "access": level, "userTabs": "read_by_clone", "ephemeral": space.ephemeral }))
            })
            .collect();
        let settings = &browser.settings;
        responder.ok(json!({
            "agent": agent,
            "tab": tab,
            "tabs": tabs_of,
            "spaces": spaces,
            "platform": std::env::consts::OS,
            "capabilities": {
                "backgroundTabs": true,
                "visibleTabs": settings.agents.background_tabs,
                "nativeInput": cfg!(target_os = "macos"),
                "pageWorldEval": settings.page.page_world_eval,
                "uploads": if settings.page.upload_roots.is_empty() { json!("any") } else { json!(settings.page.upload_roots) },
                "vault": settings.page.vault.len(),
                "confirmSensitive": settings.agents.confirm_sensitive,
                "window": browser.windows.main().is_some(),
            },
            "limits": { "parallelTabs": settings.page.max_parallel, "actionTimeoutMs": ACTION_TIMEOUT, "navigationTimeoutMs": NAV_TIMEOUT },
        }));
    })
    .with_text(|value| {
        let agent = value.get("agent").and_then(Value::as_str).unwrap_or("human");
        let tab = value.get("tab").and_then(Value::as_str).unwrap_or("-");
        let spaces: Vec<String> = value
            .get("spaces")
            .and_then(Value::as_array)
            .map(|list| list.iter().map(|space| format!("{} ({})", space["name"].as_str().unwrap_or_default(), space["id"].as_str().unwrap_or_default())).collect())
            .unwrap_or_default();
        format!(
            "agent {agent} tab {tab} on {}\nspaces: {}\nparallel tabs {}",
            value.get("platform").and_then(Value::as_str).unwrap_or_default(),
            spaces.join(", "),
            value.pointer("/limits/parallelTabs").and_then(Value::as_u64).unwrap_or(0)
        )
    })
}

pub fn wait_condition(wait: &str) -> Value {
    let looks_like_target = wait.starts_with('@')
        || ["role:", "label:", "text:", "placeholder:", "testid:", "css:"].iter().any(|prefix| wait.starts_with(prefix));
    if looks_like_target { json!({ "target": wait }) } else { json!({ "text": wait }) }
}

pub fn read() -> Command {
    let spec = CommandSpec {
        positionals: &["url"],
        params: vec![
            Field::required("url", "Page to read", Shape::string()),
            Field::optional("space", "Space whose sign-ins to use", Shape::string()),
            Field::optional("mode", "markdown, text, snapshot or extract", Shape::one_of(MODES)).with_default(json!("markdown")),
            Field::optional("schema", "JSON Schema for extract mode", Shape::Any),
            Field::optional("waitFor", "Text or target to wait for before reading", Shape::string()),
            Field::optional("maxChars", "Character cap", Shape::int_range(200, 200_000)).with_default(json!(8000)),
            Field::optional("keep", "Keep the tab open afterwards", Shape::Bool).with_default(json!(false)),
            Field::optional("timeout", "Milliseconds to wait for the page", Shape::int_range(1, 600_000)),
        ],
        output: Shape::object(vec![
            Field::required("url", "Final URL", Shape::string()),
            Field::required("title", "Title", Shape::string()),
            Field::required("content", "Content in the chosen mode", Shape::Any),
            Field::optional("tab", "Tab id when kept", Shape::string()),
        ]),
        permission: Permission::Navigate,
        effects: Effects { read_only: false, destructive: false, idempotent: true, open_world: true },
        examples: &[
            Example {
                summary: "Read a page as markdown",
                args: r#"{"url":"https://example.com/docs","maxChars":3000}"#,
                cli: "read https://example.com/docs --max-chars 3000",
            },
            Example {
                summary: "Read once a result shows",
                args: r#"{"url":"https://example.com/search?q=x","waitFor":"Results"}"#,
                cli: "read 'https://example.com/search?q=x' --wait-for Results",
            },
        ],
        ..session_spec(
            "read",
            &["read"],
            "Read URL",
            "Open a URL in a background tab, read it and close it in one call",
            "Use whenever you only need to read a page",
        )
    };
    Command::new(spec, read_handler).with_text(|value| {
        let title = value.get("title").and_then(Value::as_str).unwrap_or_default();
        let url = value.get("url").and_then(Value::as_str).unwrap_or_default();
        let content = match value.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(other) => serde_json::to_string_pretty(other).unwrap_or_default(),
            None => String::new(),
        };
        let kept = value.get("tab").and_then(Value::as_str).map(|tab| format!(" (kept as {tab})")).unwrap_or_default();
        format!("{title} {}{kept}\n{content}", super::common::short_url(url))
    })
}

fn read_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let mut open = json!({ "url": text(&args, "url").unwrap_or_default(), "background": true, "snapshot": false, "timeout": timeout(&args, NAV_TIMEOUT) });
    if let Some(space) = text(&args, "space") {
        open["space"] = json!(space);
    }
    let caller = ctx.caller.clone();
    let previous = ctx.caller.agent_id().and_then(|agent| ctx.browser.agents.get(agent)).and_then(|session| session.current_tab.clone());
    let dispatch_caller = caller.clone();
    let opened = collect(ctx.browser, move |browser, app, outcome| {
        let tab = match outcome {
            Ok(value) => value.get("tab").and_then(Value::as_str).unwrap_or_default().to_owned(),
            Err(failure) => return responder.send(Err(failure)),
        };
        let reading = Reading { caller, tab, args, previous, responder };
        match text(&reading.args, "waitFor").map(wait_condition) {
            Some(mut condition) => {
                condition["tab"] = json!(reading.tab);
                condition["timeout"] = json!(timeout(&reading.args, NAV_TIMEOUT));
                condition["quiet"] = json!(true);
                let wait_caller = reading.caller.clone();
                let waited = collect(browser, move |browser, app, outcome| match outcome {
                    Ok(_) => read_content(browser, app, reading),
                    Err(failure) => finish_read(browser, app, reading, Err(failure)),
                });
                crate::dispatch::dispatch(app, browser, wait_caller, "wait.for", condition, waited);
            }
            None => read_content(browser, app, reading),
        }
    });
    crate::dispatch::dispatch(ctx.app, ctx.browser, dispatch_caller, "tab.open", open, opened);
}

struct Reading {
    caller: Caller,
    tab: String,
    args: Value,
    previous: Option<String>,
    responder: Responder,
}

fn read_content(browser: &mut Browser, app: &mut App, reading: Reading) {
    let mode = text(&reading.args, "mode").unwrap_or("markdown").to_owned();
    let max = whole(&reading.args, "maxChars", 8000);
    let (id, mut args, key): (&str, Value, Option<&str>) = match mode.as_str() {
        "text" => ("text", json!({ "maxChars": max }), Some("text")),
        "snapshot" => ("snapshot", json!({}), Some("text")),
        "extract" => ("extract", json!({}), None),
        _ => ("markdown", json!({ "maxChars": max }), Some("markdown")),
    };
    args["tab"] = json!(reading.tab);
    if mode == "extract"
        && let Some(schema) = reading.args.get("schema")
    {
        args["schema"] = schema.clone();
    }
    let caller = reading.caller.clone();
    let got = collect(browser, move |browser, app, outcome| {
        let result = outcome.map(|value| match key {
            Some(key) => value.get(key).cloned().unwrap_or(Value::Null),
            None => value,
        });
        finish_read(browser, app, reading, result);
    });
    crate::dispatch::dispatch(app, browser, caller, id, args, got);
}

fn finish_read(browser: &mut Browser, app: &mut App, reading: Reading, content: Result<Value, Failure>) {
    let Reading { caller, tab, args, previous, responder } = reading;
    let mut value = json!({ "url": browser.tab_url(&tab), "title": browser.tab_title(&tab) });
    let content = match content {
        Ok(content) => content,
        Err(failure) => {
            close_and(browser, app, &caller, &tab, previous, Box::new(move |_, _| responder.send(Err(failure))));
            return;
        }
    };
    value["content"] = content;
    if args.get("keep").and_then(Value::as_bool) == Some(true) {
        value["tab"] = json!(tab);
        return responder.ok(value);
    }
    close_and(browser, app, &caller, &tab, previous, Box::new(move |_, _| responder.ok(value)));
}

fn close_and(browser: &mut Browser, app: &mut App, caller: &Caller, tab: &str, previous: Option<String>, then: super::common::Job) {
    let agent = caller.agent_id().map(str::to_owned);
    let closed = collect(browser, move |browser, app, _| {
        if let (Some(agent), Some(previous)) = (agent, previous)
            && browser.state.find_tab(&previous).is_some()
        {
            browser.agents.session(&agent).current_tab = Some(previous);
        }
        then(browser, app);
    });
    crate::dispatch::dispatch(app, browser, caller.clone(), "tab.close", json!({ "tab": tab }), closed);
}

pub fn tab_clone() -> Command {
    let spec = CommandSpec {
        positionals: &["tab"],
        params: vec![
            Field::required("tab", "Tab to copy, usually one the user has open", Shape::string()),
            Field::optional("sessionStorage", "Copy sessionStorage too", Shape::Bool).with_default(json!(false)),
            Field::optional("scroll", "Copy the scroll position", Shape::Bool).with_default(json!(true)),
            Field::optional("timeout", "Milliseconds to wait for the copy to load", Shape::int_range(1, 600_000)),
        ],
        output: Shape::object(vec![
            Field::required("tab", "New agent tab", Shape::string()),
            Field::required("url", "URL", Shape::string()),
            Field::optional("history", "Back and forward history was copied", Shape::Bool),
            Field::optional("sessionStorage", "Copied sessionStorage keys", Shape::integer()),
        ]),
        permission: Permission::Navigate,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Work on the user's tab without touching it",
            args: r#"{"tab":"t3","sessionStorage":true}"#,
            cli: "tab clone t3 --session-storage",
        }],
        ..session_spec(
            "tab.clone",
            &["tab", "clone"],
            "Clone tab",
            "Copy a tab's URL, history and optionally sessionStorage and scroll into a new agent tab",
            "Use to work on the page the user is looking at without touching their tab",
        )
    };
    Command::new(spec, clone_handler).with_text(|value| {
        let tab = value.get("tab").and_then(Value::as_str).unwrap_or_default();
        let url = value.get("url").and_then(Value::as_str).unwrap_or_default();
        format!("{tab} {}", super::common::short_url(url))
    })
}

const READ_SOURCE: &str = "const storage = []; try { for (let i = 0; i < sessionStorage.length; i++) { const key = sessionStorage.key(i); storage.push([key, sessionStorage.getItem(key)]); } } catch (error) {} return { storage, x: scrollX, y: scrollY };";

fn clone_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let source = text(&args, "tab").unwrap_or_default().to_owned();
    let Some((space, entry)) = ctx.browser.state.find_tab(&source) else {
        return responder.fail(CommandError::not_found(format!("no tab {source}")).with_hint("tabs_list"));
    };
    let space = space.id.clone();
    let url = entry.url.clone();
    let saved_scroll = entry.scroll_y;
    let copy_storage = args.get("sessionStorage").and_then(Value::as_bool).unwrap_or(false);
    let copy_scroll = args.get("scroll").and_then(Value::as_bool).unwrap_or(true);
    let limit = timeout(&args, NAV_TIMEOUT);
    let owner = ctx.caller.agent_id().map(str::to_owned);
    let source_live = ctx.browser.tabs.webview(&source).is_some();
    let history =
        ctx.browser.tabs.webview(&source).filter(|_| !warned(ctx.browser, &source)).and_then(|webview| ctx.app.session_state(webview));
    let open = move |browser: &mut Browser, app: &mut App, extras: Value, responder: Responder| {
        let request =
            OpenTab { url: url.clone(), space: Some(space), background: true, owner: owner.clone(), section: Some(Section::Today) };
        let tab = match browser.open_tab(app, request) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        match &owner {
            Some(agent) => browser.agents.adopt_tab(agent, &tab),
            None => browser.page.human_tab = Some(tab.clone()),
        }
        super::inherit_secrets(browser, &source, &tab);
        browser.events.emit("tab.opened", json!({ "tab": tab, "owner": owner, "clonedFrom": source }));
        let restored = match (&history, browser.tabs.webview(&tab)) {
            (Some(state), Some(webview)) => app.restore_session_state(webview, state),
            _ => false,
        };
        let id = tab.clone();
        tabs::wait_loaded(
            browser,
            app,
            &tab,
            limit,
            Box::new(move |browser, app, loaded| {
                if let Err(error) = loaded {
                    return responder.fail(error);
                }
                apply_extras(browser, app, id, restored, extras, copy_scroll.then_some(saved_scroll), responder);
            }),
        );
    };
    if !(copy_storage || copy_scroll) || !source_live {
        return open(ctx.browser, ctx.app, json!({}), responder);
    }
    let body = orbweave_engine::call_body(&Request::Eval(EvalArgs { body: READ_SOURCE.into(), args: Value::Null }));
    let source_tab = text(&args, "tab").unwrap_or_default().to_owned();
    engine::call_eval(
        ctx.browser,
        ctx.app,
        &source_tab,
        World::Agent,
        body,
        Box::new(move |browser, app, result| {
            let mut extras = result.ok().and_then(|value| value.get("value").cloned()).unwrap_or(json!({}));
            if !copy_storage {
                extras["storage"] = json!([]);
            }
            open(browser, app, extras, responder);
        }),
    );
}

fn apply_extras(
    browser: &mut Browser,
    app: &mut App,
    tab: String,
    restored: bool,
    extras: Value,
    saved_scroll: Option<f64>,
    responder: Responder,
) {
    let storage = extras.get("storage").and_then(Value::as_array).cloned().unwrap_or_default();
    let y = extras.get("y").and_then(Value::as_f64).or(saved_scroll).unwrap_or(0.0);
    let x = extras.get("x").and_then(Value::as_f64).unwrap_or(0.0);
    let write = format!(
        "const items = {}; for (const [key, value] of items) {{ try {{ sessionStorage.setItem(key, value); }} catch (error) {{}} }} if ({}) scrollTo({x}, {y}); return {{ url: location.href }};",
        orbweave_engine::js_literal(&json!(storage)),
        saved_scroll.is_some()
    );
    let body = orbweave_engine::call_body(&Request::Eval(EvalArgs { body: write, args: Value::Null }));
    let count = storage.len();
    let id = tab.clone();
    engine::call_eval(
        browser,
        app,
        &tab,
        World::Agent,
        body,
        Box::new(move |browser, _app, _| {
            responder.ok(json!({ "tab": id, "url": browser.tab_url(&id), "history": restored, "sessionStorage": count }));
        }),
    );
}

pub fn cookie_score(cookies: &[Cookie], host: &str) -> (u64, usize) {
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    let mut score = 0;
    let mut matched = 0;
    let now = orbweave_sys::now_secs() as f64;
    for cookie in cookies {
        let domain = cookie.domain.trim_start_matches('.').to_ascii_lowercase();
        let applies =
            !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")) || domain.ends_with(&format!(".{host}")));
        if !applies || cookie.expires.is_some_and(|expires| expires < now) {
            continue;
        }
        matched += 1;
        let name = cookie.name.to_ascii_lowercase();
        score += if SESSION_WORDS.iter().any(|word| name.contains(word)) { 5 } else { 1 };
        if cookie.http_only && cookie.secure {
            score += 1;
        }
    }
    (score, matched)
}

pub fn space_resolve() -> Command {
    let spec = CommandSpec {
        positionals: &["url"],
        params: vec![Field::required("url", "Site to check", Shape::string())],
        output: Shape::object(vec![Field::required(
            "spaces",
            "Spaces ranked by how likely the user is signed in",
            Shape::array(Shape::Any),
        )]),
        examples: &[Example {
            summary: "Which Space is signed in to GitHub",
            args: r#"{"url":"https://github.com"}"#,
            cli: "space resolve https://github.com",
        }],
        ..session_spec(
            "space.resolve",
            &["space", "resolve"],
            "Resolve Space",
            "Rank Spaces by how likely the user is signed in to a site",
            "Use before tab_open to pick the Space with the right account",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let host = origin_host(text(&args, "url").unwrap_or_default()).to_owned();
        let spaces: Vec<(String, String)> = ctx
            .browser
            .state
            .spaces
            .iter()
            .filter(|space| agent_sees_space(ctx.browser, ctx.caller, &space.id))
            .map(|space| (space.id.clone(), space.name.clone()))
            .collect();
        score_spaces(ctx.browser, ctx.app, host, spaces, Vec::new(), responder);
    })
    .with_text(|value| {
        let lines: Vec<String> = value
            .get("spaces")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|space| {
                        let likely = if space["signedIn"].as_bool() == Some(true) { " signed in" } else { "" };
                        format!(
                            "{} {} score {}{likely}",
                            space["id"].as_str().unwrap_or_default(),
                            space["name"].as_str().unwrap_or_default(),
                            space["score"]
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        lines.join("\n")
    })
}

fn score_spaces(
    browser: &mut Browser,
    app: &mut App,
    host: String,
    mut pending: Vec<(String, String)>,
    mut scored: Vec<Value>,
    responder: Responder,
) {
    if pending.is_empty() {
        scored.sort_by(|a, b| b["score"].as_u64().cmp(&a["score"].as_u64()));
        return responder.ok(json!({ "spaces": scored }));
    }
    let (id, name) = pending.remove(0);
    let open_tabs =
        browser.state.all_tabs().iter().filter(|(space, tab)| space.id == id && orbweave_core::origin_matches(&host, &tab.url)).count()
            as u64;
    let Some(store) = browser.space_store(&id) else {
        scored.push(json!({ "id": id, "name": name, "score": open_tabs * 2, "cookies": 0, "signedIn": false }));
        return score_spaces(browser, app, host, pending, scored, responder);
    };
    app.cookies(
        store,
        Box::new(move |app, cookies| {
            let (score, matched) = cookies.map(|cookies| cookie_score(&cookies, &host)).unwrap_or((0, 0));
            let total = score + open_tabs * 2;
            scored.push(json!({ "id": id, "name": name, "score": total, "cookies": matched, "signedIn": score >= 5 }));
            crate::browser::with(app, move |browser, app| score_spaces(browser, app, host, pending, scored, responder));
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str) -> Cookie {
        Cookie {
            name: name.into(),
            value: "secret".into(),
            domain: domain.into(),
            path: "/".into(),
            expires: None,
            secure: true,
            http_only: true,
            same_site: None,
        }
    }

    #[test]
    fn session_cookies_score_higher() {
        let cookies = vec![cookie("user_session", ".github.com"), cookie("_ga", "github.com"), cookie("sid", "other.test")];
        let (score, matched) = cookie_score(&cookies, "www.github.com");
        assert_eq!(matched, 2);
        assert_eq!(score, 6 + 2);
        assert_eq!(cookie_score(&cookies, "gitlab.com"), (0, 0));
    }

    #[test]
    fn wait_for_values_pick_text_or_target() {
        assert_eq!(wait_condition("Results"), json!({ "text": "Results" }));
        assert_eq!(wait_condition("css:.done"), json!({ "target": "css:.done" }));
        assert_eq!(wait_condition("@e4"), json!({ "target": "@e4" }));
    }
}
