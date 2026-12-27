pub mod batch;
pub mod capture;
pub mod cards;
pub mod common;
pub mod console;
pub mod dev;
pub mod engine;
pub mod envelope;
pub mod form_autofill;
pub mod forms;
pub mod interact;
pub mod mouse;
pub mod passkeys;
pub mod reading;
pub mod regex;
pub mod scripts;
pub mod secrecy;
pub mod session;
pub mod stopped;
pub mod tabs;
pub mod totp;
pub mod vault;
pub mod vault_autofill;
pub mod vault_csv;
pub mod vault_manage;
pub mod vault_prompt;
pub mod vault_queue;
pub mod vault_store;
pub mod waits;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use orbweave_core::Section;
use orbweave_platform::slices::PageEvent;
use orbweave_platform::{App, DialogKind, Event, UserScript, WebViewId, World};
use orbweave_registry::Group;
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::browser::tabs::{OpenTab, may_open, stands_in};
use crate::command::Command;
use crate::commands::browse::prompts::{Answer, Prompt};
use crate::error::{CommandError, ErrorCode};

pub const DIALOG_ASK_TIMEOUT: Duration = Duration::from_secs(30);
pub const DIALOG_HISTORY: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogRule {
    Accept,
    Dismiss,
    Ask,
}

impl DialogRule {
    pub fn parse(text: &str) -> Option<DialogRule> {
        match text {
            "accept" => Some(DialogRule::Accept),
            "dismiss" => Some(DialogRule::Dismiss),
            "ask" => Some(DialogRule::Ask),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DialogRule::Accept => "accept",
            DialogRule::Dismiss => "dismiss",
            DialogRule::Ask => "ask",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogRules {
    pub alert: DialogRule,
    pub confirm: DialogRule,
    pub prompt: DialogRule,
    pub beforeunload: DialogRule,
}

impl Default for DialogRules {
    fn default() -> Self {
        DialogRules { alert: DialogRule::Accept, confirm: DialogRule::Ask, prompt: DialogRule::Ask, beforeunload: DialogRule::Accept }
    }
}

impl DialogRules {
    pub fn rule(&self, kind: DialogKind) -> DialogRule {
        match kind {
            DialogKind::Alert => self.alert,
            DialogKind::Confirm => self.confirm,
            DialogKind::Prompt => self.prompt,
            DialogKind::BeforeUnload => self.beforeunload,
        }
    }

    pub fn to_value(self) -> Value {
        json!({
            "alert": self.alert.as_str(),
            "confirm": self.confirm.as_str(),
            "prompt": self.prompt.as_str(),
            "beforeunload": self.beforeunload.as_str(),
        })
    }
}

pub fn kind_name(kind: DialogKind) -> &'static str {
    match kind {
        DialogKind::Alert => "alert",
        DialogKind::Confirm => "confirm",
        DialogKind::Prompt => "prompt",
        DialogKind::BeforeUnload => "beforeunload",
    }
}

pub struct OpenDialog {
    pub id: u64,
    pub kind: DialogKind,
    pub message: String,
    pub default: Option<String>,
    pub reply: Box<dyn FnOnce(Option<String>)>,
}

#[derive(Default)]
pub struct TabState {
    pub snapshot: Option<u64>,
    pub snapshot_nav: u64,
    pub mark: (u64, u64),
    pub recent: Option<envelope::Marks>,
    pub navigations: u64,
    pub last_navigation: Option<Value>,
    pub dialog: Option<OpenDialog>,
    pub rules: DialogRules,
    pub prompt_text: Option<String>,
    pub dialogs: Vec<Value>,
    pub dialog_count: u64,
    pub popups: Vec<String>,
    pub downloads: Vec<Value>,
    pub chooser: Option<Vec<PathBuf>>,
    pub secrets: Vec<(String, String)>,
    pub scripted: bool,
    pub holds_secret: bool,
    pub http_credential: Option<String>,
    pub handed_over: Option<WebViewId>,
    pub passkey: Option<passkeys::Arm>,
    pub stopped: Option<stopped::Stopped>,
    pub watched: bool,
    pub called: bool,
    pub loaded: bool,
}

pub struct InitScript {
    pub id: String,
    pub source: String,
    pub world: World,
    pub scope: String,
    pub key: String,
    pub agent: Option<String>,
}

pub struct State {
    pub channel: String,
    pub tabs: HashMap<String, TabState>,
    pub calls: HashMap<u64, engine::PendingCall>,
    pub halted: HashMap<String, (std::time::Instant, CommandError)>,
    pub next_call: u64,
    pub next_dialog: u64,
    pub human_tab: Option<String>,
    pub permissions: HashMap<(String, String), bool>,
    pub scripts: Vec<InitScript>,
    pub next_script: u64,
    pub vault_requests: u64,
    pub vault_queue: vault_queue::Queue,
}

impl Default for State {
    fn default() -> Self {
        State {
            channel: format!("ow{:x}", orbweave_sys::random_u64()),
            tabs: HashMap::new(),
            calls: HashMap::new(),
            halted: HashMap::new(),
            next_call: 0,
            next_dialog: 0,
            human_tab: None,
            permissions: HashMap::new(),
            scripts: Vec::new(),
            next_script: 0,
            vault_requests: 0,
            vault_queue: vault_queue::Queue::default(),
        }
    }
}

impl State {
    pub fn tab(&mut self, tab: &str) -> &mut TabState {
        self.tabs.entry(tab.to_owned()).or_default()
    }
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "tab", title: "Tabs", summary: "Open, find, select, show, clone and close tabs" },
        Group { name: "tabs", title: "Tab lists", summary: "List the tabs an agent or the user can see" },
        Group { name: "agent-session", title: "Agent sessions", summary: "Session info, one call page reads and Space choice" },
        Group { name: "page-reading", title: "Page reading", summary: "Snapshots, find, text, markdown and structured data" },
        Group { name: "page-capture", title: "Visual capture", summary: "Screenshots, PDFs, highlights, archives and visual diffs" },
        Group { name: "page-input", title: "Page input", summary: "Click, type, fill, select, scroll, drag and upload" },
        Group { name: "page-forms", title: "Forms", summary: "Describe, fill and submit forms, and keep fill profiles" },
        Group { name: "page-vault", title: "Sign-in and vault", summary: "Credentials from the OS keychain, sign-in and 2FA codes" },
        Group { name: "page-waits", title: "Waiting", summary: "Wait for text, elements, URLs, load states and events" },
        Group { name: "page-console", title: "Console and dialogs", summary: "Console output, page errors, dialogs and permissions" },
        Group { name: "page-batch", title: "Batches", summary: "Run steps in one call, across many tabs, or per list item" },
        Group { name: "page-scripts", title: "Scripts and inspection", summary: "Evaluate scripts, inspectors, metrics and audits" },
    ]
}

pub fn commands() -> Vec<Command> {
    let mut all = Vec::new();
    all.extend(session::commands());
    all.extend(tabs::commands());
    all.extend(reading::commands());
    all.extend(capture::commands());
    all.extend(interact::commands());
    all.extend(mouse::commands());
    all.extend(forms::commands());
    all.extend(vault::commands());
    all.extend(vault_manage::commands());
    all.extend(vault_csv::commands());
    all.extend(cards::commands());
    all.extend(waits::commands());
    all.extend(console::commands());
    all.extend(batch::commands());
    all.extend(dev::commands());
    all
}

pub fn script_applies(script: &InitScript, browser: &Browser, tab: &str) -> bool {
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return false;
    };
    if let Some(agent) = &script.agent {
        let reachable = match entry.owner.as_deref() {
            Some(owner) => owner == agent,
            None => entry.background,
        };
        if !reachable || common::space_access(browser, &space.id) == orbweave_core::AgentAccess::Off {
            return false;
        }
    }
    match script.scope.as_str() {
        "tab" => script.key == tab,
        "space" => script.key == space.id,
        _ => entry.owner.as_deref() == Some(script.key.as_str()),
    }
}

pub fn user_scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    early_scripts(&browser.page.channel, browser.page.scripts.iter().filter(|script| script_applies(script, browser, tab)))
}

fn early_scripts<'a>(channel: &str, added: impl Iterator<Item = &'a InitScript>) -> Vec<UserScript> {
    let stub = UserScript { source: orbweave_engine::page_shim_script(channel), world: World::Page, all_frames: false };
    let start = UserScript { source: orbweave_engine::start_script(), world: World::Agent, all_frames: true };
    [stub, start].into_iter().chain(added.flat_map(|script| init_scripts(channel, script))).collect()
}

pub fn init_scripts(channel: &str, script: &InitScript) -> Vec<UserScript> {
    let in_world = |source: String| UserScript { source, world: script.world, all_frames: false };
    let runtime = (script.world == World::Agent).then(|| in_world(orbweave_engine::load_script(channel)));
    runtime.into_iter().chain([in_world(script.source.clone())]).collect()
}

pub fn on_start(_browser: &mut Browser, _app: &mut App) {}

pub fn person_page(browser: &Browser, tab: &str) -> bool {
    let person = browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.owner.is_none() && !entry.background);
    let handed_over = browser.page.tabs.get(tab).and_then(|state| state.handed_over);
    person && (handed_over.is_none() || handed_over != browser.tabs.webview(tab))
}

fn owned_tab(browser: &Browser, webview: WebViewId) -> Option<(String, Option<String>, String)> {
    let tab = browser.tabs.tab_of(webview)?;
    let (space, entry) = browser.state.find_tab(tab)?;
    (entry.background || entry.owner.is_some()).then(|| (tab.to_owned(), entry.owner.clone(), space.id.clone()))
}

pub fn on_event(browser: &mut Browser, app: &mut App, event: &Event) {
    match event {
        Event::NavigationCommitted { webview, url } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned).filter(|tab| !stands_in(browser, tab)) {
                let state = browser.page.tab(&tab);
                state.navigations += 1;
                state.scripted = false;
                state.holds_secret = false;
                state.loaded = false;
                let called = std::mem::take(&mut state.called);
                state.last_navigation = Some(json!({ "url": url, "state": "committed" }));
                engine::drop_lost_calls(browser, app, &tab, *webview);
                if called {
                    engine::load_ahead(browser, app, &tab, *webview);
                }
            }
        }
        Event::LoadFinished { webview, url } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned).filter(|tab| !stands_in(browser, tab)) {
                browser.page.tab(&tab).last_navigation = Some(json!({ "url": url, "state": "loaded" }));
            }
        }
        Event::LoadFailed { webview, error, .. } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned) {
                browser.page.tab(&tab).last_navigation = Some(json!({ "state": "failed", "error": error }));
            }
        }
        Event::NewWindowRequested { webview, url, .. } => {
            if let Some((tab, owner, space)) = owned_tab(browser, *webview)
                && may_open(&browser.tab_url(&tab), url)
            {
                open_popup(browser, app, &tab, owner, space, url);
            }
        }
        Event::DownloadStarted { webview, id, url, suggested_name } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned) {
                let download = format!("d{id}");
                browser.page.tab(&tab).downloads.push(json!({ "id": download, "name": suggested_name, "url": url }));
                if browser.tabs.live(&tab).is_some_and(|live| live.arriving) {
                    browser.page.tab(&tab).last_navigation = Some(json!({ "url": url, "state": "download", "download": download }));
                    crate::browser::tabs::became_download(browser, app, &tab);
                }
            }
        }
        Event::WebProcessTerminated { webview } => stopped::ended(browser, app, *webview),
        Event::WebProcessUnresponsive { webview } => stopped::unresponsive(browser, app, *webview),
        _ => {}
    }
    let known: Vec<String> = browser.page.tabs.keys().filter(|tab| browser.state.find_tab(tab).is_none()).cloned().collect();
    for tab in known {
        browser.page.tabs.remove(&tab);
        browser.page.halted.remove(&tab);
    }
}

fn open_popup(browser: &mut Browser, app: &mut App, opener: &str, owner: Option<String>, space: String, url: &str) {
    let request =
        OpenTab { url: url.to_owned(), space: Some(space), background: true, owner: owner.clone(), section: Some(Section::Today) };
    let Ok(tab) = browser.open_tab(app, request) else {
        return;
    };
    if let Some(agent) = &owner {
        let current = browser.agents.get(agent).and_then(|session| session.current_tab.clone());
        browser.agents.adopt_tab(agent, &tab);
        browser.agents.session(agent).current_tab = current;
    }
    inherit_secrets(browser, opener, &tab);
    browser.page.tab(opener).popups.push(tab.clone());
    browser.events.emit("popup", json!({ "tab": tab, "opener": opener, "url": url }));
}

pub fn inherit_secrets(browser: &mut Browser, from: &str, to: &str) {
    let secrets = browser.page.tabs.get(from).map(|state| state.secrets.clone()).unwrap_or_default();
    if !secrets.is_empty() {
        let target = &mut browser.page.tab(to).secrets;
        for secret in secrets {
            if !target.contains(&secret) {
                target.push(secret);
            }
        }
        target.sort_by_key(|(known, _)| std::cmp::Reverse(known.len()));
    }
}

pub fn on_platform(browser: &mut Browser, app: &mut App, event: PageEvent) {
    match event {
        PageEvent::HttpAuth(challenge) => vault::answer_challenge(browser, app, challenge),
    }
}

pub fn dialog_blocks(browser: &Browser, tab: &str) -> Option<CommandError> {
    if let Some(dialog) = browser.page.tabs.get(tab).and_then(|state| state.dialog.as_ref()) {
        return Some(
            CommandError::new(ErrorCode::DialogOpen, format!("{} {:?}", kind_name(dialog.kind), dialog.message))
                .with_hint(format!("dialog_handle --tab {tab} accept or dismiss")),
        );
    }
    let prompt = user_dialog(browser, tab)?;
    Some(
        CommandError::new(ErrorCode::DialogOpen, format!("{} {:?}", prompt.kind, prompt.message))
            .with_hint(format!("permission_respond {} --allow or --no-allow", prompt.id)),
    )
}

fn user_dialog<'a>(browser: &'a Browser, tab: &str) -> Option<&'a Prompt> {
    browser.browse.prompts.open.iter().find(|prompt| prompt.tab == tab && matches!(prompt.answer, Answer::Dialog(_)))
}

pub fn on_user_dialog(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(error) = dialog_blocks(browser, tab) else {
        return;
    };
    let Some(prompt) = user_dialog(browser, tab) else {
        return;
    };
    let entry = json!({
        "kind": prompt.kind,
        "message": prompt.message,
        "policy": "ask",
        "result": "open",
        "prompt": prompt.id,
        "at": orbweave_sys::now_ms(),
    });
    let state = browser.page.tab(tab);
    state.dialog_count += 1;
    state.dialogs.push(entry);
    trim(&mut state.dialogs);
    engine::fail_calls(browser, app, tab, &error);
}

pub fn on_permission(browser: &mut Browser, _app: &mut App, webview: WebViewId, origin: &str, kind: &str, reply: Box<dyn FnOnce(bool)>) {
    let tab = browser.tabs.tab_of(webview).map(str::to_owned);
    let host = orbweave_core::origin_host(origin).to_owned();
    let granted = browser.page.permissions.get(&(host.clone(), kind.to_owned())).copied().unwrap_or(false);
    browser.events.emit("permission.requested", json!({ "tab": tab, "origin": origin, "permission": kind, "granted": granted }));
    reply(granted);
}

fn answer(rule: DialogRule, kind: DialogKind, default: Option<String>, prompt_text: Option<String>) -> Option<String> {
    match (rule, kind) {
        (DialogRule::Dismiss, _) => None,
        (_, DialogKind::Prompt) => Some(prompt_text.or(default).unwrap_or_default()),
        _ => Some(String::new()),
    }
}

pub fn on_dialog(
    browser: &mut Browser,
    app: &mut App,
    webview: WebViewId,
    kind: DialogKind,
    message: &str,
    default: Option<String>,
    reply: Box<dyn FnOnce(Option<String>)>,
) {
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return reply(None);
    };
    browser.page.next_dialog += 1;
    let id = browser.page.next_dialog;
    let state = browser.page.tab(&tab);
    let rule = state.rules.rule(kind);
    state.dialog_count += 1;
    let mut entry = json!({ "kind": kind_name(kind), "message": message, "policy": rule.as_str(), "at": orbweave_sys::now_ms() });
    if rule != DialogRule::Ask {
        let result = answer(rule, kind, default.clone(), state.prompt_text.clone());
        entry["result"] = json!(if result.is_some() { "accepted" } else { "dismissed" });
        state.dialogs.push(entry.clone());
        trim(&mut state.dialogs);
        browser.events.emit("dialog", json!({ "tab": tab, "dialog": entry }));
        return reply(result);
    }
    entry["result"] = json!("open");
    state.dialogs.push(entry.clone());
    trim(&mut state.dialogs);
    state.dialog = Some(OpenDialog { id, kind, message: message.to_owned(), default, reply });
    browser.events.emit("dialog", json!({ "tab": tab, "dialog": entry }));
    if let Some(error) = dialog_blocks(browser, &tab) {
        engine::fail_calls(browser, app, &tab, &error);
    }
    browser.timers.after(
        DIALOG_ASK_TIMEOUT,
        Box::new(move |browser, _app| {
            let open = browser.page.tabs.get(&tab).and_then(|state| state.dialog.as_ref()).is_some_and(|dialog| dialog.id == id);
            if open {
                resolve_dialog(browser, &tab, false, None);
            }
        }),
    );
}

fn trim(list: &mut Vec<Value>) {
    while list.len() > DIALOG_HISTORY {
        list.remove(0);
    }
}

pub fn resolve_dialog(browser: &mut Browser, tab: &str, accept: bool, text: Option<String>) -> Option<Value> {
    let state = browser.page.tabs.get_mut(tab)?;
    let dialog = state.dialog.take()?;
    let result = if accept { answer(DialogRule::Accept, dialog.kind, dialog.default.clone(), text) } else { None };
    if let Some(last) = state.dialogs.iter_mut().rev().find(|entry| entry["result"] == "open") {
        last["result"] = json!(if accept { "accepted" } else { "dismissed" });
    }
    (dialog.reply)(result);
    let summary = json!({ "kind": kind_name(dialog.kind), "message": dialog.message, "accepted": accept });
    browser.events.emit("dialog.handled", json!({ "tab": tab, "dialog": summary }));
    Some(summary)
}

pub fn on_file_chooser(browser: &mut Browser, _app: &mut App, webview: WebViewId, multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return reply(Vec::new());
    };
    let mut paths = browser.page.tab(&tab).chooser.take().unwrap_or_default();
    if !multiple {
        paths.truncate(1);
    }
    let names: Vec<String> = paths.iter().map(|path| path.display().to_string()).collect();
    browser.events.emit("file_chooser", json!({ "tab": tab, "files": names }));
    reply(paths);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_isolated_init_scripts_bring_the_runtime_into_every_page() {
        let script =
            |world| InitScript { id: "is1".into(), source: "added()".into(), world, scope: "tab".into(), key: "t1".into(), agent: None };
        let runtime = orbweave_engine::load_script("ow-1");
        let sources = |world| early_scripts("ow-1", [script(world)].iter()).into_iter().map(|script| script.source).collect::<Vec<_>>();
        assert!(early_scripts("ow-1", [].iter()).iter().all(|script| script.source.len() < runtime.len() / 10));
        assert_eq!(sources(World::Page)[2..], ["added()"]);
        assert_eq!(sources(World::Agent)[2..], [runtime, "added()".into()]);
    }

    #[test]
    fn default_dialog_rules_follow_the_agent_tab_policy() {
        let rules = DialogRules::default();
        assert_eq!(rules.rule(DialogKind::Alert), DialogRule::Accept);
        assert_eq!(rules.rule(DialogKind::Confirm), DialogRule::Ask);
        assert_eq!(rules.rule(DialogKind::Prompt), DialogRule::Ask);
        assert_eq!(rules.rule(DialogKind::BeforeUnload), DialogRule::Accept);
        assert_eq!(DialogRule::parse("dismiss"), Some(DialogRule::Dismiss));
        assert_eq!(DialogRule::parse("maybe"), None);
    }

    #[test]
    fn dialog_answers_follow_the_rule() {
        assert_eq!(answer(DialogRule::Dismiss, DialogKind::Confirm, None, None), None);
        assert_eq!(answer(DialogRule::Accept, DialogKind::Confirm, None, None), Some(String::new()));
        assert_eq!(answer(DialogRule::Accept, DialogKind::Prompt, Some("d".into()), None), Some("d".into()));
        assert_eq!(answer(DialogRule::Accept, DialogKind::Prompt, Some("d".into()), Some("t".into())), Some("t".into()));
    }

    #[test]
    fn the_channel_is_random_per_launch() {
        assert_ne!(State::default().channel, State::default().channel);
        assert!(State::default().channel.starts_with("ow"));
    }

    #[test]
    fn every_page_command_belongs_to_a_page_group() {
        let names: Vec<&str> = groups().iter().map(|group| group.name).collect();
        let commands = commands();
        assert_eq!(commands.len(), 85);
        for command in &commands {
            assert!(names.contains(&command.spec.group), "{} uses group {}", command.spec.id, command.spec.group);
        }
    }
}
