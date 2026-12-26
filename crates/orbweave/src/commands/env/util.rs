use std::path::{Path, PathBuf};

use orbweave_core::Section;
use orbweave_platform::{App, WebViewId, World};
use orbweave_registry::Permission;
use serde_json::Value;

use crate::browser::Browser;
use crate::browser::tabs::{LoadWaiter, OpenTab};
use crate::command::{Caller, Ctx};
use crate::commands::page::common::{Access, check_access};
use crate::commands::surfaces::policy;
use crate::error::{CommandError, ErrorCode};

pub const DOWNLOADS_ENV: &str = "ORBWEAVE_DOWNLOADS_DIR";
const ORIGIN_LOAD_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

pub fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|value| !value.is_empty())
}

pub fn flag(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub fn int(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|n| n as i64)))
}

pub fn num(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

pub fn strings(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(text)) => text.split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

pub fn caller_tab(browser: &Browser, caller: &Caller) -> Option<String> {
    match caller.agent_id() {
        Some(agent) => browser.agents.get(agent).and_then(|session| session.current_tab.clone()),
        None => browser.state.active().active_tab.clone(),
    }
}

pub fn allow_space_for(browser: &Browser, agent: bool, space: &str, permission: Permission) -> Result<(), CommandError> {
    if !agent {
        return Ok(());
    }
    let access = policy::access(&browser.state, &browser.settings.agents, Some(space));
    policy::decide(permission, access)
}

pub fn allow_space(browser: &Browser, caller: &Caller, space: &str, permission: Permission) -> Result<(), CommandError> {
    allow_space_for(browser, caller.is_agent(), space, permission)
}

pub fn space_of_tab(browser: &Browser, tab: &str) -> Option<String> {
    browser.state.find_tab(tab).map(|(space, _)| space.id.clone())
}

pub fn owner_of_tab(browser: &Browser, tab: &str) -> Option<String> {
    browser.state.find_tab(tab).and_then(|(_, entry)| entry.owner.clone())
}

pub fn allow_tab(browser: &Browser, caller: &Caller, tab: &str, permission: Permission) -> Result<(), CommandError> {
    let space = space_of_tab(browser, tab).ok_or_else(|| CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"))?;
    allow_space(browser, caller, &space, permission)?;
    check_access(browser, caller, tab, if permission == Permission::Read { Access::Read } else { Access::Write })
}

pub fn readable_space(browser: &Browser, caller: &Caller, space: &str) -> bool {
    allow_space(browser, caller, space, Permission::Read).is_ok()
}

pub fn resolve_tab(browser: &Browser, caller: &Caller, args: &Value, permission: Permission) -> Result<String, CommandError> {
    let tab = match text(args, "tab") {
        Some(tab) if browser.state.find_tab(tab).is_some() => tab.to_owned(),
        Some(tab) => return Err(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list")),
        None => caller_tab(browser, caller)
            .filter(|tab| browser.state.find_tab(tab).is_some())
            .ok_or_else(|| CommandError::not_found("there is no current tab").with_hint("tab_open <url>"))?,
    };
    allow_tab(browser, caller, &tab, permission)?;
    Ok(tab)
}

pub fn resolve_tabs(browser: &Browser, caller: &Caller, args: &Value, permission: Permission) -> Result<Vec<String>, CommandError> {
    let listed = strings(args, "tabs");
    if listed.is_empty() {
        return Ok(vec![resolve_tab(browser, caller, args, permission)?]);
    }
    for tab in &listed {
        allow_tab(browser, caller, tab, permission)?;
    }
    Ok(listed)
}

pub fn live_webview(browser: &Browser, tab: &str) -> Result<WebViewId, CommandError> {
    browser.tabs.webview(tab).ok_or_else(|| {
        CommandError::new(ErrorCode::NotActionable, format!("{tab} is sleeping and has no live page")).with_hint(format!("tab_wake {tab}"))
    })
}

pub fn target(ctx: &Ctx<'_>, args: &Value, permission: Permission) -> Result<(String, WebViewId), CommandError> {
    let tab = resolve_tab(ctx.browser, ctx.caller, args, permission)?;
    if let Some(refusal) = super::dangerous::agent_refusal(ctx.browser, ctx.caller, &tab) {
        return Err(refusal);
    }
    let webview = live_webview(ctx.browser, &tab)?;
    Ok((tab, webview))
}

pub fn js_literal(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into()).replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

pub type EvalDone = Box<dyn FnOnce(&mut Browser, &mut App, Result<Value, String>)>;
pub type OpDone = Box<dyn FnOnce(&mut Browser, &mut App, Result<Value, CommandError>)>;

pub fn eval(app: &mut App, webview: WebViewId, world: World, js: &str, done: EvalDone) {
    app.eval(
        webview,
        world,
        js,
        Box::new(move |app, result| {
            crate::browser::with(app, move |browser, app| {
                let parsed = result.map(|text| serde_json::from_str(&text).unwrap_or(Value::String(text)));
                done(browser, app, parsed);
            });
        }),
    );
}

pub fn op_script(op: &str, args: &Value) -> String {
    format!(
        "{}\ntry {{ return JSON.stringify({{ ok: true, value: await ops.{op}({}) }}); }} catch (error) {{ return JSON.stringify({{ ok: false, code: error && error.code ? String(error.code) : \"internal\", message: String(error && error.message !== undefined ? error.message : error) }}); }}",
        super::js::OPS,
        js_literal(args)
    )
}

pub fn op_result(result: Result<Value, String>) -> Result<Value, CommandError> {
    let value = result.map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("the page did not answer: {error}")))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(value.get("value").cloned().unwrap_or(Value::Null));
    }
    let message = value.get("message").and_then(Value::as_str).unwrap_or("the page script failed").to_owned();
    let code = value.get("code").and_then(Value::as_str).and_then(ErrorCode::parse).unwrap_or(ErrorCode::NotActionable);
    Err(CommandError::new(code, message))
}

pub fn run_op(app: &mut App, webview: WebViewId, op: &str, args: &Value, done: OpDone) {
    eval(
        app,
        webview,
        World::Agent,
        &op_script(op, args),
        Box::new(move |browser, app, result| {
            let mut result = op_result(result);
            if let (Ok(value), Some(state)) = (&mut result, browser.tabs.tab_of(webview).and_then(|tab| browser.page.tabs.get(tab))) {
                crate::commands::page::engine::redact(value, &state.secrets);
            }
            done(browser, app, result);
        }),
    );
}

pub fn when_loaded_within(browser: &mut Browser, app: &mut App, tab: &str, limit: std::time::Duration, then: LoadWaiter) {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(then)));
    let late = slot.clone();
    browser.timers.after(
        limit,
        Box::new(move |browser: &mut Browser, app: &mut App| {
            let waiting = late.borrow_mut().take();
            if let Some(then) = waiting {
                then(browser, app, Err(format!("the page did not finish loading within {} ms", limit.as_millis())));
            }
        }),
    );
    browser.when_loaded(
        app,
        tab,
        Box::new(move |browser: &mut Browser, app: &mut App, loaded| {
            let waiting = slot.borrow_mut().take();
            if let Some(then) = waiting {
                then(browser, app, loaded);
            }
        }),
    );
}

pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    if host.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{}", host.to_ascii_lowercase()))
}

pub fn host_of(url: &str) -> Option<String> {
    let origin = origin_of(url)?;
    let host = origin.split_once("://")?.1;
    let host = if host.starts_with('[') {
        host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default().to_owned()
    };
    Some(host)
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(position) = star {
            p = position + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

pub fn matches_text(pattern: &str, text: &str) -> bool {
    if pattern.contains('*') || pattern.contains('?') { glob_match(pattern, text) } else { text.contains(pattern) }
}

pub fn folder_setting(value: Option<&str>) -> Option<PathBuf> {
    value.map(str::trim).filter(|dir| !dir.is_empty()).map(crate::commands::browse::navigation::expand_home)
}

pub fn downloads_root(browser: &Browser) -> PathBuf {
    if let Some(dir) = std::env::var_os(DOWNLOADS_ENV).filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(dir) = folder_setting(browser.settings.env.downloads_dir.as_deref()) {
        return dir;
    }
    orbweave_sys::paths::home_dir().join("Downloads")
}

pub fn safe_name(text: &str) -> String {
    let cleaned: String =
        text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '-' }).collect();
    let trimmed = cleaned.trim_matches(['-', '.']).to_owned();
    if trimmed.is_empty() { "agent".into() } else { trimmed }
}

const PERSON_FOLDER: &str = "user";

fn folder_name(agent: Option<&str>) -> String {
    match agent.map(safe_name) {
        None => PERSON_FOLDER.into(),
        Some(name) if name.eq_ignore_ascii_case(PERSON_FOLDER) => format!("agent-{name}"),
        Some(name) => name,
    }
}

pub fn agent_folder(browser: &Browser, owner: Option<&str>) -> PathBuf {
    downloads_root(browser).join("orbweave").join(folder_name(owner))
}

pub fn caller_folder(browser: &Browser, caller: &Caller) -> PathBuf {
    agent_folder(browser, caller.agent_id())
}

pub fn inside(root: &Path, requested: &str) -> Result<PathBuf, CommandError> {
    let path = Path::new(requested);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    if path.components().any(|part| !matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
        return Err(CommandError::denied(format!("{requested} leaves the agent folder"))
            .with_hint("use a name inside the agent folder or an absolute path"));
    }
    Ok(root.join(path))
}

const PRIVATE_FOLDERS: &[&str] = &[".ssh", ".gnupg", ".aws", ".kube", ".docker", ".config", ".local", ".git", "LaunchAgents", "Startup"];

fn settled(path: &Path) -> Option<PathBuf> {
    let (real, rest) =
        path.ancestors().find_map(|parent| Some((parent.canonicalize().ok()?, path.strip_prefix(parent).ok()?.to_path_buf())))?;
    let plain = rest.components().all(|part| matches!(part, std::path::Component::Normal(_)));
    let dangling = rest.components().next().is_some_and(|name| real.join(name).symlink_metadata().is_ok());
    (plain && !dangling).then(|| if rest.as_os_str().is_empty() { real } else { real.join(rest) })
}

fn private(path: &Path, home: &Path, own: &[PathBuf]) -> bool {
    let Some(real) = settled(path) else {
        return true;
    };
    if own.iter().filter_map(|folder| settled(folder)).any(|folder| real.starts_with(folder)) {
        return true;
    }
    let home = settled(home).unwrap_or_else(|| home.to_path_buf());
    real.strip_prefix(home).is_ok_and(|rest| {
        rest.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))
            || rest.components().any(|part| PRIVATE_FOLDERS.iter().any(|folder| part.as_os_str().eq_ignore_ascii_case(folder)))
    })
}

pub fn guard_file(browser: &Browser, caller: &Caller, path: &Path) -> Result<(), CommandError> {
    if !caller.is_agent() {
        return Ok(());
    }
    let folder = caller_folder(browser, caller);
    if let (Some(real), Some(folder)) = (settled(path), settled(&folder))
        && real.starts_with(folder)
    {
        return Ok(());
    }
    let mut own = vec![orbweave_sys::paths::data_dir(), orbweave_sys::paths::run_dir()];
    own.extend(super::macros::macros_dir().parent().map(Path::to_path_buf));
    if private(path, &orbweave_sys::paths::home_dir(), &own) {
        return Err(CommandError::denied(format!("{} is not a place for agents to read or write files", path.display()))
            .with_hint("use a name inside the agent folder"));
    }
    Ok(())
}

pub fn own_file(browser: &Browser, caller: &Caller, requested: &str) -> Result<PathBuf, CommandError> {
    let root = caller_folder(browser, caller);
    let path = inside(&root, requested)?;
    if !caller.is_agent() || settled(&path).zip(settled(&root)).is_some_and(|(path, root)| path.starts_with(root)) {
        return Ok(path);
    }
    Err(CommandError::denied(format!("{requested} is outside the agent folder")).with_hint(format!("put it in {}", root.display())))
}

pub fn output_path(browser: &Browser, caller: &Caller, requested: Option<&str>, default_name: &str) -> Result<PathBuf, CommandError> {
    let root = caller_folder(browser, caller);
    let path = inside(&root, requested.unwrap_or(default_name))?;
    guard_file(browser, caller, &path)?;
    Ok(path)
}

pub fn recording_path(browser: &Browser, caller: &Caller, requested: Option<&str>, default_name: &str) -> Result<PathBuf, CommandError> {
    match folder_setting(browser.settings.env.recordings_dir.as_deref()) {
        Some(dir) => {
            let path = inside(&dir.join(folder_name(caller.agent_id())), requested.unwrap_or(default_name))?;
            guard_file(browser, caller, &path)?;
            Ok(path)
        }
        None => output_path(browser, caller, requested, default_name),
    }
}

pub fn stamp() -> String {
    let secs = orbweave_sys::now_secs();
    let days = secs.div_euclid(86_400);
    let (year, month, day) = civil(days);
    let rest = secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn iso_time(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (year, month, day) = civil(secs.div_euclid(86_400));
    let rest = secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", rest / 3600, rest % 3600 / 60, rest % 60, ms.rem_euclid(1000))
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

pub fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: u64 = number.parse().ok()?;
    let factor = match unit.trim() {
        "" | "s" => 1000,
        "ms" => 1,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    number.checked_mul(factor)
}

pub struct Borrowed {
    pub tab: String,
    pub webview: WebViewId,
    temporary: bool,
}

impl Borrowed {
    pub fn release(self, browser: &mut Browser, app: &mut App) {
        if self.temporary {
            let _ = browser.close_tab(app, &self.tab);
        }
    }
}

pub type BorrowDone = Box<dyn FnOnce(&mut Browser, &mut App, Result<Borrowed, CommandError>)>;

pub fn origin_tab(browser: &mut Browser, app: &mut App, space: &str, url: &str, owner: Option<String>, done: BorrowDone) {
    let Some(origin) = origin_of(url) else {
        return done(browser, app, Err(CommandError::not_found(format!("{url} has no web origin")).with_hint("use an http or https URL")));
    };
    let existing = browser
        .state
        .space(space)
        .map(|entry| {
            entry
                .tabs()
                .into_iter()
                .filter(|tab| owner.is_none() || tab.owner == owner)
                .filter(|tab| origin_of(&tab.url).as_deref() == Some(origin.as_str()))
                .map(|tab| tab.id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
        .find_map(|tab| {
            browser.tabs.webview(&tab).filter(|_| !browser.tabs.live(&tab).is_some_and(|live| live.loading)).map(|webview| (tab, webview))
        });
    if let Some((tab, webview)) = existing {
        return done(browser, app, Ok(Borrowed { tab, webview, temporary: false }));
    }
    let request =
        OpenTab { url: format!("{origin}/"), space: Some(space.to_owned()), background: true, owner, section: Some(Section::Today) };
    let tab = match browser.open_tab(app, request) {
        Ok(tab) => tab,
        Err(error) => return done(browser, app, Err(error)),
    };
    let id = tab.clone();
    when_loaded_within(
        browser,
        app,
        &tab,
        ORIGIN_LOAD_LIMIT,
        Box::new(move |browser: &mut Browser, app: &mut App, loaded| {
            let webview = browser.tabs.webview(&id);
            match (loaded, webview) {
                (Ok(_), Some(webview)) => done(browser, app, Ok(Borrowed { tab: id, webview, temporary: true })),
                (Err(error), _) => {
                    let _ = browser.close_tab(app, &id);
                    done(browser, app, Err(CommandError::new(ErrorCode::NavigationFailed, format!("{origin} did not load: {error}"))));
                }
                (Ok(_), None) => done(browser, app, Err(CommandError::not_found(format!("{id} closed while loading")))),
            }
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_drop_paths_users_and_case() {
        assert_eq!(origin_of("https://User@Example.com:8443/a?b#c").as_deref(), Some("https://example.com:8443"));
        assert_eq!(origin_of("http://127.0.0.1:9/x").as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(origin_of("about:blank"), None);
        assert_eq!(host_of("http://127.0.0.1:9/x").as_deref(), Some("127.0.0.1"));
    }

    #[test]
    fn globs_match_stars_and_question_marks() {
        assert!(glob_match("*.csv", "report.csv"));
        assert!(glob_match("*/api/*", "https://a.test/api/items"));
        assert!(glob_match("r?port.*", "report.txt"));
        assert!(!glob_match("*.csv", "report.csv.exe"));
        assert!(matches_text("/api/", "https://a.test/api/items"));
        assert!(!matches_text("/api/", "https://a.test/home"));
    }

    #[test]
    fn durations_sizes_and_clocks_read_well() {
        assert_eq!(parse_duration("30"), Some(30_000));
        assert_eq!(parse_duration("15m"), Some(900_000));
        assert_eq!(parse_duration("2h"), Some(7_200_000));
        assert_eq!(parse_duration("250ms"), Some(250));
        assert_eq!(parse_duration("soon"), None);
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(4_300_000), "4.1 MB");
        assert_eq!(clock(35_400), "0:35");
        assert_eq!(clock(125_000), "2:05");
    }

    #[test]
    fn civil_dates_and_iso_times_are_utc() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_812), (2026, 12, 25));
        assert_eq!(iso_time(1_000), "1970-01-01T00:00:01.000Z");
    }

    #[test]
    fn relative_outputs_stay_inside_the_agent_folder() {
        let root = Path::new("/tmp/agent");
        assert_eq!(inside(root, "run.har").unwrap(), root.join("run.har"));
        assert_eq!(inside(root, "traces/./one.html").unwrap(), root.join("traces/./one.html"));
        let absolute = std::env::temp_dir().join("run.har");
        assert_eq!(inside(root, &absolute.to_string_lossy()).unwrap(), absolute);
        assert_eq!(inside(root, "../escape.har").unwrap_err().code, ErrorCode::DeniedByPolicy);
        assert_eq!(inside(root, "a/../../b").unwrap_err().code, ErrorCode::DeniedByPolicy);
    }

    #[test]
    fn safe_names_keep_agent_ids_readable() {
        assert_eq!(safe_name("claude-code#2"), "claude-code-2");
        assert_eq!(safe_name("///"), "agent");
    }
}
