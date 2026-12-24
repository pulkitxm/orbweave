use std::collections::BTreeSet;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbweave_platform::{App, Proxy};
use orbweave_update::apply::{self, EarlyGuard};
use orbweave_update::commands::{self as update_commands, APPLY, CHECK, DOWNLOAD, EVENT, ROLLBACK, SETTINGS_GET, SETTINGS_SET, STATUS};
use orbweave_update::download::SystemTransport;
use orbweave_update::schedule::OsRandom;
use orbweave_update::service::{Config, Core, Host, Status, SystemClock, SystemNetwork, Updater};
use orbweave_update::source::{self, SystemProbe};
use orbweave_update::state::Store;
use orbweave_update::time::Timestamp;
use orbweave_update::{Running, base_url, keys};
use serde_json::{Value, json};

use super::field;
use super::jobs::background;
use crate::browser::{self, Browser};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Failure};

pub const HEALTHY_AFTER: Duration = Duration::from_secs(30);
pub const QUIT_AFTER_APPLY: Duration = Duration::from_millis(400);
pub const AFTER_UPDATE_FLAG: &str = "--after-update";
pub const ROLLED_BACK_FLAG: &str = "--update-rolled-back";
const WAIT_FOR_PREVIOUS: Duration = Duration::from_secs(30);

static ROLLED_BACK: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub struct Wiring {
    pub updater: Option<Arc<Updater>>,
    pub status: Option<Value>,
    busy: Arc<Mutex<BTreeSet<String>>>,
}

struct BrowserHost {
    proxy: Mutex<Proxy>,
    busy: Arc<Mutex<BTreeSet<String>>>,
}

impl Host for BrowserHost {
    fn agents_busy(&self, caller: Option<&str>) -> bool {
        let busy = self.busy.lock().map(|set| set.clone()).unwrap_or_default();
        others_busy(&busy, caller)
    }

    fn emit(&self, status: &Status) {
        let value = status.to_value();
        let Ok(proxy) = self.proxy.lock() else {
            return;
        };
        proxy.send(Box::new(move |app| {
            browser::with(app, move |browser, _app| {
                browser.data.update.status = Some(value.clone());
                browser.events.emit(EVENT, value);
                browser.windows.mark_dirty();
            });
        }));
    }
}

pub fn others_busy(busy: &BTreeSet<String>, caller: Option<&str>) -> bool {
    busy.iter().any(|agent| Some(agent.as_str()) != caller)
}

pub fn take_launch_flags(args: Vec<String>) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut words = args.into_iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            AFTER_UPDATE_FLAG => {
                if let Some(pid) = words.next().and_then(|pid| pid.parse::<u32>().ok()) {
                    wait_for_exit(pid);
                }
            }
            ROLLED_BACK_FLAG => ROLLED_BACK.store(true, Ordering::Relaxed),
            _ => kept.push(word),
        }
    }
    kept
}

fn wait_for_exit(pid: u32) {
    let started = std::time::Instant::now();
    while orbweave_net::endpoint::process_alive(pid) && started.elapsed() < WAIT_FOR_PREVIOUS {
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn early_guard() -> Option<ExitCode> {
    let store = Store::in_data_dir();
    let transaction = apply::read_transaction(&store);
    match apply::early_guard(&store) {
        EarlyGuard::Continue => None,
        EarlyGuard::RolledBack { to_version, .. } => {
            eprintln!("orbweave: the update did not start cleanly; rolled back to {to_version}");
            if let Some(transaction) = transaction {
                let _ = apply::relaunch(&transaction.installed_path, transaction.layout, orbweave_sys::process::current_pid(), true);
            }
            Some(ExitCode::SUCCESS)
        }
        EarlyGuard::RollbackFailed(error) => {
            eprintln!("orbweave: rolling back a failed update did not work: {error}");
            None
        }
    }
}

fn core() -> Core {
    let config = Config {
        store: Store::in_data_dir(),
        base_url: base_url(),
        keys: keys::embedded().to_vec(),
        running: Running::current(),
        install: source::detect(&SystemProbe { build_source: option_env!("ORBWEAVE_INSTALL_SOURCE").map(str::to_owned) }),
        os_version: orbweave_sys::process::os_version(),
    };
    Core::new(config, Arc::new(SystemTransport), Box::new(SystemClock), Box::new(OsRandom), Box::new(SystemNetwork))
}

pub fn on_start(browser: &mut Browser, _app: &mut App) {
    let busy = browser.data.update.busy.clone();
    let host = Arc::new(BrowserHost { proxy: Mutex::new(browser.proxy()), busy });
    browser.data.update.updater = Some(Arc::new(Updater::start(core(), host)));
    if ROLLED_BACK.load(Ordering::Relaxed) {
        browser.events.emit("update.rolled_back", json!({}));
    }
    browser.timers.after(
        HEALTHY_AFTER,
        Box::new(|browser, _app| {
            background(browser, "update-healthy", || apply::mark_healthy(&Store::in_data_dir()).is_ok(), |_browser, _app, _| {});
        }),
    );
}

pub fn busy_agents(browser: &Browser) -> BTreeSet<String> {
    let mut busy: BTreeSet<String> = browser.state.all_tabs().iter().filter_map(|(_, tab)| tab.owner.clone()).collect();
    busy.extend(
        browser.agents.ids().filter(|agent| browser.agents.get(agent).is_some_and(|session| !session.tabs.is_empty())).map(str::to_owned),
    );
    busy
}

pub fn refresh_busy(browser: &mut Browser) {
    let busy = busy_agents(browser);
    if let Ok(mut shared) = browser.data.update.busy.lock()
        && *shared != busy
    {
        *shared = busy;
    }
}

pub fn commands() -> Vec<Command> {
    update_commands::specs()
        .into_iter()
        .filter_map(|spec| {
            let handler: crate::command::Handler = match spec.id {
                STATUS => status,
                CHECK => check,
                DOWNLOAD => download,
                APPLY => apply_update,
                ROLLBACK => rollback,
                SETTINGS_GET => settings_get,
                SETTINGS_SET => settings_set,
                _ => return None,
            };
            let text: crate::command::TextFormat = match spec.id {
                APPLY | ROLLBACK => applied_line,
                SETTINGS_GET | SETTINGS_SET => settings_line,
                _ => status_line,
            };
            Some(Command::new(spec, handler).with_text(text))
        })
        .collect()
}

fn failure(message: String) -> Failure {
    let (code, text) = match message.split_once(": ") {
        Some(("busy", rest)) => (ErrorCode::LeaseConflict, rest.to_owned()),
        Some(("managed", rest)) => (ErrorCode::UnsupportedOnPlatform, rest.to_owned()),
        Some(("network" | "http_status" | "rate_limited", rest)) => (ErrorCode::Timeout, rest.to_owned()),
        _ if message.contains("expects") || message.contains("must be") || message.contains("is not an update command") => {
            return Failure::Usage(message);
        }
        _ => (ErrorCode::NotActionable, message.clone()),
    };
    Failure::Command(CommandError::new(code, if text.is_empty() { message } else { text }).with_hint("update_status"))
}

fn forward(ctx: &mut Ctx<'_>, id: &'static str, args: Value, responder: Responder) {
    refresh_busy(ctx.browser);
    let Some(updater) = ctx.browser.data.update.updater.clone() else {
        return responder.fail(CommandError::unsupported("the updater is not running").with_hint("update_status"));
    };
    let caller = ctx.caller.agent_id().map(str::to_owned);
    background(
        ctx.browser,
        "update",
        move || update_commands::handle_as(&updater, id, args, caller.as_deref()),
        move |browser, _app, result| match result {
            Ok(value) => {
                let leaving = matches!(id, APPLY | ROLLBACK)
                    && (value.get("applying").and_then(Value::as_bool) == Some(true)
                        || value.get("rolling_back").and_then(Value::as_bool) == Some(true));
                responder.ok(value);
                if leaving {
                    browser.timers.after(QUIT_AFTER_APPLY, Box::new(|browser, app| browser.quit(app)));
                }
            }
            Err(message) => responder.send(Err(failure(message))),
        },
    );
}

fn status(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, STATUS, args, responder);
}

fn check(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, CHECK, args, responder);
}

fn download(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, DOWNLOAD, args, responder);
}

fn apply_update(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, APPLY, args, responder);
}

fn rollback(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, ROLLBACK, args, responder);
}

fn settings_get(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, SETTINGS_GET, args, responder);
}

fn settings_set(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    forward(ctx, SETTINGS_SET, args, responder);
}

pub fn status_line(value: &Value) -> String {
    let current = value.get("current").map(|current| field(current, "version").to_owned()).unwrap_or_default();
    let mut line = format!("{} {} ({})", field(value, "state"), current, field(value, "channel"));
    if let Some(available) = value.get("available").filter(|v| !v.is_null()) {
        line.push_str(&format!(", {} available", field(available, "version")));
    }
    if let Some(reason) = value.get("blocked_reason").and_then(Value::as_str) {
        line.push_str(&format!(", blocked: {reason}"));
    }
    if let Some(error) = value.get("error").filter(|v| !v.is_null()) {
        line.push_str(&format!(", error {}: {}", field(error, "code"), field(error, "message")));
    }
    line
}

pub fn settings_line(value: &Value) -> String {
    format!("channel {} automatic {}", field(value, "channel"), value.get("automatic").and_then(Value::as_bool).unwrap_or(false))
}

pub fn applied_line(value: &Value) -> String {
    format!("ok relaunching into {}", field(value, "to_version"))
}

pub fn pill(status: Option<&Value>) -> Value {
    let Some(status) = status else {
        return Value::Null;
    };
    let state = field(status, "state");
    let offer = status.get("available").filter(|v| !v.is_null());
    let flag = |key: &str| offer.and_then(|o| o.get(key)).and_then(Value::as_bool) == Some(true);
    let managed = status.get("install").and_then(|i| i.get("self_update")).and_then(Value::as_bool) == Some(false);
    let outdated = status.get("outdated").and_then(Value::as_bool) == Some(true);
    let ready_since = status.get("ready_since").and_then(Value::as_str).and_then(Timestamp::parse).map(|at| at.secs());
    let (label, tone, command) = match state {
        "ready" if flag("required") => ("Update required, relaunch", "red", "update.apply"),
        "ready" if flag("critical") => ("Critical update, relaunch", "red", "update.apply"),
        "ready" => {
            let age_days = ready_since.map_or(0, |since| (orbweave_sys::now_ms() / 1000 - since) / 86_400);
            (
                "Update ready, relaunch",
                if age_days >= 7 {
                    "red"
                } else if age_days >= 2 {
                    "amber"
                } else {
                    "neutral"
                },
                "update.apply",
            )
        }
        "available" if managed => ("Update available", "neutral", "settings.show"),
        _ if outdated => ("Orbweave is out of date", "amber", "settings.show"),
        _ => return Value::Null,
    };
    json!({ "label": label, "tone": tone, "command": command })
}

pub fn chrome_state(browser: &Browser) -> Value {
    let status = browser.data.update.status.clone().unwrap_or(Value::Null);
    json!({ "status": status, "pill": pill(browser.data.update.status.as_ref()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_flags_are_removed_before_role_parsing() {
        let args = vec!["--hidden".to_owned(), ROLLED_BACK_FLAG.to_owned(), AFTER_UPDATE_FLAG.to_owned(), "4194303".to_owned()];
        assert_eq!(take_launch_flags(args), vec!["--hidden".to_owned()]);
        assert!(ROLLED_BACK.load(Ordering::Relaxed));
    }

    #[test]
    fn other_agents_make_the_browser_busy() {
        let busy: BTreeSet<String> = ["codex".to_owned()].into_iter().collect();
        assert!(others_busy(&busy, None));
        assert!(!others_busy(&busy, Some("codex")));
        assert!(!others_busy(&BTreeSet::new(), None));
    }

    #[test]
    fn the_pill_follows_the_update_state() {
        assert_eq!(pill(None), Value::Null);
        let ready = json!({ "state": "ready", "available": { "critical": false, "required": false }, "ready_since": Timestamp::from_ms(orbweave_sys::now_ms()).to_string() });
        assert_eq!(pill(Some(&ready))["label"], "Update ready, relaunch");
        assert_eq!(pill(Some(&ready))["tone"], "neutral");
        let old = json!({ "state": "ready", "ready_since": Timestamp::from_ms(orbweave_sys::now_ms() - 3 * 86_400_000).to_string() });
        assert_eq!(pill(Some(&old))["tone"], "amber");
        let critical = json!({ "state": "ready", "available": { "critical": true } });
        assert_eq!(pill(Some(&critical))["tone"], "red");
        let idle = json!({ "state": "idle" });
        assert_eq!(pill(Some(&idle)), Value::Null);
        let managed = json!({ "state": "available", "install": { "self_update": false } });
        assert_eq!(pill(Some(&managed))["command"], "settings.show");
    }

    #[test]
    fn every_update_command_is_wired() {
        let ids: Vec<&str> = commands().iter().map(|command| command.spec.id).collect();
        for id in update_commands::IDS {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn errors_map_to_command_codes() {
        assert!(matches!(failure("busy: agent tasks are running".into()), Failure::Command(e) if e.code == ErrorCode::LeaseConflict));
        assert!(matches!(failure("channel must be one of stable, beta, nightly".into()), Failure::Usage(_)));
    }
}
