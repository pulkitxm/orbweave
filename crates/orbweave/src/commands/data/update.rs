use std::collections::BTreeSet;
use std::process::{Child, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use orbweave_net::endpoint::RunDir;
use orbweave_platform::{App, Proxy};
use orbweave_update::apply::preflight::{self, TRY_FLAG};
use orbweave_update::apply::watch::{self as first_start, Outcome, Program, WATCH_FLAG, WATCHED_FLAG, Watch};
use orbweave_update::apply::windows::{self, Finish};
use orbweave_update::apply::{self, EarlyGuard, Ledger, Relaunch};
use orbweave_update::commands::{self as update_commands, APPLY, CHECK, DOWNLOAD, EVENT, ROLLBACK, SETTINGS_GET, SETTINGS_SET, STATUS};
use orbweave_update::download::SystemTransport;
use orbweave_update::manifest::Kind;
use orbweave_update::schedule::OsRandom;
use orbweave_update::service::{Config, Core, Host, Status, SystemClock, SystemNetwork, Updater};
use orbweave_update::source::{self, SystemProbe};
use orbweave_update::state::{ERROR_CODES, ErrorInfo, Store};
use orbweave_update::time::Timestamp;
use orbweave_update::{Running, base_url, keys};
use serde_json::{Value, json};

use super::field;
use super::jobs::background;
use crate::browser::{self, Browser};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Failure};
use crate::role::{self, LaunchOptions, ProcessEnvironment, Role};

pub const HEALTHY_AFTER: Duration = Duration::from_secs(30);
pub const QUIT_AFTER_APPLY: Duration = Duration::from_millis(400);
pub const AFTER_UPDATE_FLAG: &str = "--after-update";
pub const ROLLED_BACK_FLAG: &str = "--update-rolled-back";
const WAIT_FOR_PREVIOUS: Duration = Duration::from_secs(120);
const STAY_AT_MOST: Duration = Duration::from_secs(150);
const LOOK_AGAIN: Duration = Duration::from_secs(1);

static ROLLED_BACK: AtomicBool = AtomicBool::new(false);
static WATCHED: AtomicBool = AtomicBool::new(false);
static SHOWED_A_WINDOW: AtomicBool = AtomicBool::new(false);
static LAUNCH_WORDS: OnceLock<Vec<String>> = OnceLock::new();
static PREVIOUS: OnceLock<u32> = OnceLock::new();
static LEDGER: OnceLock<Option<Ledger>> = OnceLock::new();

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
    if args.first().is_some_and(|word| word == WATCH_FLAG) {
        return args;
    }
    let mut kept = Vec::with_capacity(args.len());
    let mut words = args.into_iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            AFTER_UPDATE_FLAG => {
                if let Some(pid) = words.next().and_then(|pid| pid.parse::<u32>().ok()) {
                    let _ = PREVIOUS.set(pid);
                }
            }
            ROLLED_BACK_FLAG => ROLLED_BACK.store(true, Ordering::Relaxed),
            WATCHED_FLAG => WATCHED.store(true, Ordering::Relaxed),
            _ => kept.push(word),
        }
    }
    let _ = LAUNCH_WORDS.set(kept.clone());
    kept
}

pub fn words_to_repeat(args: &[String]) -> Vec<String> {
    args.iter().filter(|word| *word != "--new-window" && role::address(word).is_none()).cloned().collect()
}

fn launch_words() -> Vec<String> {
    LAUNCH_WORDS.get().cloned().unwrap_or_default()
}

fn ledger() -> Option<&'static Ledger> {
    LEDGER.get_or_init(Ledger::running).as_ref()
}

fn running_build() -> u64 {
    Running::current().build
}

pub fn helper(args: &[String]) -> Option<ExitCode> {
    if args.first().is_some_and(|word| word == TRY_FLAG) {
        return Some(answer(opens_the_browser(&args[1..])));
    }
    if let Some(watch) = Watch::parse(args) {
        return Some(watch.map_or_else(|message| answer(Err(message)), |watch| watch_first_start(&watch)));
    }
    Finish::parse(args).map(|finish| answer(finish.and_then(finish_msi)))
}

fn answer(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("orbweave: {message}");
            ExitCode::from(1)
        }
    }
}

fn opens_the_browser(words: &[String]) -> Result<(), String> {
    match role::parse(words, &ProcessEnvironment).and_then(role::prepare)? {
        Role::Browser(_) => Ok(()),
        _ => Err("these words do not open the browser".into()),
    }
}

fn finish_msi(finish: Finish) -> Result<(), String> {
    let done = windows::finish_msi(&finish, windows::EXIT_WAIT, &windows::run_msiexec, preflight::starts);
    let watch = Watch { installed: finish.installed.clone(), after_pid: None, attached: false, words: finish.args.clone() };
    match done {
        Ok(false) => {
            let _ = watch_first_start(&watch);
            Ok(())
        }
        Ok(true) => start_unwatched(&watch, Kind::Msi, true).map(|_| ()),
        Err(error) => {
            if windows::start_after_failure(&finish) {
                start_unwatched(&watch, Kind::Msi, false)?;
            }
            Err(error.to_string())
        }
    }
}

fn start_unwatched(watch: &Watch, kind: Kind, rolled_back: bool) -> Result<Option<Child>, String> {
    let how = Relaunch { after_pid: None, rolled_back, args: watch.words.clone() };
    if watch.attached {
        return apply::start(&watch.installed, kind, &how, true).map(Some).map_err(|e| e.to_string());
    }
    apply::relaunch(&watch.installed, kind, &how).map(|()| None).map_err(|e| e.to_string())
}

fn watch_first_start(watch: &Watch) -> ExitCode {
    let ledger = Ledger::new(&watch.installed);
    let kind = apply::read_transaction(&ledger).map_or_else(|| kind_of(&watch.installed), |transaction| transaction.layout);
    let mut program = Program { installed: watch.installed.clone(), attached: watch.attached, in_use: &in_use, child: None };
    let outcome = match opens_the_browser(&watch.words) {
        Ok(()) => {
            wait_for(watch.after_pid);
            first_start::watch(&ledger, &watch.words, &words_to_repeat(&watch.words), &mut program)
        }
        Err(message) => Outcome::Unwatched(Some(ErrorInfo::new("apply_failed", message))),
    };
    let started = match outcome {
        Outcome::Settled => Ok(program.child.take().filter(|_| watch.attached)),
        Outcome::RolledBack(transaction) => {
            eprintln!("orbweave: the update did not start cleanly; rolled back to {}", transaction.from_version);
            start_unwatched(watch, kind, true)
        }
        Outcome::Unwatched(error) => {
            if let Some(error) = error {
                eprintln!("orbweave: cannot watch the first start of the new version: {error}");
            }
            start_as_watched(watch, kind)
        }
    };
    match started {
        Ok(browser) => follow(browser),
        Err(message) => answer(Err(message)),
    }
}

fn start_as_watched(watch: &Watch, kind: Kind) -> Result<Option<Child>, String> {
    let mut words = vec![WATCHED_FLAG.to_owned()];
    words.extend(watch.words.iter().cloned());
    start_unwatched(&Watch { words, ..watch.clone() }, kind, false)
}

fn kind_of(installed: &std::path::Path) -> Kind {
    if installed.extension().is_some_and(|extension| extension == "app") { Kind::AppZip } else { Kind::Bin }
}

fn follow(child: Option<Child>) -> ExitCode {
    let ended = child.and_then(|mut child| child.wait().ok());
    ended.map_or(ExitCode::SUCCESS, |status| {
        status.code().and_then(|code| u8::try_from(code).ok()).map_or(ExitCode::from(1), ExitCode::from)
    })
}

fn in_use() -> bool {
    RunDir::default_location().lock_is_held().unwrap_or(false)
}

fn wait_for(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    let started = std::time::Instant::now();
    while orbweave_sys::process::alive(pid) && in_use() && started.elapsed() < WAIT_FOR_PREVIOUS {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn stay_until_it_runs(mut watcher: Child, attached: bool) -> ExitCode {
    if attached {
        return follow(Some(watcher));
    }
    let started = std::time::Instant::now();
    while matches!(watcher.try_wait(), Ok(None)) && started.elapsed() < STAY_AT_MOST {
        if matches!(RunDir::default_location().live_endpoint(), Ok(Some(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ExitCode::SUCCESS
}

pub fn installs_at_start(waiting: Option<Kind>, options: &LaunchOptions) -> bool {
    match waiting {
        Some(Kind::Msi) => !options.agents_only && options.headless.is_none(),
        Some(_) => true,
        None => false,
    }
}

fn install_the_waiting_update(options: &LaunchOptions, attached: bool) -> Option<ExitCode> {
    let waiting = Store::in_data_dir().load().staged.map(|staged| staged.kind);
    if !installs_at_start(waiting, options) {
        return None;
    }
    let mut core = core(launch_words());
    match core.apply_at_start(attached) {
        Ok(None) => None,
        Ok(Some(_)) => Some(core.watcher.take().map_or(ExitCode::SUCCESS, |watcher| stay_until_it_runs(watcher, attached))),
        Err(error) => {
            eprintln!("orbweave: the update that was waiting is not installed: {error}");
            None
        }
    }
}

fn has_display() -> bool {
    !cfg!(target_os = "linux") || ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
}

pub fn early_guard(options: &LaunchOptions) -> Option<ExitCode> {
    wait_for(PREVIOUS.get().copied());
    let ledger = ledger()?;
    if WATCHED.load(Ordering::Relaxed) {
        apply::note_start(ledger);
        return None;
    }
    if !proves_a_build(options, has_display()) || in_use() {
        return None;
    }
    let attached = options.headless.is_some();
    match apply::early_guard(ledger, running_build()) {
        EarlyGuard::Continue => install_the_waiting_update(options, attached),
        EarlyGuard::Installing => {
            eprintln!("orbweave: an update is being installed; orbweave opens when it is done");
            Some(ExitCode::SUCCESS)
        }
        EarlyGuard::Watch(transaction) => {
            let watch = Watch { installed: ledger.installed.clone(), after_pid: None, attached, words: launch_words() };
            match first_start::hand_over(&transaction, &watch) {
                Ok(watcher) => Some(stay_until_it_runs(watcher, attached)),
                Err(error) => {
                    eprintln!("orbweave: cannot watch the first start of the new version: {error}");
                    None
                }
            }
        }
    }
}

pub fn proves_a_build(options: &LaunchOptions, display: bool) -> bool {
    options.watch_pid.is_none() && (display || options.headless.is_some())
}

fn core(relaunch_args: Vec<String>) -> Core {
    let config = Config {
        store: Store::in_data_dir(),
        base_url: base_url(),
        keys: keys::embedded().to_vec(),
        running: Running::current(),
        install: source::detect(&SystemProbe { build_source: option_env!("ORBWEAVE_INSTALL_SOURCE").map(str::to_owned) }),
        os_version: orbweave_sys::process::os_version(),
        starts: preflight::starts,
        hand_over: |transaction, watch| first_start::hand_over(transaction, watch).map(Some),
        relaunch_args,
    };
    let mut core = Core::new(config, Arc::new(SystemTransport), Box::new(SystemClock), Box::new(OsRandom), Box::new(SystemNetwork));
    if ROLLED_BACK.load(Ordering::Relaxed) {
        core.note_rolled_back();
    }
    core
}

pub fn on_start(browser: &mut Browser, _app: &mut App) {
    let busy = browser.data.update.busy.clone();
    let host = Arc::new(BrowserHost { proxy: Mutex::new(browser.proxy()), busy });
    browser.data.update.updater = Some(Arc::new(Updater::start(core(words_to_repeat(&launch_words())), host)));
    if ROLLED_BACK.load(Ordering::Relaxed) {
        browser.events.emit("update.rolled_back", json!({}));
        tell_rolled_back(browser);
    }
    tell_when_a_window_shows(browser);
    confirm_after(browser, HEALTHY_AFTER);
}

fn tell_rolled_back(browser: &mut Browser) {
    browser.timers.after(
        LOOK_AGAIN,
        Box::new(|browser, app| {
            let words =
                browser.data.update.status.as_ref().and_then(|status| status.get("error")).map(|error| field(error, "message").to_owned());
            match words {
                Some(words) if browser.windows.list.iter().any(|window| window.ready) => {
                    crate::commands::browse::window::toast(browser, app, &words);
                }
                _ => tell_rolled_back(browser),
            }
        }),
    );
}

fn shows_its_windows(browser: &Browser) -> bool {
    if browser.windows.list.iter().any(|window| window.ready) {
        SHOWED_A_WINDOW.store(true, Ordering::Relaxed);
        return true;
    }
    browser.windows.list.is_empty() && (SHOWED_A_WINDOW.load(Ordering::Relaxed) || needs_no_window(&browser.options))
}

pub fn needs_no_window(options: &LaunchOptions) -> bool {
    options.hidden || options.agents_only || options.headless.is_some()
}

fn tell_when_a_window_shows(browser: &mut Browser) {
    browser.timers.after(
        LOOK_AGAIN,
        Box::new(|browser, _app| {
            if shows_its_windows(browser) {
                if let Some(ledger) = ledger() {
                    apply::note_window(ledger);
                }
            } else {
                tell_when_a_window_shows(browser);
            }
        }),
    );
}

fn confirm_after(browser: &mut Browser, delay: Duration) {
    browser.timers.after(
        delay,
        Box::new(|browser, _app| {
            if shows_its_windows(browser) {
                background(browser, "update-healthy", confirm, |_browser, _app, _| {});
            } else {
                confirm_after(browser, LOOK_AGAIN);
            }
        }),
    );
}

fn confirm() {
    if let Some(ledger) = ledger() {
        let _ = apply::mark_healthy(ledger, running_build());
    }
}

pub fn on_quit(browser: &Browser) {
    if shows_its_windows(browser) {
        confirm();
    }
    if let Some(ledger) = ledger() {
        apply::note_quit(ledger, running_build());
    }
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
        Some((code, rest)) if ERROR_CODES.contains(&code) => (ErrorCode::NotActionable, rest.to_owned()),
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
        _ if outdated => ("orbweave is out of date", "amber", "settings.show"),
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
    fn a_relaunch_repeats_the_launch_words_but_not_the_addresses() {
        let words = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(words_to_repeat(&words("--instance work https://example.com --new-window")), words("--instance work"));
        assert_eq!(words_to_repeat(&words("serve --agents-only")), words("serve --agents-only"));
    }

    #[test]
    fn a_launch_that_cannot_prove_a_build_is_not_counted() {
        let plain = LaunchOptions::default();
        assert!(proves_a_build(&plain, true));
        assert!(!proves_a_build(&plain, false));
        assert!(proves_a_build(&LaunchOptions { headless: Some("auto".into()), ..plain.clone() }, false));
        assert!(!proves_a_build(&LaunchOptions { watch_pid: Some(1), ..plain }, true));
    }

    #[test]
    fn a_waiting_update_is_installed_by_the_old_version_when_it_starts() {
        let person = LaunchOptions::default();
        let agent = LaunchOptions { agents_only: true, ..person.clone() };
        let server = LaunchOptions { headless: Some("auto".into()), ..agent.clone() };
        assert!(!installs_at_start(None, &person));
        for kind in [Kind::Bin, Kind::Exe, Kind::AppZip] {
            assert!([&person, &agent, &server].iter().all(|options| installs_at_start(Some(kind), options)), "{kind:?}");
        }
        assert!(installs_at_start(Some(Kind::Msi), &person));
        assert!(!installs_at_start(Some(Kind::Msi), &agent) && !installs_at_start(Some(Kind::Msi), &server));
    }

    #[test]
    fn only_a_launch_without_a_window_is_fine_without_one() {
        let person = LaunchOptions::default();
        assert!(!needs_no_window(&person));
        assert!(needs_no_window(&LaunchOptions { hidden: true, ..person.clone() }));
        assert!(needs_no_window(&LaunchOptions { agents_only: true, ..person }));
    }

    #[test]
    fn the_words_of_a_watcher_keep_every_flag() {
        let watch = Watch { installed: "/a/orbweave".into(), after_pid: Some(7), attached: false, words: vec![WATCHED_FLAG.to_owned()] };
        assert_eq!(take_launch_flags(watch.args()), watch.args());
    }

    #[test]
    fn launch_flags_are_removed_before_role_parsing() {
        let args = vec!["--hidden".to_owned(), ROLLED_BACK_FLAG.to_owned(), AFTER_UPDATE_FLAG.to_owned(), "4194303".to_owned()];
        assert_eq!(take_launch_flags(args), vec!["--hidden".to_owned()]);
        assert!(ROLLED_BACK.load(Ordering::Relaxed));
        assert_eq!(PREVIOUS.get(), Some(&4_194_303));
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
        let Failure::Command(error) = failure("apply_failed: No update is ready to install.".into()) else { panic!("a command error") };
        assert_eq!((error.code, error.message.as_str()), (ErrorCode::NotActionable, "No update is ready to install."));
        assert!(matches!(failure("channel must be one of stable, beta, nightly".into()), Failure::Usage(_)));
    }
}
