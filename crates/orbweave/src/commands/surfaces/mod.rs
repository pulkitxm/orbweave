pub mod approvals;
pub mod audit;
pub mod control;
pub mod files;
pub mod human;
pub mod jsonfile;
pub mod leases;
pub mod meta;
pub mod policy;
pub mod safety;
pub mod skills;
pub mod stream;

use std::collections::{BTreeMap, BTreeSet};

use orbweave_platform::slices::SurfacesEvent;
use orbweave_platform::{App, Event};
use orbweave_registry::{Group, Permission};
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::command::{Caller, Command};
use crate::server;

pub struct State {
    pub server: Option<server::Handle>,
    pub audit: audit::Log,
    pub approvals: approvals::Approvals,
    pub human: human::Human,
    pub takeover_previous: BTreeMap<String, String>,
    pub remote_scope: Permission,
    pub known_tabs: BTreeSet<String>,
    pub files: files::Files,
}

impl Default for State {
    fn default() -> Self {
        State {
            server: None,
            audit: audit::Log::open(orbweave_sys::paths::audit_dir()),
            approvals: approvals::Approvals::default(),
            human: human::Human::default(),
            takeover_previous: BTreeMap::new(),
            remote_scope: Permission::Read,
            known_tabs: BTreeSet::new(),
            files: files::Files::default(),
        }
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("server", &self.server.is_some())
            .field("audit", &self.audit)
            .field("approvals", &self.approvals)
            .finish()
    }
}

pub fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|value| !value.is_empty())
}

pub fn int(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(Value::as_i64)
}

pub fn boolean(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn strings(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

pub fn compact(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            Value::Object(map.into_iter().filter(|(_, inner)| !inner.is_null()).map(|(key, inner)| (key, compact(inner))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(compact).collect()),
        other => other,
    }
}

pub fn agent_of(caller: &Caller) -> Option<String> {
    caller.agent_id().map(str::to_owned)
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "agents", title: "Agents", summary: "See, pause, stop and take over the agents using the browser" },
        Group {
            name: "safety",
            title: "Approvals and audit",
            summary: "Approve held actions, read what agents did and check what they may do",
        },
        Group {
            name: "human",
            title: "Working with the user",
            summary: "Ask the user, hand a step to them, and show progress while you work",
        },
        Group {
            name: "leases",
            title: "Multi-agent leases",
            summary: "Claim, release and hand over tabs when several agents share the browser",
        },
        Group { name: "events", title: "Events", summary: "Read and wait for browser events such as loads, new tabs and approvals" },
        Group { name: "meta", title: "Discovery", summary: "Learn what this browser can do, check its health and turn on more tools" },
        Group { name: "skills", title: "Skills", summary: "Install the orbweave skill and MCP entry for agent clients" },
    ]
}

pub fn commands() -> Vec<Command> {
    let mut all = Vec::new();
    all.extend(control::commands());
    all.extend(safety::commands());
    all.extend(human::commands());
    all.extend(leases::commands());
    all.extend(stream::commands());
    all.extend(meta::commands());
    all.extend(skills::commands());
    all
}

pub fn hidden_tabs(browser: &Browser) -> BTreeSet<String> {
    let hidden = policy::hidden_spaces(&browser.state, &browser.settings.agents);
    browser.state.all_tabs().iter().filter(|(space, _)| hidden.contains(&space.id)).map(|(_, tab)| tab.id.clone()).collect()
}

pub fn refresh_hidden(browser: &mut Browser) {
    browser.events.hidden_tabs = hidden_tabs(browser);
    let ceiling = policy::scope_access(&browser.state, &browser.settings.agents, &policy::Scope::Global);
    if let Some(server) = browser.surfaces.server.as_ref() {
        server.set_ceiling(ceiling);
    }
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    refresh_hidden(browser);
    browser.surfaces.known_tabs = browser.state.all_tabs().iter().map(|(_, tab)| tab.id.clone()).collect();
    browser.surfaces.server = server::start(browser, app);
    refresh_hidden(browser);
    leases::sweep(browser, app);
}

pub fn on_quit(browser: &mut Browser, _app: &mut App) {
    server::stop(browser);
}

pub fn track_tabs(browser: &mut Browser) {
    let current = hidden_tabs(browser);
    browser.events.hidden_tabs.extend(current.iter().cloned());
    let now: BTreeSet<String> = browser.state.all_tabs().iter().map(|(_, tab)| tab.id.clone()).collect();
    let created: Vec<String> = now.difference(&browser.surfaces.known_tabs).cloned().collect();
    let closed: Vec<String> = browser.surfaces.known_tabs.difference(&now).cloned().collect();
    for tab in created {
        let owner = browser.state.find_tab(&tab).and_then(|(_, entry)| entry.owner.clone());
        let url = browser.tab_url(&tab);
        browser.events.emit("tab_created", json!({ "tab": tab, "owner": owner, "url": url }));
    }
    for tab in closed {
        browser.agents.forget_tab(&tab);
        browser.surfaces.human.handoffs.retain(|handoff| handoff.tab != tab);
        browser.events.emit("tab_closed", json!({ "tab": tab }));
    }
    browser.surfaces.known_tabs = now;
    browser.events.hidden_tabs = current;
}

pub fn on_event(browser: &mut Browser, app: &mut App, event: &Event) {
    let (kind, webview, url, error) = match event {
        Event::NavigationCommitted { webview, url } => ("navigation", *webview, url, None),
        Event::LoadFinished { webview, url } => ("load", *webview, url, None),
        Event::LoadFailed { webview, url, error } => ("load_failed", *webview, url, Some(error.clone())),
        _ => return,
    };
    track_tabs(browser);
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return;
    };
    let owner = browser.state.find_tab(&tab).and_then(|(_, entry)| entry.owner.clone());
    browser.events.emit(kind, json!({ "tab": tab, "url": url, "owner": owner, "error": error }));
    if kind != "load_failed" {
        human::check_handoff_urls(browser, app);
    }
}

pub fn on_platform(_browser: &mut Browser, _app: &mut App, event: SurfacesEvent) {
    match event {}
}

pub fn chrome_agents(browser: &Browser) -> Value {
    Value::Array(control::agents_json(browser))
}

pub fn chrome_prompts(browser: &Browser) -> Value {
    let mut prompts = crate::commands::browse::prompts::json(&browser.browse.prompts);
    prompts.extend(human::chrome_prompts(browser));
    Value::Array(prompts)
}
