pub mod bounce;
pub mod dangerous;
pub mod downloads;
pub mod emulate;
pub mod forget;
pub mod headless;
pub mod js;
pub mod jsonpath;
pub mod macros;
pub mod netlog;
pub mod network;
pub mod record;
pub mod rules;
pub mod shields;
pub mod storage;
pub mod trace;
pub mod util;
pub mod watch;
pub mod yaml;

use std::collections::{HashMap, HashSet};

use orbweave_platform::slices::EnvEvent;
use orbweave_platform::slices::env::NativeEmulation;
use orbweave_platform::{App, Event, UserScript, WebViewId, World};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Group, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::command::{Caller, Command};
use crate::commands::browse::util::{MAX_TITLE, clipped};
use crate::commands::page::scripts;

pub const AGENT_HANDLER: &str = "agent";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Route {
    pub id: String,
    pub pattern: String,
    pub method: Option<String>,
    pub response: Value,
    pub abort: bool,
    pub site: Option<String>,
    pub space: String,
    pub by: Option<Caller>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TabConfig {
    pub bodies: bool,
    pub max_body: u64,
    pub types: Vec<String>,
    pub routes: Vec<Route>,
    pub latency: u64,
    pub offline: bool,
    pub emulation: Option<Value>,
    pub native: NativeEmulation,
    pub viewport: Option<(f64, f64)>,
    pub zoom: Option<f64>,
}

impl TabConfig {
    pub fn page_value(&self) -> Value {
        let routes: Vec<Value> = self
            .routes
            .iter()
            .map(|route| json!({ "pattern": route.pattern, "method": route.method, "response": route.response, "abort": route.abort, "site": route.site }))
            .collect();
        json!({
            "bodies": self.bodies,
            "maxBody": if self.max_body == 0 { 65_536 } else { self.max_body },
            "types": self.types,
            "routes": routes,
            "latency": self.latency,
            "offline": self.offline,
            "emulation": self.emulation,
        })
    }

    pub fn is_default(&self) -> bool {
        *self == TabConfig::default()
    }
}

#[derive(Debug)]
pub struct State {
    pub channel: String,
    pub netlog: netlog::NetLog,
    pub configs: HashMap<String, TabConfig>,
    pub rules: Vec<rules::BlockRule>,
    pub next_id: u64,
    pub downloads: downloads::Downloads,
    pub recordings: record::Recordings,
    pub demo: record::Demo,
    pub trace: trace::Tracing,
    pub macros: macros::Recording,
    pub watchers: watch::Watchers,
    pub configured: HashSet<WebViewId>,
    pub forks: HashMap<String, String>,
    pub signed_in: HashSet<String>,
    pub shields: shields::Shields,
    pub bounces: bounce::Bounces,
    pub forget: forget::Forget,
    pub warnings: dangerous::Warnings,
}

impl Default for State {
    fn default() -> Self {
        State {
            channel: format!("ow-env-{:016x}", orbweave_sys::random_u64()),
            netlog: netlog::NetLog::default(),
            configs: HashMap::new(),
            rules: Vec::new(),
            next_id: 0,
            downloads: downloads::Downloads::default(),
            recordings: record::Recordings::default(),
            demo: record::Demo::default(),
            trace: trace::Tracing::default(),
            macros: macros::Recording::default(),
            watchers: watch::Watchers::default(),
            configured: HashSet::new(),
            forks: HashMap::new(),
            signed_in: HashSet::new(),
            shields: shields::Shields::default(),
            bounces: bounce::Bounces::default(),
            forget: forget::Forget::default(),
            warnings: dangerous::Warnings::default(),
        }
    }
}

impl State {
    pub fn next(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "network", title: "Network", summary: "Inspect, block, mock and replay the requests a tab makes" },
        Group { name: "files", title: "Downloads and files", summary: "Wait for downloads and read the files agents saved" },
        Group { name: "storage", title: "Cookies and storage", summary: "Read and move cookies, web storage and sessions between Spaces" },
        Group { name: "emulation", title: "Emulation", summary: "Change viewport, color scheme, locale and other page conditions" },
        Group { name: "recording", title: "Recording", summary: "Record demo videos, GIFs and step traces of agent tabs" },
        Group { name: "macros", title: "Macros", summary: "Record flows from human actions and replay them as agents" },
        Group { name: "watchers", title: "Watchers", summary: "Watch pages for changes and get notified" },
    ]
}

pub fn commands() -> Vec<Command> {
    let mut all = Vec::new();
    all.extend(network::commands());
    all.extend(downloads::commands());
    all.extend(storage::commands());
    all.extend(emulate::commands());
    all.extend(record::commands());
    all.extend(trace::commands());
    all.extend(macros::commands());
    all.extend(watch::commands());
    all.extend(shields::commands());
    all.extend(forget::commands());
    all
}

#[allow(clippy::too_many_arguments)]
pub fn spec(
    id: &'static str,
    title: &'static str,
    summary: &'static str,
    when_to_use: &'static str,
    group: &'static str,
    cli: &'static [&'static str],
    positionals: &'static [&'static str],
    params: Vec<Field>,
    output: Shape,
    permission: Permission,
    effects: Effects,
    examples: &'static [Example],
) -> CommandSpec {
    CommandSpec {
        id,
        title,
        summary,
        when_to_use,
        group,
        cli,
        positionals,
        params,
        output,
        permission,
        effects,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples,
    }
}

pub fn tab_param() -> Field {
    Field::optional("tab", "Tab id; defaults to the caller's current tab", Shape::string())
}

pub fn ok_output() -> Shape {
    Shape::object(vec![Field::required("ok", "The change was applied", Shape::Bool)])
}

pub fn captures_inputs(browser: &Browser, tab: &str) -> bool {
    browser.env.macros.session.as_ref().is_some_and(|session| session.tab == tab)
        || browser.env.recordings.items.values().any(|recording| recording.tab == tab && !recording.stopping)
}

fn page_menu(browser: &Browser, tab: &str) -> js::PageMenu {
    use crate::commands::browse::context;
    let person = browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.owner.is_none() && !entry.background);
    js::PageMenu { pointer: person && context::enabled(browser), key: person && context::KEY_NEEDS_HELP }
}

fn page_settings(browser: &Browser, tab: &str) -> Value {
    let mut config = browser.env.configs.get(tab).cloned().unwrap_or_default();
    let space = util::space_of_tab(browser, tab).unwrap_or_default();
    config.routes.retain(|route| {
        let still = |caller| scripts::still_allowed(browser, caller, (route.site.as_deref(), &route.space), &space);
        route.abort || route.by.as_ref().is_none_or(still)
    });
    config.page_value()
}

pub fn user_scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    let channel = &browser.env.channel;
    vec![
        UserScript { source: js::page_script(channel, &page_settings(browser, tab)), world: World::Page, all_frames: true },
        UserScript {
            source: js::agent_script(channel, AGENT_HANDLER, captures_inputs(browser, tab), page_menu(browser, tab)),
            world: World::Agent,
            all_frames: true,
        },
    ]
}

pub fn tab_scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    if browser.built_in_page(tab).is_some() {
        return Vec::new();
    }
    let mut scripts = crate::commands::page::user_scripts(browser, tab);
    scripts.extend(user_scripts(browser, tab));
    scripts.extend(crate::commands::browse::engines::boost_scripts(&browser.settings));
    scripts.extend(shields::page_scripts(&browser.settings, &util::space_of_tab(browser, tab).unwrap_or_default()));
    scripts.extend(shields::list_scripts(browser));
    scripts.extend(crate::commands::page::secrecy::hand_scripts(browser, tab));
    scripts.extend(crate::commands::page::vault_prompt::scripts(browser, tab));
    scripts.extend(crate::commands::page::vault_autofill::scripts(browser, tab));
    scripts.extend(crate::commands::page::passkeys::scripts(browser, tab));
    scripts
}

pub fn push_config(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(webview) = browser.tabs.webview(tab) else {
        return;
    };
    app.env_replace_scripts(webview, tab_scripts(browser, tab));
    let live = js::live_script(&browser.env.channel, captures_inputs(browser, tab), page_menu(browser, tab), &page_settings(browser, tab));
    util::eval(app, webview, World::Agent, &live, Box::new(|_, _, _| {}));
}

fn download_directory(browser: &Browser, tab: &str) -> Option<std::path::PathBuf> {
    match browser.state.find_tab(tab).map(|(_, entry)| (entry.owner.as_deref(), entry.background)) {
        Some((Some(agent), _)) => Some(util::agent_folder(browser, Some(agent))),
        Some((None, true)) => Some(util::agent_folder(browser, Some("background"))),
        _ => std::env::var_os(util::DOWNLOADS_ENV)
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| util::folder_setting(browser.settings.general.downloads_dir.as_deref())),
    }
}

pub fn refresh_download_directories(browser: &Browser, app: &mut App) {
    orbweave_platform::slices::browse::set_ask_where_to_save(browser.settings.general.ask_where_to_save);
    for tab in browser.tabs.live_ids() {
        if let Some(webview) = browser.tabs.webview(&tab) {
            app.env_set_download_directory(webview, download_directory(browser, &tab));
        }
    }
}

pub fn on_webview(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId) {
    browser.env.configured.insert(webview);
    orbweave_platform::slices::browse::set_ask_where_to_save(browser.settings.general.ask_where_to_save);
    app.env_set_download_directory(webview, download_directory(browser, tab));

    if let Some(config) = browser.env.configs.get(tab).cloned() {
        let _ = app.env_emulate(webview, &config.native);
        if let Some((width, height)) = config.viewport {
            app.set_frame(webview, orbweave_platform::Rect::new(0.0, 0.0, width, height));
        }
        if let Some(zoom) = config.zoom {
            app.set_zoom(webview, zoom);
        }
    }
    network::refresh_rules(browser, app, tab, None);
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    watch::on_start(browser, app);
    shields::on_start(browser, app);
    shields::load_dangerous(browser, app);
    shields::check_hourly(browser);
    forget::on_start(browser);
    bounce::on_start(browser, app);
}

fn on_message(browser: &mut Browser, app: &mut App, webview: WebViewId, json: &str) {
    if !json.contains("\"ow\":\"env\"") {
        return;
    }
    let Ok(mut record) = serde_json::from_str::<Value>(json) else {
        return;
    };
    if record.get("ow").and_then(Value::as_str) != Some("env") {
        return;
    }
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return;
    };
    if !matches!(record.get("k").and_then(Value::as_str), Some("login" | "autofill"))
        && let Some(state) = browser.page.tabs.get(&tab)
    {
        crate::commands::page::engine::redact(&mut record, &state.secrets);
    }
    match record.get("k").and_then(Value::as_str) {
        Some("input") => {
            record::on_input(browser, app, &tab, &record);
            macros::on_input(browser, &tab, &record);
        }
        Some("hand") => crate::commands::page::secrecy::note_sign_in(browser, &tab),
        Some("login") => crate::commands::page::vault_prompt::on_record(browser, app, &tab, webview, &record),
        Some("autofill") => crate::commands::page::vault_autofill::on_record(browser, app, &tab, webview, &record),
        Some("passkey") => crate::commands::page::passkeys::on_record(browser, app, &tab, webview, &record),
        Some("translate") => crate::commands::browse::translate::more_text(browser, app, &tab),
        Some("menu") => crate::commands::browse::context::open(browser, app, &tab, webview, &record),
        Some("req" | "res" | "fail" | "body" | "ws" | "timing") => {
            let space = util::space_of_tab(browser, &tab).unwrap_or_default();
            let owner = util::owner_of_tab(browser, &tab);
            browser.env.netlog.record(&tab, &space, owner.as_deref(), &record);
            if record.get("k").and_then(Value::as_str) == Some("fail") {
                let error = record.get("error").and_then(Value::as_str).map(|error| clipped(error, MAX_TITLE));
                browser.events.emit("request_failed", json!({ "tab": tab, "error": error }));
            }
        }
        _ => {}
    }
}

pub fn on_event(browser: &mut Browser, app: &mut App, event: &Event) {
    match event {
        Event::AgentMessage { webview, json } => on_message(browser, app, *webview, json),
        Event::DownloadStarted { .. } | Event::DownloadProgress { .. } | Event::DownloadFinished { .. } => {
            downloads::on_event(browser, app, event)
        }
        Event::LoadFinished { webview, url } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned) {
                record::on_navigation(browser, &tab, url);
                macros::on_navigation(browser, &tab, url);
            }
        }
        Event::NavigationCommitted { webview, url } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned) {
                shields::on_navigation(browser, app, &tab, url);
                forget::on_navigation(browser, &tab, url);
                bounce::on_arrival(browser, app, &tab, url);
            }
        }
        Event::NavigationStarted { webview, url } | Event::UrlChanged { webview, url } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned) {
                bounce::on_address(browser, &tab, url);
            }
        }
        _ => {}
    }
}

pub fn on_platform(browser: &mut Browser, app: &mut App, event: EnvEvent) {
    match event {
        EnvEvent::DangerousSite { webview, url } => dangerous::blocked(browser, app, webview, &url),
        EnvEvent::BadCertificate { webview, url, faults } => dangerous::distrusted(browser, app, webview, &url, faults),
        EnvEvent::DocumentResponse { webview, response } => {
            if let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) {
                let space = util::space_of_tab(browser, &tab).unwrap_or_default();
                let owner = util::owner_of_tab(browser, &tab);
                browser.env.netlog.document(
                    &tab,
                    &space,
                    owner.as_deref(),
                    &response.url,
                    response.status,
                    &response.mime,
                    response.headers,
                    response.length,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Catalogue;

    #[test]
    fn every_env_command_is_in_the_catalogue_with_its_permission() {
        let expected = [
            ("api.discover", Permission::Read),
            ("block", Permission::Manage),
            ("caption", Permission::Interact),
            ("cookies.delete", Permission::Sensitive),
            ("cookies.get", Permission::Sensitive),
            ("cookies.set", Permission::Sensitive),
            ("demo.mode", Permission::Manage),
            ("download.cancel", Permission::Manage),
            ("download.wait", Permission::Read),
            ("downloads.keep", Permission::Sensitive),
            ("downloads.list", Permission::Read),
            ("emulate", Permission::Manage),
            ("fetch", Permission::Sensitive),
            ("file.read", Permission::Read),
            ("har.export", Permission::Read),
            ("indexeddb.dump", Permission::Sensitive),
            ("macro.delete", Permission::Manage),
            ("macro.list", Permission::Read),
            ("macro.record.start", Permission::Manage),
            ("macro.record.stop", Permission::Manage),
            ("macro.run", Permission::Interact),
            ("macro.save", Permission::Manage),
            ("marker", Permission::Interact),
            ("network.capture", Permission::Manage),
            ("network.get", Permission::Read),
            ("network.log", Permission::Read),
            ("record.start", Permission::Sensitive),
            ("record.stop", Permission::Read),
            ("route", Permission::Manage),
            ("session.fork", Permission::Sensitive),
            ("storage.get", Permission::Sensitive),
            ("shields.forget", Permission::Sensitive),
            ("shields.site", Permission::Sensitive),
            ("shields.status", Permission::Read),
            ("shields.update", Permission::Manage),
            ("storage.set", Permission::Sensitive),
            ("storage.state.export", Permission::Sensitive),
            ("storage.state.import", Permission::Sensitive),
            ("throttle", Permission::Manage),
            ("trace.start", Permission::Sensitive),
            ("trace.stop", Permission::Read),
            ("viewport.set", Permission::Interact),
            ("watch.create", Permission::Manage),
            ("watch.delete", Permission::Manage),
            ("watch.list", Permission::Read),
        ];
        let ids: Vec<&str> = commands().iter().map(|command| command.spec.id).collect();
        assert_eq!(ids.len(), expected.len());
        let catalogue = Catalogue::load();
        for (id, permission) in expected {
            let spec = catalogue.registry.get(id).unwrap_or_else(|| panic!("{id} is missing"));
            assert_eq!(spec.permission, permission, "{id}");
            assert_eq!(spec.cli.join("."), id, "{id}");
        }
    }

    #[test]
    fn user_scripts_carry_the_shim_and_bridge() {
        let config = TabConfig { bodies: true, ..TabConfig::default() };
        assert!(!config.is_default());
        assert_eq!(config.page_value()["bodies"], true);
        assert_eq!(TabConfig::default().page_value()["maxBody"], 65_536);
    }
}
