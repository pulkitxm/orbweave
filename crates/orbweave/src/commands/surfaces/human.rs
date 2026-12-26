use std::time::Duration;

use orbweave_platform::{App, Parent, Rect, World};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use super::{agent_of, boolean, int, strings, text};
use crate::browser::hosts::HOST_SIZE;
use crate::browser::{Browser, windows};
use crate::command::{Command, Ctx, Responder};
use crate::commands::env::dangerous::script_refusal;
use crate::commands::page::common::{Access, check_access};
use crate::error::{CommandError, ErrorCode, Failure};

pub const ASK_KINDS: &[&str] = &["question", "choice", "confirm", "input"];
pub const REASONS: &[&str] = &["captcha", "2fa", "login", "consent", "other"];
pub const OPEN_QUESTIONS: usize = 5;
pub const LEVELS: &[&str] = &["info", "success", "warning", "error"];

pub struct Ask {
    pub id: String,
    pub agent: String,
    pub kind: String,
    pub question: String,
    pub options: Vec<String>,
    pub tab: Option<String>,
    pub created_ms: i64,
    responder: Option<Responder>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Until {
    Url(String),
    Text(String),
    Css(String),
}

pub fn parse_until(text: &str) -> Result<Until, String> {
    let unquote = |value: &str| value.trim().trim_matches('"').to_owned();
    if let Some(glob) = text.strip_prefix("url:") {
        return Ok(Until::Url(glob.trim().to_owned()));
    }
    if let Some(value) = text.strip_prefix("text:") {
        let value = unquote(value);
        return if value.is_empty() { Err("until text: needs some text".into()) } else { Ok(Until::Text(value)) };
    }
    if let Some(selector) = text.strip_prefix("css:") {
        return Ok(Until::Css(selector.trim().to_owned()));
    }
    if text.contains("://") || text.starts_with('*') || text.starts_with('/') {
        return Ok(Until::Url(text.to_owned()));
    }
    Err(format!("until {text} is not a URL glob, text:\"...\" or css:selector"))
}

pub fn until_script(until: &Until) -> Option<String> {
    let quoted = |value: &str| Value::String(value.to_owned()).to_string();
    match until {
        Until::Url(_) => None,
        Until::Text(text) => Some(format!("return !!document.body && document.body.innerText.includes({});", quoted(text))),
        Until::Css(selector) => {
            Some(format!("try {{ return !!document.querySelector({}); }} catch (error) {{ return false; }}", quoted(selector)))
        }
    }
}

pub const UNTIL_POLL: Duration = Duration::from_millis(500);

pub struct Handoff {
    pub id: String,
    pub agent: String,
    pub tab: String,
    pub reason: String,
    pub instructions: Option<String>,
    pub until: Option<Until>,
    pub created_ms: i64,
    previous: Option<String>,
    responder: Option<Responder>,
}

struct ResumeWaiter {
    id: u64,
    agent: String,
    responder: Responder,
}

#[derive(Default)]
pub struct Human {
    next: u64,
    pub asks: Vec<Ask>,
    pub handoffs: Vec<Handoff>,
    resumes: Vec<ResumeWaiter>,
}

impl std::fmt::Debug for Human {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Human").field("asks", &self.asks.len()).field("handoffs", &self.handoffs.len()).finish()
    }
}

impl Human {
    fn next_id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    pub fn handoff_on(&self, tab: &str) -> Option<&Handoff> {
        self.handoffs.iter().find(|handoff| handoff.tab == tab)
    }

    pub fn waiting_for(&self, agent: &str) -> Vec<Value> {
        let asks = self.asks.iter().filter(|ask| ask.agent == agent).map(|ask| json!({ "kind": "ask", "id": ask.id }));
        let handoffs = self.handoffs.iter().filter(|h| h.agent == agent).map(|h| json!({ "kind": "handoff", "id": h.id, "tab": h.tab }));
        asks.chain(handoffs).collect()
    }

    pub fn cancel_agent(&mut self, agent: Option<&str>) -> (Vec<Responder>, Vec<Handoff>) {
        let mine = |owner: &str| agent.is_none_or(|agent| agent == owner);
        let mut responders = Vec::new();
        let (asks, kept): (Vec<Ask>, Vec<Ask>) = std::mem::take(&mut self.asks).into_iter().partition(|ask| mine(&ask.agent));
        self.asks = kept;
        responders.extend(asks.into_iter().filter_map(|ask| ask.responder));
        let (mut handoffs, kept): (Vec<Handoff>, Vec<Handoff>) =
            std::mem::take(&mut self.handoffs).into_iter().partition(|handoff| mine(&handoff.agent));
        self.handoffs = kept;
        responders.extend(handoffs.iter_mut().filter_map(|handoff| handoff.responder.take()));
        let (resumes, kept): (Vec<ResumeWaiter>, Vec<ResumeWaiter>) =
            std::mem::take(&mut self.resumes).into_iter().partition(|waiter| mine(&waiter.agent));
        self.resumes = kept;
        responders.extend(resumes.into_iter().map(|waiter| waiter.responder));
        (responders, handoffs)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Glob {
    Any,
    Segment,
    One,
    Byte(u8),
}

fn glob_tokens(pattern: &str) -> Vec<Glob> {
    let bytes = pattern.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let token = match bytes[index] {
            b'*' if bytes.get(index + 1) == Some(&b'*') => {
                index += 1;
                Glob::Any
            }
            b'*' => Glob::Segment,
            b'?' => Glob::One,
            byte => Glob::Byte(byte),
        };
        if !(matches!(token, Glob::Any | Glob::Segment) && tokens.last() == Some(&token)) {
            tokens.push(token);
        }
        index += 1;
    }
    tokens
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let tokens = glob_tokens(pattern);
    let text = text.as_bytes();
    let mut row = vec![false; text.len() + 1];
    row[0] = true;
    for token in tokens {
        let mut next = vec![false; text.len() + 1];
        for at in 0..=text.len() {
            next[at] = match token {
                Glob::Any => row[at] || (at > 0 && next[at - 1]),
                Glob::Segment => row[at] || (at > 0 && next[at - 1] && text[at - 1] != b'/'),
                Glob::One => at > 0 && row[at - 1] && text[at - 1] != b'/',
                Glob::Byte(byte) => at > 0 && row[at - 1] && text[at - 1] == byte,
            };
        }
        row = next;
    }
    row[text.len()]
}

pub fn show_to_user(browser: &mut Browser, app: &mut App, tab: &str) -> Option<String> {
    if browser.windows.main().is_none() {
        windows::open_main(browser, app);
    }
    let previous = browser.windows.main().and_then(|window| window.active_tab.clone()).filter(|previous| previous != tab);
    windows::show_tab(browser, app, tab);
    if let Some(window) = browser.windows.main().map(|window| window.id) {
        app.focus_window(window);
    }
    previous
}

pub fn return_to_background(browser: &mut Browser, app: &mut App, tab: &str, previous: Option<String>) {
    let Some(space) = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()) else {
        return;
    };
    let background = browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.background);
    if background && let Some(webview) = browser.tabs.webview(tab) {
        let host = browser.hosts.for_space(app, &space);
        app.reparent(webview, Parent::Host(host));
        app.set_frame(webview, Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1));
        app.set_visible(webview, true);
        if let Some(live) = browser.tabs.live_mut(tab) {
            live.parent = Parent::Host(host);
        }
        for window in &mut browser.windows.list {
            if window.active_tab.as_deref() == Some(tab) {
                window.active_tab = None;
            }
        }
        if let Some(entry) = browser.state.space_mut(&space)
            && entry.active_tab.as_deref() == Some(tab)
        {
            entry.active_tab = None;
        }
        if let Some(previous) = previous.filter(|previous| browser.state.find_tab(previous).is_some()) {
            windows::show_tab(browser, app, &previous);
        }
    }
    browser.changed();
}

pub fn wake_resumed(browser: &mut Browser) {
    let (ready, waiting): (Vec<ResumeWaiter>, Vec<ResumeWaiter>) =
        std::mem::take(&mut browser.surfaces.human.resumes).into_iter().partition(|waiter| !browser.agents.is_paused(&waiter.agent));
    browser.surfaces.human.resumes = waiting;
    for waiter in ready {
        waiter.responder.ok(json!({ "resumed": true }));
    }
}

fn after(browser: &mut Browser, args: &Value, default_ms: i64, job: impl FnOnce(&mut Browser, &mut App) + 'static) {
    let ms = int(args, "timeout").unwrap_or(default_ms).max(0) as u64;
    browser.timers.after(Duration::from_millis(ms), Box::new(job));
}

pub fn ask_human() -> Command {
    let spec = CommandSpec {
        id: "ask.human",
        title: "Ask the user",
        summary: "Ask the user a question in the browser and wait for the answer",
        when_to_use: "Use when you are unsure, need a choice only the user can make, or after two failed attempts at the same step",
        group: "human",
        cli: &["ask", "human"],
        positionals: &["question"],
        params: vec![
            Field::required("question", "What to ask, in one sentence", Shape::text(1, 2000)),
            Field::optional("options", "Answers to choose from; repeat the flag", Shape::array(Shape::string())),
            Field::optional("tab", "Tab the question is about", Shape::string()),
            Field::optional("timeout", "Milliseconds to wait for an answer", Shape::int_range(1000, 3_600_000))
                .with_default(json!(300_000)),
            Field::optional("kind", "question, choice, confirm or input", Shape::one_of(ASK_KINDS)).with_default(json!("question")),
        ],
        output: Shape::object(vec![
            Field::required("id", "Question id such as q3", Shape::string()),
            Field::required("answer", "The user's answer", Shape::string()),
            Field::required("declined", "The user dismissed the question", Shape::Bool),
        ]),
        permission: Permission::Read,
        effects: Effects { idempotent: false, ..Effects::READ },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Ask which workspace to use",
            args: r#"{"question":"Which workspace should I export from?","options":["Acme","Globex"]}"#,
            cli: "ask human \"Which workspace should I export from?\" --options Acme --options Globex",
        }],
    };
    Command::new(spec, ask).with_text(|value| {
        if value.get("declined").and_then(Value::as_bool) == Some(true) {
            "declined".into()
        } else {
            value.get("answer").and_then(Value::as_str).unwrap_or_default().to_owned()
        }
    })
}

fn ask(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let agent = agent_of(ctx.caller).unwrap_or_else(|| "user".into());
    let kind = text(&args, "kind").unwrap_or("question").to_owned();
    let options = strings(&args, "options");
    if kind == "choice" && options.is_empty() {
        return responder.send(Err(Failure::Usage("a choice needs at least one --options value".into())));
    }
    if ctx.browser.surfaces.human.asks.iter().filter(|ask| ask.agent == agent).count() >= OPEN_QUESTIONS {
        return responder.fail(
            CommandError::new(ErrorCode::ResourceLimit, format!("you already have {OPEN_QUESTIONS} open questions"))
                .with_hint("wait for an answer before asking again"),
        );
    }
    let id = ctx.browser.surfaces.human.next_id("q");
    ctx.browser.surfaces.human.asks.push(Ask {
        id: id.clone(),
        agent,
        kind,
        question: text(&args, "question").unwrap_or_default().to_owned(),
        options,
        tab: text(&args, "tab").map(str::to_owned),
        created_ms: orbweave_sys::now_ms(),
        responder: Some(responder),
    });
    ctx.browser.changed();
    after(ctx.browser, &args, 300_000, move |browser, _app| {
        let Some(index) = browser.surfaces.human.asks.iter().position(|ask| ask.id == id) else { return };
        let ask = browser.surfaces.human.asks.remove(index);
        browser.changed();
        if let Some(responder) = ask.responder {
            responder
                .fail(CommandError::timeout(format!("the user did not answer {id}")).with_hint("continue without the answer or ask again"));
        }
    });
}

pub fn ask_respond() -> Command {
    let spec = CommandSpec {
        id: "ask.respond",
        title: "Answer a question",
        summary: "Answer a question an agent asked",
        when_to_use: "Use from the question card in the sidebar; only the user answers questions",
        group: "human",
        cli: &["ask", "respond"],
        positionals: &["id", "answer"],
        params: vec![
            Field::required("id", "Question id such as q3", Shape::string()),
            Field::optional("answer", "The answer", Shape::string()),
            Field::optional("declined", "Dismiss the question without answering", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![Field::required("id", "Question id", Shape::string())]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Answer question q3", args: r#"{"id":"q3","answer":"Acme"}"#, cli: "ask respond q3 Acme" }],
    };
    Command::new(spec, respond).with_text(|value| format!("answered {}", value["id"].as_str().unwrap_or_default()))
}

fn respond(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let Some(index) = ctx.browser.surfaces.human.asks.iter().position(|ask| ask.id == id) else {
        return responder.fail(CommandError::not_found(format!("no open question {id}")).with_hint("agents_list"));
    };
    let ask = ctx.browser.surfaces.human.asks.remove(index);
    let declined = boolean(&args, "declined");
    let answer = text(&args, "answer").unwrap_or_default().to_owned();
    ctx.browser.events.emit("human_answered", json!({ "id": id, "agent": ask.agent, "tab": ask.tab, "declined": declined }));
    ctx.browser.changed();
    if let Some(waiting) = ask.responder {
        waiting.ok(json!({ "id": id, "answer": answer, "declined": declined }));
    }
    responder.ok(json!({ "id": id }));
}

pub fn handoff() -> Command {
    let spec = CommandSpec {
        id: "handoff",
        title: "Hand off to the user",
        summary: "Show an agent tab to the user with a banner and wait until they finish",
        when_to_use: "Use on a CAPTCHA, a 2FA prompt, a login or consent step, or anything only a person should do",
        group: "human",
        cli: &["handoff"],
        positionals: &[],
        params: vec![
            Field::optional("tab", "Agent tab to hand over; defaults to your current tab", Shape::string()),
            Field::optional("reason", "captcha, 2fa, login, consent or other", Shape::one_of(REASONS)).with_default(json!("other")),
            Field::optional("instructions", "What the user should do, in one sentence", Shape::string()),
            Field::optional(
                "until",
                "Finish on its own when the tab URL matches a glob such as **/dashboard, text:\"Welcome\" appears or css:selector matches; leave out for the user's Done",
                Shape::string(),
            ),
            Field::optional("untilUrl", "Finish on its own once the tab URL matches this glob, such as **/dashboard", Shape::string()),
            Field::optional("timeout", "Milliseconds to wait for the user", Shape::int_range(1000, 3_600_000)).with_default(json!(600_000)),
        ],
        output: Shape::object(vec![
            Field::required("id", "Handoff id such as h4", Shape::string()),
            Field::required("status", "completed or declined", Shape::string()),
            Field::required("tab", "The tab, back in the background", Shape::string()),
            Field::required("url", "The tab URL when the user finished", Shape::string()),
        ]),
        permission: Permission::Read,
        effects: Effects { idempotent: false, ..Effects::READ },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "Hand a CAPTCHA to the user", args: r#"{"reason":"captcha"}"#, cli: "handoff --reason captcha" }],
    };
    Command::new(spec, start_handoff).with_text(|value| {
        format!(
            "{} {} {}",
            value["status"].as_str().unwrap_or_default(),
            value["tab"].as_str().unwrap_or_default(),
            value["url"].as_str().unwrap_or_default()
        )
    })
}

fn start_handoff(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let agent = agent_of(ctx.caller).unwrap_or_else(|| "user".into());
    let tab =
        text(&args, "tab").map(str::to_owned).or_else(|| ctx.browser.agents.get(&agent).and_then(|session| session.current_tab.clone()));
    let Some(tab) = tab.filter(|tab| ctx.browser.state.find_tab(tab).is_some()) else {
        return responder.fail(CommandError::not_found("there is no tab to hand over").with_hint("tab_open, then handoff --tab <id>"));
    };
    let until = match (text(&args, "until"), text(&args, "untilUrl")) {
        (Some(_), Some(_)) => return responder.send(Err(Failure::Usage("pass until or untilUrl, not both".into()))),
        (None, Some(glob)) => Some(Until::Url(glob.to_owned())),
        (Some(until), None) => match parse_until(until) {
            Ok(until) => Some(until),
            Err(message) => return responder.send(Err(Failure::Usage(message))),
        },
        (None, None) => None,
    };
    if let Err(error) = check_access(ctx.browser, ctx.caller, &tab, Access::Read) {
        return responder.fail(error.with_hint("hand over one of your own tabs"));
    }
    if ctx.browser.surfaces.human.handoff_on(&tab).is_some() {
        return responder
            .fail(CommandError::new(ErrorCode::NeedsHuman, format!("{tab} is already with the user")).with_hint("wait_resume"));
    }
    crate::commands::page::secrecy::note_sign_in(ctx.browser, &tab);
    let previous = show_to_user(ctx.browser, ctx.app, &tab);
    let id = ctx.browser.surfaces.human.next_id("h");
    ctx.browser.surfaces.human.handoffs.push(Handoff {
        id: id.clone(),
        agent: agent.clone(),
        tab: tab.clone(),
        reason: text(&args, "reason").unwrap_or("other").to_owned(),
        instructions: text(&args, "instructions").map(str::to_owned),
        until: until.clone(),
        created_ms: orbweave_sys::now_ms(),
        previous,
        responder: Some(responder),
    });
    ctx.browser.events.emit("takeover", json!({ "tab": tab, "agent": agent, "handoff": id }));
    ctx.browser.changed();
    check_handoff_urls(ctx.browser, ctx.app);
    if until.as_ref().and_then(until_script).is_some() {
        let polled = id.clone();
        ctx.browser.timers.after(UNTIL_POLL, Box::new(move |browser: &mut Browser, app: &mut App| poll_until(browser, app, polled)));
    }
    after(ctx.browser, &args, 600_000, move |browser, app| {
        if let Some(mut handoff) = finish_handoff(browser, app, &id)
            && let Some(responder) = handoff.responder.take()
        {
            responder.fail(CommandError::timeout(format!("the user did not finish {id}")).with_hint("ask_human"));
        }
    });
}

pub fn finish_handoff(browser: &mut Browser, app: &mut App, id: &str) -> Option<Handoff> {
    let index = browser.surfaces.human.handoffs.iter().position(|handoff| handoff.id == id)?;
    let mut handoff = browser.surfaces.human.handoffs.remove(index);
    return_to_background(browser, app, &handoff.tab, handoff.previous.take());
    browser.events.emit("resumed", json!({ "tab": handoff.tab, "agent": handoff.agent, "handoff": handoff.id }));
    wake_resumed(browser);
    Some(handoff)
}

fn complete(browser: &mut Browser, app: &mut App, id: &str, declined: bool) -> Option<String> {
    let mut handoff = finish_handoff(browser, app, id)?;
    let url = browser.tab_url(&handoff.tab);
    if let Some(responder) = handoff.responder.take() {
        let status = if declined { "declined" } else { "completed" };
        responder.ok(json!({ "id": handoff.id, "status": status, "tab": handoff.tab, "url": url }));
    }
    Some(handoff.id)
}

pub fn check_handoff_urls(browser: &mut Browser, app: &mut App) {
    let done: Vec<String> = browser
        .surfaces
        .human
        .handoffs
        .iter()
        .filter(|handoff| match &handoff.until {
            Some(Until::Url(glob)) => glob_match(glob, &browser.tab_url(&handoff.tab)),
            _ => false,
        })
        .map(|handoff| handoff.id.clone())
        .collect();
    for id in done {
        complete(browser, app, &id, false);
    }
}

fn poll_until(browser: &mut Browser, app: &mut App, id: String) {
    let Some(handoff) = browser.surfaces.human.handoffs.iter().find(|handoff| handoff.id == id) else {
        return;
    };
    let Some(script) = handoff.until.as_ref().and_then(until_script) else {
        return;
    };
    let page = browser.tabs.webview(&handoff.tab).filter(|_| script_refusal(browser, &handoff.tab).is_none());
    let Some(webview) = page else {
        let later = id.clone();
        browser.timers.after(UNTIL_POLL, Box::new(move |browser: &mut Browser, app: &mut App| poll_until(browser, app, later)));
        return;
    };
    app.eval(
        webview,
        World::Agent,
        &script,
        Box::new(move |app: &mut App, result: Result<String, String>| {
            let met = result.is_ok_and(|value| value == "true");
            crate::browser::with(app, move |browser, app| {
                if met {
                    complete(browser, app, &id, false);
                } else if browser.surfaces.human.handoffs.iter().any(|handoff| handoff.id == id) {
                    browser.timers.after(UNTIL_POLL, Box::new(move |browser: &mut Browser, app: &mut App| poll_until(browser, app, id)));
                }
            });
        }),
    );
}

pub fn handoff_done() -> Command {
    let spec = CommandSpec {
        id: "handoff.done",
        title: "Finish a handoff",
        summary: "Give a handed-over tab back to the agent that asked for help",
        when_to_use: "Use from the handoff banner once you solved the step, or to decline it",
        group: "human",
        cli: &["handoff", "done"],
        positionals: &["id"],
        params: vec![
            Field::required("id", "Handoff id such as h4", Shape::string()),
            Field::optional("declined", "Hand it back without doing the step", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![Field::required("id", "Handoff id", Shape::string())]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Finish handoff h4", args: r#"{"id":"h4"}"#, cli: "handoff done h4" }],
    };
    Command::new(spec, done).with_text(|value| format!("finished {}", value["id"].as_str().unwrap_or_default()))
}

fn done(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    match complete(ctx.browser, ctx.app, &id, boolean(&args, "declined")) {
        Some(id) => responder.ok(json!({ "id": id })),
        None => responder.fail(CommandError::not_found(format!("no open handoff {id}")).with_hint("agents_list")),
    }
}

pub fn status_set() -> Command {
    let spec = CommandSpec {
        id: "status.set",
        title: "Set status",
        summary: "Show a short caption about what you are doing in the sidebar and on your tabs",
        when_to_use: "Use at each meaningful step of a long task so the user can follow along",
        group: "human",
        cli: &["status", "set"],
        positionals: &["text"],
        params: vec![
            Field::required("text", "Caption, a few words", Shape::text(0, 200)),
            Field::optional("progress", "Fraction done from 0 to 1", Shape::num_range(0.0, 1.0)),
        ],
        output: Shape::object(vec![
            Field::required("agent", "Your agent id", Shape::string()),
            Field::required("status", "The caption shown", Shape::string()),
        ]),
        permission: Permission::Read,
        effects: Effects { read_only: false, ..Effects::READ },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Report progress",
            args: r#"{"text":"Exporting 3 of 12","progress":0.25}"#,
            cli: "status set \"Exporting 3 of 12\" --progress 0.25",
        }],
    };
    Command::new(spec, set_status)
        .with_text(|value| format!("{}: {}", value["agent"].as_str().unwrap_or_default(), value["status"].as_str().unwrap_or_default()))
}

fn set_status(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let Some(agent) = agent_of(ctx.caller) else {
        return responder.fail(CommandError::not_found("only agents have a status").with_hint("agents_list"));
    };
    let status = text(&args, "text").unwrap_or_default().trim().to_owned();
    let progress = args.get("progress").and_then(Value::as_f64);
    if let Some(record) = ctx.browser.agents.record_mut(&agent) {
        record.status = (!status.is_empty()).then(|| status.clone());
        record.progress = progress;
    }
    ctx.browser.changed();
    responder.ok(json!({ "agent": agent, "status": status }));
}

pub fn notify() -> Command {
    let spec = CommandSpec {
        id: "notify",
        title: "Notify the user",
        summary: "Show a short message to the user as a toast in the browser",
        when_to_use: "Use when a long task finishes or needs the user's attention later; do not use it for questions",
        group: "human",
        cli: &["notify"],
        positionals: &["message"],
        params: vec![
            Field::required("message", "The message, one sentence", Shape::text(1, 500)),
            Field::optional("level", "info, success, warning or error", Shape::one_of(LEVELS)).with_default(json!("info")),
        ],
        output: Shape::object(vec![Field::required("delivered", "Browser windows that showed it", Shape::integer())]),
        permission: Permission::Read,
        effects: Effects { idempotent: false, ..Effects::READ },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Say an export finished",
            args: r#"{"message":"Export finished"}"#,
            cli: "notify \"Export finished\"",
        }],
    };
    Command::new(spec, send_notification).with_text(|value| format!("delivered to {} window(s)", value["delivered"]))
}

fn send_notification(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let level = text(&args, "level").unwrap_or("info");
    let message = text(&args, "message").unwrap_or_default();
    let from = agent_of(ctx.caller).map(|agent| crate::browser::agents::label_for(&agent));
    let shown = match from {
        Some(from) => format!("{from}: {message}"),
        None => message.to_owned(),
    };
    let payload = json!({ "type": "toast", "message": shown, "level": level }).to_string();
    let ready: Vec<_> = ctx.browser.windows.list.iter().filter(|window| window.ready).map(|window| window.chrome).collect();
    for chrome in &ready {
        ctx.app.post_to_chrome(*chrome, &payload);
    }
    responder.ok(json!({ "delivered": ready.len() }));
}

pub fn wait_resume() -> Command {
    let spec = CommandSpec {
        id: "wait.resume",
        title: "Wait to resume",
        summary: "Wait until the user resumes you after a pause or takes their hands off your tab",
        when_to_use: "Use after a paused_by_user error instead of retrying in a loop",
        group: "human",
        cli: &["wait", "resume"],
        positionals: &[],
        params: vec![Field::optional("timeout", "Milliseconds to wait", Shape::int_range(0, 3_600_000)).with_default(json!(300_000))],
        output: Shape::object(vec![Field::required("resumed", "You may continue", Shape::Bool)]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "Wait for the user to hand back control", args: r#"{}"#, cli: "wait resume" }],
    };
    Command::new(spec, wait).with_text(|_| "resumed".into())
}

fn wait(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let Some(agent) = agent_of(ctx.caller) else {
        return responder.ok(json!({ "resumed": true }));
    };
    if !ctx.browser.agents.is_paused(&agent) {
        return responder.ok(json!({ "resumed": true }));
    }
    ctx.browser.surfaces.human.next += 1;
    let id = ctx.browser.surfaces.human.next;
    ctx.browser.surfaces.human.resumes.push(ResumeWaiter { id, agent, responder });
    after(ctx.browser, &args, 300_000, move |browser, _app| {
        let Some(index) = browser.surfaces.human.resumes.iter().position(|waiter| waiter.id == id) else { return };
        let waiter = browser.surfaces.human.resumes.remove(index);
        waiter.responder.fail(CommandError::timeout("you are still paused").with_hint("wait_resume again or stop"));
    });
}

pub fn chrome_prompts(browser: &Browser) -> Vec<Value> {
    let label = |agent: &str| browser.agents.record(agent).map(|record| record.label.clone()).unwrap_or_else(|| agent.to_owned());
    let mut prompts: Vec<Value> = browser
        .surfaces
        .approvals
        .shown(orbweave_sys::now_ms())
        .map(|approval| {
            let expired = approval.decision.is_some();
            json!({
                "id": approval.id,
                "kind": "approval",
                "agent": approval.agent,
                "agent_name": label(&approval.agent),
                "summary": approval.summary,
                "detail": approval.detail,
                "tab": approval.tab,
                "focus": if expired { Value::Null } else { json!("deny") },
                "expired": expired,
            })
        })
        .collect();
    prompts.extend(browser.surfaces.human.asks.iter().map(|ask| {
        json!({
            "id": ask.id,
            "kind": "question",
            "style": ask.kind,
            "agent": ask.agent,
            "agent_name": label(&ask.agent),
            "summary": ask.question,
            "options": ask.options,
            "tab": ask.tab,
        })
    }));
    prompts.extend(browser.surfaces.human.handoffs.iter().map(|handoff| {
        json!({
            "id": handoff.id,
            "kind": "handoff",
            "reason": handoff.reason,
            "agent": handoff.agent,
            "agent_name": label(&handoff.agent),
            "summary": handoff.instructions.clone().unwrap_or_else(|| format!("Help with a {} step, then press Done", handoff.reason)),
            "tab": handoff.tab,
        })
    }));
    prompts
}

pub fn commands() -> Vec<Command> {
    vec![ask_human(), ask_respond(), handoff(), handoff_done(), status_set(), notify(), wait_resume()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_urls() {
        assert!(glob_match("**/dashboard", "https://app.test/acme/dashboard"));
        assert!(!glob_match("**/dashboard", "https://app.test/acme/dashboard/x"));
        assert!(glob_match("https://*.test/*", "https://app.test/home"));
        assert!(!glob_match("https://*.test/*", "https://app.test/a/b"));
        assert!(glob_match("https://app.test/page?", "https://app.test/page2"));
        assert!(glob_match("**", ""));
        assert!(glob_match("https://app.test/**/done", "https://app.test/a/b/done"));
        assert!(!glob_match("https://app.test/*/done", "https://app.test/a/b/done"));
    }

    #[test]
    fn until_takes_urls_text_and_selectors() {
        assert_eq!(parse_until("**/dashboard"), Ok(Until::Url("**/dashboard".into())));
        assert_eq!(parse_until("https://a.test/*"), Ok(Until::Url("https://a.test/*".into())));
        assert_eq!(parse_until("url:*done*"), Ok(Until::Url("*done*".into())));
        assert_eq!(parse_until("text:\"Welcome back\""), Ok(Until::Text("Welcome back".into())));
        assert_eq!(parse_until("css:#inbox"), Ok(Until::Css("#inbox".into())));
        assert!(parse_until("text:").is_err());
        assert!(parse_until("role:button").is_err());
        assert_eq!(until_script(&Until::Url("x".into())), None);
        let script = until_script(&Until::Text("say \"hi\"".into())).unwrap();
        assert!(script.contains(r#"includes("say \"hi\"")"#));
        assert!(until_script(&Until::Css("#a".into())).unwrap().contains(r##"querySelector("#a")"##));
    }

    #[test]
    fn hostile_globs_finish_quickly() {
        let pattern = "**a".repeat(40) + "b";
        let text = "a".repeat(4000);
        let started = std::time::Instant::now();
        assert!(!glob_match(&pattern, &text));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn cancelling_an_agent_returns_its_waiters() {
        let mut human = Human::default();
        human.asks.push(Ask {
            id: "q1".into(),
            agent: "codex".into(),
            kind: "question".into(),
            question: "?".into(),
            options: vec![],
            tab: None,
            created_ms: 0,
            responder: Some(Responder::discard()),
        });
        human.resumes.push(ResumeWaiter { id: 1, agent: "claude".into(), responder: Responder::discard() });
        assert_eq!(human.waiting_for("codex").len(), 1);
        let (responders, handoffs) = human.cancel_agent(Some("codex"));
        assert_eq!((responders.len(), handoffs.len()), (1, 0));
        for responder in responders {
            responder.ok(json!({}));
        }
        assert!(human.asks.is_empty());
        assert_eq!(human.resumes.len(), 1);
        let (responders, _) = human.cancel_agent(None);
        for responder in responders {
            responder.ok(json!({}));
        }
    }

    #[test]
    fn every_human_command_has_a_text_format() {
        for command in commands() {
            assert!(command.text.is_some(), "{}", command.spec.id);
        }
    }
}
