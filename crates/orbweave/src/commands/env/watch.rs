use std::time::Duration;

use orbweave_core::Section;
use orbweave_platform::{App, World};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::netlog::Filter;
use super::spec;
use super::util::{self, text};
use crate::browser::Browser;
use crate::browser::tabs::{OpenTab, chrome_page};
use crate::command::{Agent, Caller, Command, Ctx, Responder};
use crate::commands::page::scripts::{self, Script};
use crate::commands::page::secrecy;
use crate::commands::surfaces::policy;
use crate::error::{CommandError, ErrorCode, Failure};

pub const CONDITIONS: &[&str] = &["changed", "appears", "disappears", "matches", "number_below", "number_above"];
pub const MODES: &[&str] = &["poll", "live"];
pub const NOTIFY: &[&str] = &["event", "os", "webhook", "command"];
const LIVE_EVERY_MS: u64 = 1000;
const MIN_POLL_MS: u64 = 5000;
const HISTORY: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Watcher {
    pub id: String,
    pub name: Option<String>,
    pub url: Option<String>,
    pub tab: Option<String>,
    pub space: Option<String>,
    pub owner: Option<String>,
    pub what: Value,
    pub condition: String,
    pub value: Option<String>,
    pub mode: String,
    pub every_ms: u64,
    pub notify: Vec<String>,
    pub webhook: Option<String>,
    pub command: Option<String>,
    pub expires_ms: Option<i64>,
    pub created_ms: i64,
    pub last_check_ms: Option<i64>,
    pub last_value: Option<String>,
    pub last_present: Option<bool>,
    pub last_error: Option<String>,
    pub fired: u64,
    pub history: Vec<Value>,
    pub net_since: u64,
    pub site: Option<String>,
}

#[derive(Debug, Default)]
pub struct Watchers {
    pub items: Vec<Watcher>,
    pub next: u64,
    pub running: Vec<String>,
    pub loaded: bool,
}

const FILE: &str = "watchers.json";

fn save(browser: &Browser) {
    let document = json!({ "next": browser.env.watchers.next, "watchers": browser.env.watchers.items });
    browser.persist.save_later("the watchers", move |store| store.save(FILE, &document));
}

pub fn on_start(browser: &mut Browser, _app: &mut App) {
    if browser.env.watchers.loaded {
        return;
    }
    browser.env.watchers.loaded = true;
    let loaded = browser.persist.store().load::<Value>(FILE, |document| Vec::<Watcher>::deserialize(&document["watchers"]).is_ok());
    if let Some(trouble) = loaded.trouble("watched pages") {
        browser.persist.report(trouble);
    }
    let document = loaded.into_inner();
    browser.env.watchers.next = document["next"].as_u64().unwrap_or(0);
    browser.env.watchers.items = serde_json::from_value(document["watchers"].clone()).unwrap_or_default();
    let ids: Vec<(String, u64)> = browser.env.watchers.items.iter().map(|watcher| (watcher.id.clone(), interval(watcher))).collect();
    for (index, (id, every)) in ids.into_iter().enumerate() {
        schedule(browser, id, Duration::from_millis(every.min(2000 + 500 * index as u64)));
    }
}

fn interval(watcher: &Watcher) -> u64 {
    if watcher.mode == "live" { LIVE_EVERY_MS } else { watcher.every_ms.max(MIN_POLL_MS) }
}

fn schedule(browser: &mut Browser, id: String, delay: Duration) {
    browser.timers.after(delay, Box::new(move |browser: &mut Browser, app: &mut App| check(browser, app, id)));
}

pub fn first_number(text: &str) -> Option<f64> {
    let mut start = None;
    let chars: Vec<char> = text.chars().collect();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_digit() {
            let mut from = index;
            if from > 0 && chars[from - 1] == '-' {
                from -= 1;
            }
            start = Some(from);
            break;
        }
    }
    let start = start?;
    let mut number = String::new();
    for ch in &chars[start..] {
        if ch.is_ascii_digit() || *ch == '.' || (*ch == '-' && number.is_empty()) {
            number.push(*ch);
        } else if *ch == ',' {
            continue;
        } else {
            break;
        }
    }
    number.trim_end_matches('.').parse().ok()
}

pub fn fires(watcher: &Watcher, present: bool, value: Option<&str>) -> bool {
    let previous = watcher.last_value.as_deref();
    let threshold = watcher.value.as_deref().and_then(first_number);
    match watcher.condition.as_str() {
        "appears" => present && watcher.last_present != Some(true),
        "disappears" => !present && watcher.last_present != Some(false),
        "matches" => {
            let pattern = watcher.value.as_deref().unwrap_or_default();
            let now = value.is_some_and(|value| util::matches_text(pattern, value));
            let before = previous.is_some_and(|value| util::matches_text(pattern, value));
            now && !before
        }
        "number_below" | "number_above" => {
            let (Some(threshold), Some(current)) = (threshold, value.and_then(first_number)) else {
                return false;
            };
            let crossed = |number: f64| if watcher.condition == "number_below" { number < threshold } else { number > threshold };
            crossed(current) && !previous.and_then(first_number).is_some_and(crossed)
        }
        _ => watcher.last_check_ms.is_some() && value != previous,
    }
}

pub fn commands() -> Vec<Command> {
    vec![watch_create(), watch_list(), watch_delete()]
}

fn watcher_shape() -> Shape {
    Shape::object(vec![
        Field::required("id", "Watcher id such as w2", Shape::string()),
        Field::optional("name", "Label", Shape::string()),
        Field::optional("url", "Page it opens on each check", Shape::string()),
        Field::optional("tab", "Tab it watches", Shape::string()),
        Field::required("what", "What it reads", Shape::Any),
        Field::required("condition", "When it fires", Shape::string()),
        Field::required("mode", "poll or live", Shape::string()),
        Field::required("everyMs", "Milliseconds between checks", Shape::integer()),
        Field::optional("lastCheck", "Time of the last check", Shape::string()),
        Field::optional("lastValue", "Value seen at the last check", Shape::string()),
        Field::optional("lastError", "Why the last check failed", Shape::string()),
        Field::required("fired", "Times it fired", Shape::integer()),
        Field::required("notify", "Where it reports", Shape::array(Shape::string())),
        Field::optional("expires", "When it stops", Shape::string()),
    ])
}

fn watch_create() -> Command {
    let spec = spec(
        "watch.create",
        "Create a watcher",
        "Watch a page or tab for text, an element, a number or a request and get notified",
        "Use to wait for a deploy, a price drop or a status change without polling yourself",
        "watchers",
        &["watch", "create"],
        &["url"],
        vec![
            Field::optional("url", "Page to check; poll watchers open it in a background tab", Shape::formatted("uri")),
            Field::optional("tab", "Watch an open tab instead of a URL", Shape::string()),
            Field::optional("target", "Element target such as role:status or css:.price", Shape::string()),
            Field::optional("text", "Text to look for on the page", Shape::string()),
            Field::optional("selector", "CSS selector whose text to read", Shape::string()),
            Field::optional(
                "region",
                "Viewport region whose text to read",
                Shape::object(vec![
                    Field::required("x", "Left in CSS pixels", Shape::number()),
                    Field::required("y", "Top in CSS pixels", Shape::number()),
                    Field::required("width", "Width in CSS pixels", Shape::number()),
                    Field::required("height", "Height in CSS pixels", Shape::number()),
                ]),
            ),
            Field::optional("js", "Expression whose value to read; needs approval where evaluate does", Shape::string()),
            Field::optional("request", "URL pattern of a request the page makes", Shape::string()),
            Field::optional("condition", "changed, appears, disappears, matches, number_below or number_above", Shape::one_of(CONDITIONS))
                .with_default(json!("changed")),
            Field::optional("value", "Pattern for matches, or the threshold for number conditions", Shape::string()),
            Field::optional("mode", "poll opens the page on schedule, live keeps watching an open tab", Shape::one_of(MODES))
                .with_default(json!("poll")),
            Field::optional("every", "Time between polls such as 30s, 5m or 1h", Shape::string()).with_default(json!("5m")),
            Field::optional("space", "Space whose logins the watcher uses", Shape::string()),
            Field::optional("notify", "event, os, webhook or command", Shape::array(Shape::one_of(NOTIFY))),
            Field::optional("webhook", "URL that receives a POST when it fires", Shape::formatted("uri")),
            Field::optional("command", "Name of a command the person configured under env.watch_commands", Shape::string()),
            Field::optional("expires", "Stop after this long, such as 2h or 7d", Shape::string()),
            Field::optional("name", "Label", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("watcher", "Watcher id", Shape::string()),
            Field::required("everyMs", "Milliseconds between checks", Shape::integer()),
        ]),
        Permission::Manage,
        Effects { open_world: true, ..Effects::WRITE },
        &[
            Example {
                summary: "Tell me when a deploy page says Deployed",
                args: r#"{"url":"https://example.com/deploys","text":"Deployed","condition":"appears"}"#,
                cli: "watch create https://example.com/deploys --text Deployed --condition appears",
            },
            Example {
                summary: "Check a price every hour",
                args: r#"{"url":"https://example.com/item","selector":".price","every":"1h"}"#,
                cli: "watch create https://example.com/item --selector .price --every 1h",
            },
        ],
    );
    Command::new(spec, create_handler).with_text(|value| {
        format!("{} checks every {}", value["watcher"].as_str().unwrap_or_default(), util::clock(value["everyMs"].as_u64().unwrap_or(0)))
    })
}

fn what_of(args: &Value) -> Result<Value, CommandError> {
    let mut what = serde_json::Map::new();
    for key in ["target", "text", "selector", "region", "js", "request"] {
        if let Some(value) = args.get(key).filter(|value| !value.is_null()) {
            what.insert(key.into(), value.clone());
        }
    }
    match what.len() {
        1 => Ok(Value::Object(what)),
        0 => Err(CommandError::new(ErrorCode::NotActionable, "say what to watch")
            .with_hint("pass one of --text, --target, --selector, --region, --js or --request")),
        _ => Err(CommandError::new(ErrorCode::Ambiguous, "watch one thing at a time")
            .with_hint("pass only one of --text, --target, --selector, --region, --js or --request")),
    }
}

fn create_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let what = match what_of(&args) {
        Ok(what) => what,
        Err(error) => return responder.fail(error),
    };
    let url = text(&args, "url").map(str::to_owned);
    let tab = text(&args, "tab").map(str::to_owned);
    if url.is_none() && tab.is_none() {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "say which page to watch").with_hint("pass a URL or --tab"));
    }
    if let Some(refusal) = url.as_deref().and_then(built_in) {
        return responder.fail(refusal);
    }
    if let Some(tab) = &tab
        && ctx.browser.state.find_tab(tab).is_none()
    {
        return responder.fail(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
    }
    let mode = text(&args, "mode").unwrap_or("poll").to_owned();
    if mode == "live" && tab.is_none() {
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, "live watchers watch an open tab").with_hint("pass --tab, or use --mode poll"),
        );
    }
    let every = text(&args, "every").unwrap_or("5m");
    let Some(every_ms) = util::parse_duration(every) else {
        return responder.fail(CommandError::not_found(format!("{every:?} is not a duration")).with_hint("use 30s, 5m, 1h or 1d"));
    };
    let expires_ms = match text(&args, "expires") {
        Some(raw) => match util::parse_duration(raw) {
            Some(ms) => Some(orbweave_sys::now_ms() + ms as i64),
            None => return responder.fail(CommandError::not_found(format!("{raw:?} is not a duration")).with_hint("use 2h or 7d")),
        },
        None => None,
    };
    let mut notify = util::strings(&args, "notify");
    if notify.is_empty() {
        notify.push("event".into());
    }
    let webhook = text(&args, "webhook").map(str::to_owned);
    if notify.iter().any(|kind| kind == "webhook") && webhook.is_none() {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, "notify webhook needs a URL").with_hint("pass --webhook https://..."));
    }
    let command = text(&args, "command").map(str::to_owned);
    if notify.iter().any(|kind| kind == "command") {
        match &command {
            Some(name) if ctx.browser.settings.env.watch_commands.contains_key(name) => {}
            Some(name) => {
                return responder.fail(
                    CommandError::denied(format!("{name} is not a command the person configured"))
                        .with_hint("commands come from env.watch_commands in settings"),
                );
            }
            None => {
                return responder.fail(
                    CommandError::new(ErrorCode::NotActionable, "notify command needs --command")
                        .with_hint("name one from env.watch_commands"),
                );
            }
        }
    }
    if matches!(text(&args, "condition"), Some("matches" | "number_below" | "number_above")) && text(&args, "value").is_none() {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, "this condition needs --value").with_hint("pass a pattern or a threshold"));
    }
    let space = match text(&args, "space") {
        Some(space) => match ctx.browser.resolve_space(Some(space)) {
            Ok(space) => space,
            Err(error) => return responder.fail(error),
        },
        None => match tab.as_deref().and_then(|tab| util::space_of_tab(ctx.browser, tab)) {
            Some(space) => space,
            None => ctx.browser.state.active().id.clone(),
        },
    };
    if let Err(error) = util::allow_space(ctx.browser, ctx.caller, &space, Permission::Manage) {
        return responder.fail(error);
    }
    if let Some(tab) = &tab
        && let Err(error) = util::allow_tab(ctx.browser, ctx.caller, tab, Permission::Manage)
    {
        return responder.fail(error);
    }
    let site = url.as_deref().map(|url| scripts::site_of(url).unwrap_or_else(|| url.to_owned()));
    let watcher = Watcher {
        name: text(&args, "name").map(str::to_owned),
        url,
        tab: tab.clone(),
        space: Some(space.clone()),
        owner: ctx.caller.agent_id().map(str::to_owned),
        what,
        condition: text(&args, "condition").unwrap_or("changed").to_owned(),
        value: text(&args, "value").map(str::to_owned),
        mode,
        every_ms,
        notify,
        webhook,
        command,
        expires_ms,
        created_ms: orbweave_sys::now_ms(),
        net_since: ctx.browser.env.netlog.last_seq(),
        ..Watcher::default()
    };
    if !scripted(&watcher) {
        return responder.ok(add(ctx.browser, watcher));
    }
    if let Some(tab) = tab {
        let script = Script { command: "watch.create", args: &args, as_page: false };
        let allowed = move |browser: &mut Browser, _: &mut App, allowed: Result<Option<String>, Failure>| {
            responder.send(allowed.map(|site| add(browser, Watcher { site, ..watcher })));
        };
        return scripts::allow(ctx.browser, ctx.app, ctx.caller, &tab, script, Box::new(allowed));
    }
    let asked = policy::scripts_ask(ctx.browser, ctx.caller, &space, false).and_then(|asks| {
        let site = site.filter(|_| asks);
        site.as_deref().map_or(Ok(()), |site| scripts::allow_on(ctx.browser, ctx.caller, "watch.create", &args, None, (site, &space)))?;
        Ok(site)
    });
    responder.result(asked.map(|site| add(ctx.browser, Watcher { site, ..watcher })));
}

fn add(browser: &mut Browser, mut watcher: Watcher) -> Value {
    browser.env.watchers.next += 1;
    let id = format!("w{}", browser.env.watchers.next);
    watcher.id.clone_from(&id);
    let (every, owner) = (interval(&watcher), watcher.owner.clone());
    browser.env.watchers.items.push(watcher);
    save(browser);
    browser.events.emit("watcher_created", json!({ "watcher": id, "owner": owner }));
    schedule(browser, id.clone(), Duration::from_millis(50));
    json!({ "watcher": id, "everyMs": every })
}

fn scripted(watcher: &Watcher) -> bool {
    watcher.owner.is_some() && watcher.what["js"].is_string()
}

fn owner_of(watcher: &Watcher) -> Option<Caller> {
    let id = watcher.owner.clone()?;
    Some(Caller::Agent(Agent { client: id.clone(), id, connection: 0 }))
}

fn listing(watcher: &Watcher) -> Value {
    json!({
        "id": watcher.id,
        "name": watcher.name,
        "url": watcher.url,
        "tab": watcher.tab,
        "what": watcher.what,
        "condition": watcher.condition,
        "mode": watcher.mode,
        "everyMs": interval(watcher),
        "lastCheck": watcher.last_check_ms.map(util::iso_time),
        "lastValue": watcher.last_value,
        "lastError": watcher.last_error,
        "fired": watcher.fired,
        "notify": watcher.notify,
        "expires": watcher.expires_ms.map(util::iso_time),
    })
}

fn watch_list() -> Command {
    let spec = spec(
        "watch.list",
        "List watchers",
        "List watchers with their last check and last value",
        "Use to see what is being watched and whether it fired",
        "watchers",
        &["watch", "list"],
        &[],
        vec![Field::optional("id", "Only this watcher", Shape::string())],
        Shape::object(vec![Field::required("watchers", "Watchers", Shape::array(watcher_shape()))]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Every watcher", args: "{}", cli: "watch list" },
            Example { summary: "One watcher", args: r#"{"id":"w2"}"#, cli: "watch list --id w2" },
        ],
    );
    Command::new(spec, list_handler).with_text(|value| {
        let items = value["watchers"].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            return "no watchers".into();
        }
        items
            .iter()
            .map(|item| {
                format!(
                    "{} {} {} {} fired {} last {}",
                    item["id"].as_str().unwrap_or_default(),
                    item["url"].as_str().or(item["tab"].as_str()).unwrap_or_default(),
                    item["condition"].as_str().unwrap_or_default(),
                    item["mode"].as_str().unwrap_or_default(),
                    item["fired"],
                    item["lastValue"].as_str().or(item["lastError"].as_str()).unwrap_or("-")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn built_in(url: &str) -> Option<CommandError> {
    chrome_page(url).map(|_| CommandError::denied("watchers do not open the browser's own pages").with_hint("watch a web page"))
}

pub fn same_client(owner: Option<&str>, agent: Option<&str>) -> bool {
    let client = |id: &str| id.split('#').next().unwrap_or_default().to_owned();
    agent.is_none_or(|agent| owner.is_some_and(|owner| client(owner) == client(agent)))
}

fn may_probe(browser: &mut Browser, watcher: &Watcher, tab: &str) -> Result<(), CommandError> {
    if !scripted(watcher) {
        return Ok(());
    }
    let space = util::space_of_tab(browser, tab).unwrap_or_default();
    let allowed_on = (watcher.site.as_deref(), watcher.space.as_deref().unwrap_or_default());
    if owner_of(watcher).is_some_and(|owner| !scripts::still_allowed(browser, &owner, allowed_on, &space)) {
        return Err(CommandError::denied("the user has not allowed this script here").with_hint("create the watcher again"));
    }
    secrecy::run_agent_script(browser, tab)
}

fn halted(browser: &Browser, watcher: &Watcher, space: &str) -> Option<CommandError> {
    if let Some(refusal) = watcher.url.as_deref().and_then(built_in) {
        return Some(refusal);
    }
    let owner = owner_of(watcher)?;
    if let Err(error) = policy::running(browser, owner.agent_id().unwrap_or_default()) {
        return Some(error);
    }
    match &watcher.tab {
        Some(tab) => policy::still_allowed(browser, &owner, tab, Permission::Manage).err(),
        None => util::allow_space(browser, &owner, space, Permission::Manage).err(),
    }
}

fn list_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id");
    let items: Vec<Value> = ctx
        .browser
        .env
        .watchers
        .items
        .iter()
        .filter(|watcher| id.is_none_or(|id| watcher.id == id) && same_client(watcher.owner.as_deref(), ctx.caller.agent_id()))
        .map(listing)
        .collect();
    if let Some(id) = id
        && items.is_empty()
    {
        return responder.fail(CommandError::not_found(format!("no watcher {id}")).with_hint("watch_list"));
    }
    responder.ok(json!({ "watchers": items }));
}

fn watch_delete() -> Command {
    let spec = spec(
        "watch.delete",
        "Delete a watcher",
        "Stop and remove a watcher",
        "Use when a watcher has done its job",
        "watchers",
        &["watch", "delete"],
        &["id"],
        vec![Field::required("id", "Watcher id such as w2", Shape::string())],
        super::ok_output(),
        Permission::Manage,
        Effects { destructive: true, ..Effects::WRITE },
        &[Example { summary: "Delete w2", args: r#"{"id":"w2"}"#, cli: "watch delete w2" }],
    );
    Command::new(spec, delete_handler).with_text(|_| "deleted".into())
}

fn delete_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default();
    let before = ctx.browser.env.watchers.items.len();
    ctx.browser.env.watchers.items.retain(|watcher| watcher.id != id || !same_client(watcher.owner.as_deref(), ctx.caller.agent_id()));
    if ctx.browser.env.watchers.items.len() == before {
        return responder.fail(CommandError::not_found(format!("no watcher {id}")).with_hint("watch_list"));
    }
    save(ctx.browser);
    responder.ok(json!({ "ok": true }));
}

fn check(browser: &mut Browser, app: &mut App, id: String) {
    let Some(watcher) = browser.env.watchers.items.iter().find(|watcher| watcher.id == id).cloned() else {
        return;
    };
    if watcher.expires_ms.is_some_and(|expires| orbweave_sys::now_ms() >= expires) {
        browser.env.watchers.items.retain(|item| item.id != id);
        save(browser);
        browser.events.emit("watcher_expired", json!({ "watcher": id, "owner": watcher.owner }));
        return;
    }
    if browser.env.watchers.running.contains(&id) {
        return schedule(browser, id.clone(), Duration::from_millis(interval(&watcher)));
    }
    let watched_space =
        watcher.tab.as_deref().and_then(|tab| util::space_of_tab(browser, tab)).or_else(|| watcher.space.clone()).unwrap_or_default();
    if let Some(error) = halted(browser, &watcher, &watched_space) {
        observed(browser, app, &id, Err(error.message));
        return schedule(browser, id, Duration::from_millis(interval(&watcher)));
    }
    if let Some(pattern) = watcher.what["request"].as_str() {
        let spaces = watcher.owner.is_some().then(|| std::collections::BTreeSet::from([watched_space.clone()]));
        let entries = browser.env.netlog.query(&Filter {
            tab: watcher.tab.clone(),
            spaces,
            owner: watcher.owner.clone(),
            since: Some(watcher.net_since),
            pattern: Some(pattern.to_owned()),
            ..Filter::default()
        });
        let last =
            entries.last().map(|entry| format!("{} {}", entry.status.map(|s| s.to_string()).unwrap_or_else(|| "ERR".into()), entry.url));
        let seq = browser.env.netlog.last_seq();
        let present = !entries.is_empty();
        if let Some(item) = browser.env.watchers.items.iter_mut().find(|item| item.id == id) {
            item.net_since = seq;
        }
        observed(browser, app, &id, Ok((present, last)));
        return schedule(browser, id, Duration::from_millis(interval(&watcher)));
    }
    let mut payload = what_payload(&watcher.what);
    payload["site"] = json!(watcher.site);
    browser.env.watchers.running.push(id.clone());
    if let Some(tab) = &watcher.tab {
        let Some(webview) = browser.tabs.webview(tab) else {
            browser.env.watchers.running.retain(|running| running != &id);
            let error = if browser.state.find_tab(tab).is_some() { "the tab is asleep" } else { "the tab was closed" };
            observed(browser, app, &id, Err(error.into()));
            return schedule(browser, id, Duration::from_millis(interval(&watcher)));
        };
        if let Some(refusal) = super::dangerous::refusal(browser, tab).or_else(|| super::dangerous::script_refusal(browser, tab)) {
            browser.env.watchers.running.retain(|running| running != &id);
            observed(browser, app, &id, Err(refusal.message));
            return schedule(browser, id, Duration::from_millis(interval(&watcher)));
        }
        if let Err(refusal) = may_probe(browser, &watcher, tab) {
            browser.env.watchers.running.retain(|running| running != &id);
            observed(browser, app, &id, Err(refusal.message));
            return schedule(browser, id, Duration::from_millis(interval(&watcher)));
        }
        let every = interval(&watcher);
        return util::run_op(
            app,
            webview,
            "watch",
            &payload,
            Box::new(move |browser, app, result| {
                browser.env.watchers.running.retain(|running| running != &id);
                if let Some(script) = observed(browser, app, &id, read(result)) {
                    util::eval(app, webview, World::Agent, &script, Box::new(|_, _, _| {}));
                }
                schedule(browser, id, Duration::from_millis(every));
            }),
        );
    }
    let url = watcher.url.clone().unwrap_or_default();
    let space = watcher.space.clone().unwrap_or_else(|| browser.state.active().id.clone());
    let request =
        OpenTab { url, space: Some(space), background: true, owner: Some(format!("watcher-{id}")), section: Some(Section::Today) };
    let every = interval(&watcher);
    let tab = match browser.open_tab(app, request) {
        Ok(tab) => tab,
        Err(error) => {
            browser.env.watchers.running.retain(|running| running != &id);
            observed(browser, app, &id, Err(error.message));
            return schedule(browser, id, Duration::from_millis(every));
        }
    };
    let opened = tab.clone();
    let probed = tab.clone();
    browser.when_loaded(
        app,
        &tab,
        Box::new(move |browser: &mut Browser, app: &mut App, loaded| {
            let webview = browser.tabs.webview(&opened);
            let finish = move |browser: &mut Browser, app: &mut App, result: Result<(bool, Option<String>), String>| {
                browser.env.watchers.running.retain(|running| running != &id);
                let webhook = observed(browser, app, &id, result);
                schedule(browser, id, Duration::from_millis(every));
                match (webhook, webview) {
                    (Some(script), Some(webview)) => util::eval(
                        app,
                        webview,
                        World::Agent,
                        &script,
                        Box::new(move |browser: &mut Browser, app: &mut App, _| {
                            let _ = browser.close_tab(app, &opened);
                        }),
                    ),
                    _ => {
                        let _ = browser.close_tab(app, &opened);
                    }
                }
            };
            match (loaded, webview) {
                (Ok(_), Some(webview)) => {
                    let wait = Duration::from_millis(400);
                    browser.timers.after(
                        wait,
                        Box::new(move |browser: &mut Browser, app: &mut App| {
                            if let Some(error) = halted(browser, &watcher, &watched_space) {
                                return finish(browser, app, Err(error.message));
                            }
                            if let Err(error) = may_probe(browser, &watcher, &probed) {
                                return finish(browser, app, Err(error.message));
                            }
                            util::run_op(
                                app,
                                webview,
                                "watch",
                                &payload,
                                Box::new(move |browser, app, result| finish(browser, app, read(result))),
                            );
                        }),
                    );
                }
                (Err(error), _) => finish(browser, app, Err(format!("the page did not load: {error}"))),
                (Ok(_), None) => finish(browser, app, Err("the tab closed while loading".into())),
            }
        }),
    );
}

fn what_payload(what: &Value) -> Value {
    if let Some(region) = what.get("region") {
        let js = format!(
            "(() => {{ const r = {}; const seen = new Set(); const parts = []; for (const el of document.body ? document.body.querySelectorAll(\"*\") : []) {{ if (el.children.length) continue; const b = el.getBoundingClientRect(); if (b.width === 0 || b.right < r.x || b.bottom < r.y || b.left > r.x + r.width || b.top > r.y + r.height) continue; const t = (el.innerText || el.textContent || \"\").trim(); if (t && !seen.has(t)) {{ seen.add(t); parts.push(t); }} }} return parts.join(\" \") || null; }})()",
            util::js_literal(region)
        );
        return json!({ "js": js });
    }
    what.clone()
}

fn read(result: Result<Value, CommandError>) -> Result<(bool, Option<String>), String> {
    let value = result.map_err(|error| error.message)?;
    let present = value["present"] == true;
    let text = match &value["value"] {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    };
    Ok((present, text.map(|text| text.chars().filter(|c| *c != '\0').take(500).collect())))
}

fn observed(browser: &mut Browser, app: &mut App, id: &str, result: Result<(bool, Option<String>), String>) -> Option<String> {
    let now = orbweave_sys::now_ms();
    let watcher = browser.env.watchers.items.iter_mut().find(|watcher| watcher.id == id)?;
    let (present, value) = match result {
        Ok(found) => found,
        Err(error) => {
            watcher.last_error = Some(error);
            watcher.last_check_ms = Some(now);
            save(browser);
            return None;
        }
    };
    let fire = fires(watcher, present, value.as_deref());
    let old = watcher.last_value.clone();
    watcher.last_error = None;
    watcher.last_check_ms = Some(now);
    watcher.last_present = Some(present);
    watcher.last_value.clone_from(&value);
    if !fire {
        save(browser);
        return None;
    }
    watcher.fired += 1;
    let payload = json!({ "watcher": watcher.id, "name": watcher.name, "url": watcher.url, "tab": watcher.tab, "condition": watcher.condition, "old": old, "new": value, "at": util::iso_time(now) });
    watcher.history.push(payload.clone());
    if watcher.history.len() > HISTORY {
        watcher.history.remove(0);
    }
    let fired = watcher.clone();
    save(browser);
    deliver(browser, app, &fired, &payload)
}

pub fn webhook_script(url: &str, payload: &Value) -> String {
    format!(
        "await fetch({}, {{ method: \"POST\", mode: \"no-cors\", headers: {{ \"content-type\": \"text/plain\" }}, body: {} }}); return true;",
        util::js_literal(&json!(url)),
        util::js_literal(&json!(payload.to_string()))
    )
}

fn deliver(browser: &mut Browser, app: &mut App, watcher: &Watcher, payload: &Value) -> Option<String> {
    let mut webhook = None;
    let mut event = payload.clone();
    event["owner"] = json!(watcher.owner);
    browser.events.emit("watcher_fired", event);
    let label = watcher.name.clone().or_else(|| watcher.url.clone()).unwrap_or_else(|| watcher.id.clone());
    let body = match (&payload["old"], &payload["new"]) {
        (Value::String(old), Value::String(new)) => format!("{old} -> {new}"),
        (_, Value::String(new)) => new.clone(),
        _ => format!("{} {}", watcher.condition, label),
    };
    for kind in &watcher.notify {
        match kind.as_str() {
            "os" => {
                app.env_notify(&format!("Watcher {}: {label}", watcher.id), &body);
            }
            "webhook" => {
                if let Some(url) = &watcher.webhook {
                    webhook = Some(webhook_script(url, payload));
                }
            }
            "command" => {
                if let Some(argv) =
                    watcher.command.as_ref().and_then(|name| browser.settings.env.watch_commands.get(name)).filter(|argv| !argv.is_empty())
                {
                    let mut command = std::process::Command::new(&argv[0]);
                    command
                        .args(&argv[1..])
                        .env("ORBWEAVE_WATCHER", &watcher.id)
                        .env("ORBWEAVE_WATCH_OLD", payload["old"].as_str().unwrap_or_default())
                        .env("ORBWEAVE_WATCH_NEW", payload["new"].as_str().unwrap_or_default())
                        .env("ORBWEAVE_WATCH_URL", watcher.url.clone().unwrap_or_default())
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null());
                    if let Ok(mut child) = command.spawn() {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                }
            }
            _ => {}
        }
    }
    webhook
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watcher(condition: &str, value: Option<&str>) -> Watcher {
        Watcher {
            id: "w1".into(),
            condition: condition.into(),
            value: value.map(str::to_owned),
            mode: "poll".into(),
            every_ms: 60_000,
            ..Watcher::default()
        }
    }

    #[test]
    fn webhooks_post_the_payload_as_text() {
        let script = webhook_script("https://hooks.test/x", &json!({ "watcher": "w1" }));
        assert!(script.starts_with("await fetch(\"https://hooks.test/x\""));
        assert!(script.contains("\"{\\\"watcher\\\":\\\"w1\\\"}\""));
    }

    #[test]
    fn a_page_cannot_stop_a_watch_command_with_a_zero_byte() {
        let (_, text) = read(Ok(json!({ "present": true, "value": format!("a\0b{}", "é".repeat(900)) }))).expect("a value");
        let text = text.expect("some text");
        assert!(text.starts_with("ab") && text.chars().count() == 500, "{text:?}");
    }

    #[test]
    fn numbers_are_read_from_text() {
        assert_eq!(first_number("Price: $1,299.50 today"), Some(1299.5));
        assert_eq!(first_number("-3 degrees"), Some(-3.0));
        assert_eq!(first_number("none"), None);
    }

    #[test]
    fn appear_and_disappear_fire_on_transitions() {
        let mut w = watcher("appears", None);
        assert!(fires(&w, true, Some("Deployed")));
        w.last_present = Some(true);
        assert!(!fires(&w, true, Some("Deployed")));
        let mut gone = watcher("disappears", None);
        gone.last_present = Some(true);
        assert!(fires(&gone, false, None));
        gone.last_present = Some(false);
        assert!(!fires(&gone, false, None));
    }

    #[test]
    fn changed_needs_a_previous_check() {
        let mut w = watcher("changed", None);
        assert!(!fires(&w, true, Some("a")));
        w.last_check_ms = Some(1);
        w.last_value = Some("a".into());
        assert!(!fires(&w, true, Some("a")));
        assert!(fires(&w, true, Some("b")));
    }

    #[test]
    fn thresholds_fire_once_when_crossed() {
        let mut w = watcher("number_below", Some("100"));
        assert!(fires(&w, true, Some("$99")));
        w.last_value = Some("$99".into());
        assert!(!fires(&w, true, Some("$98")));
        w.last_value = Some("$120".into());
        assert!(fires(&w, true, Some("$80")));
        let above = watcher("number_above", Some("10"));
        assert!(fires(&above, true, Some("11 open")));
        assert!(!fires(&above, true, Some("9 open")));
    }

    #[test]
    fn matches_uses_substrings_and_globs() {
        let w = watcher("matches", Some("*passed*"));
        assert!(fires(&w, true, Some("all checks passed")));
        assert!(!fires(&w, true, Some("failed")));
    }

    #[test]
    fn watchers_serialize_for_restart() {
        let w = watcher("changed", None);
        let text = serde_json::to_string(&w).unwrap();
        let back: Watcher = serde_json::from_str(&text).unwrap();
        assert_eq!(back, w);
        assert_eq!(interval(&w), 60_000);
        assert_eq!(interval(&Watcher { mode: "live".into(), ..w }), LIVE_EVERY_MS);
    }

    #[test]
    fn regions_become_text_reads() {
        let payload = what_payload(&json!({ "region": { "x": 0, "y": 0, "width": 10, "height": 10 } }));
        assert!(payload["js"].as_str().unwrap().contains("getBoundingClientRect"));
        assert_eq!(what_payload(&json!({ "text": "x" })), json!({ "text": "x" }));
    }
}
