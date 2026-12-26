use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{machine, probe, spawn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Orbweave,
    OrbweaveOpen,
    Chromium,
    Chrome,
    Firefox,
    Brave,
    Epiphany,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Orbweave,
    Chromium,
    Firefox,
    Epiphany,
}

impl Browser {
    pub const ALL: [Browser; 7] =
        [Browser::Orbweave, Browser::OrbweaveOpen, Browser::Chromium, Browser::Chrome, Browser::Firefox, Browser::Brave, Browser::Epiphany];

    pub fn id(self) -> &'static str {
        match self {
            Browser::Orbweave => "orbweave",
            Browser::OrbweaveOpen => "orbweave-open",
            Browser::Chromium => "chromium",
            Browser::Chrome => "chrome",
            Browser::Firefox => "firefox",
            Browser::Brave => "brave",
            Browser::Epiphany => "epiphany",
        }
    }

    pub fn parse(name: &str) -> Option<Browser> {
        Browser::ALL.into_iter().find(|b| b.id() == name)
    }

    pub fn family(self) -> Family {
        match self {
            Browser::Orbweave | Browser::OrbweaveOpen => Family::Orbweave,
            Browser::Chromium | Browser::Chrome | Browser::Brave => Family::Chromium,
            Browser::Firefox => Family::Firefox,
            Browser::Epiphany => Family::Epiphany,
        }
    }

    pub fn is_orbweave(self) -> bool {
        self.family() == Family::Orbweave
    }

    fn commands(self) -> &'static [&'static str] {
        match self {
            Browser::Orbweave | Browser::OrbweaveOpen => &[],
            Browser::Chromium => &["chromium", "chromium-browser"],
            Browser::Chrome => &["google-chrome", "google-chrome-stable"],
            Browser::Firefox => &["firefox", "firefox-esr"],
            Browser::Brave => &["brave-browser", "brave"],
            Browser::Epiphany => &["epiphany", "epiphany-browser"],
        }
    }

    fn bundle(self) -> Option<&'static str> {
        match self {
            Browser::Chromium => Some("/Applications/Chromium.app"),
            Browser::Chrome => Some("/Applications/Google Chrome.app"),
            Browser::Firefox => Some("/Applications/Firefox.app"),
            Browser::Brave => Some("/Applications/Brave Browser.app"),
            _ => None,
        }
    }

    pub fn tab_handoff(self) -> Result<(), &'static str> {
        match self {
            Browser::OrbweaveOpen => Err("measured as orbweave"),
            Browser::Epiphany => Err("a second launch with a private profile starts another browser instead of opening a tab"),
            Browser::Firefox if cfg!(target_os = "macos") => Err("a second launch on macOS cannot reach a running Firefox"),
            _ if cfg!(target_os = "macos") && self.family() == Family::Chromium => Err("a second launch cannot reach a headless browser"),
            _ => Ok(()),
        }
    }
}

const CHROMIUM_FLAGS: [&str; 10] = [
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-sync",
    "--use-mock-keychain",
    "--password-store=basic",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-default-apps",
    "--disable-backgrounding-occluded-windows",
    "--window-size=1280,800",
];

const FIREFOX_PREFS: &str = r#"user_pref("app.normandy.enabled", false);
user_pref("app.update.auto", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("termsofuse.bypassNotification", true);
user_pref("toolkit.telemetry.enabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
"#;

fn window_flags(family: Family) -> &'static [&'static str] {
    match family {
        Family::Chromium if cfg!(target_os = "macos") => &["--headless=new", "--remote-debugging-port=0"],
        Family::Chromium => &["--window-position=0,0"],
        Family::Firefox if cfg!(target_os = "macos") => &["--headless"],
        _ => &[],
    }
}

fn opens_one_address(family: Family) -> bool {
    cfg!(target_os = "macos") && family == Family::Chromium
}

fn debugging_port(text: &str) -> Option<u16> {
    text.lines().next()?.trim().parse().ok()
}

fn wait_debugging_port(profile: &Path, timeout: Duration) -> Result<u16, String> {
    let path = profile.join("browser/DevToolsActivePort");
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(port) = std::fs::read_to_string(&path).ok().as_deref().and_then(debugging_port) {
            return Ok(port);
        }
        if Instant::now() >= deadline {
            return Err("the browser did not open its debugging port".to_owned());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn encoded(url: &str) -> String {
    url.bytes().map(|byte| if byte.is_ascii_alphanumeric() { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
}

fn open_through_port(port: u16, url: &str) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("cannot open a tab through the debugging port: {error}");
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(failed)?;
    stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(failed)?;
    write!(stream, "PUT /json/new?{} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", encoded(url))
        .map_err(failed)?;
    let mut status = String::new();
    BufReader::new(stream).read_line(&mut status).map_err(failed)?;
    if status.contains(" 200 ") { Ok(()) } else { Err(format!("the debugging port refused a tab: {}", status.trim())) }
}

const BENCH_LOG: &str = "bench.jsonl";

pub fn launch_args(browser: Browser, profile: &Path, urls: &[String]) -> Vec<String> {
    let bench_log = profile.join(BENCH_LOG).display().to_string();
    let profile = profile.join("browser").display().to_string();
    let mut args = match browser.family() {
        Family::Orbweave => vec!["--bench-log".to_owned(), bench_log],
        Family::Chromium => {
            let mut args = vec![format!("--user-data-dir={profile}")];
            args.extend(CHROMIUM_FLAGS.map(str::to_owned));
            args
        }
        Family::Firefox => ["--profile", &profile, "--width", "1280", "--height", "800"].map(str::to_owned).to_vec(),
        Family::Epiphany => vec![format!("--profile={profile}")],
    };
    args.extend(window_flags(browser.family()).iter().map(|flag| (*flag).to_owned()));
    args.extend(urls.iter().cloned());
    args
}

pub fn handoff_args(browser: Browser, profile: &Path, url: &str) -> Vec<String> {
    let profile = profile.join("browser").display().to_string();
    match browser.family() {
        Family::Chromium => vec![format!("--user-data-dir={profile}"), url.to_owned()],
        Family::Firefox => ["--profile", &profile, "--new-tab", url].map(str::to_owned).to_vec(),
        Family::Orbweave | Family::Epiphany => vec![url.to_owned()],
    }
}

fn is_snap(path: &Path) -> bool {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if resolved.starts_with("/snap") || resolved.file_name().is_some_and(|name| name == "snap") {
        return true;
    }
    let small = std::fs::metadata(&resolved).is_ok_and(|meta| meta.len() < 16_384);
    small && std::fs::read_to_string(&resolved).is_ok_and(|script| script.contains("/snap/bin/"))
}

pub fn find(browser: Browser, given: Option<&Path>, search: &[PathBuf]) -> Result<PathBuf, String> {
    let found = match given {
        Some(path) if path.exists() => path.to_path_buf(),
        Some(path) => return Err(format!("nothing at {}", path.display())),
        None if cfg!(target_os = "macos") => {
            let bundle = browser.bundle().ok_or("not available on macOS")?;
            Some(PathBuf::from(bundle)).filter(|path| path.is_dir()).ok_or_else(|| format!("not installed at {bundle}"))?
        }
        None => browser
            .commands()
            .iter()
            .flat_map(|name| search.iter().map(move |dir| dir.join(name)))
            .find(|path| path.is_file())
            .ok_or_else(|| format!("not installed (looked for {} in PATH)", browser.commands().join(", ")))?,
    };
    if is_snap(&found) {
        return Err("only a snap package was found, and its confinement does not accept a temporary profile".into());
    }
    Ok(found)
}

pub struct Installed {
    pub browser: Browser,
    pub path: PathBuf,
}

impl Installed {
    pub fn executable(&self) -> PathBuf {
        if self.path.extension().is_none_or(|e| e != "app") {
            return self.path.clone();
        }
        let name = machine::plist_value(&self.path.join("Contents/Info.plist"), "CFBundleExecutable").unwrap_or_default();
        self.path.join("Contents/MacOS").join(name)
    }
}

pub struct Setup {
    pub app: PathBuf,
    pub bundle: Option<PathBuf>,
    pub competitors: Vec<Installed>,
    pub work: PathBuf,
}

#[derive(Default)]
pub struct Launch {
    pub urls: Vec<String>,
    pub settings: Option<Value>,
    pub env: Vec<(String, String)>,
    pub files: Vec<(&'static str, String)>,
}

pub struct Session {
    pub browser: Browser,
    pub root: u32,
    pub mark: String,
    pub profile: PathBuf,
    pub spawn_ns: u64,
    pub spawn_wall_us: u64,
    pub log: Option<PathBuf>,
    environment: Vec<(String, String)>,
    own_child: bool,
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn pair(key: &str, value: impl Into<String>) -> (String, String) {
    (key.to_owned(), value.into())
}

pub fn home_env(profile: &Path, inherited: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let dir = |name: &str| profile.join(name).display().to_string();
    let mut env = vec![
        pair("HOME", dir("home")),
        pair("XDG_CONFIG_HOME", dir("home/.config")),
        pair("XDG_CACHE_HOME", dir("home/.cache")),
        pair("XDG_DATA_HOME", dir("home/.local/share")),
        pair("XDG_STATE_HOME", dir("home/.local/state")),
        pair("NO_PROXY", "127.0.0.1,.localhost"),
        pair("no_proxy", "127.0.0.1,.localhost"),
    ];
    if inherited("XDG_RUNTIME_DIR").is_none() {
        env.push(pair("XDG_RUNTIME_DIR", dir("runtime")));
    }
    if inherited("XAUTHORITY").is_none()
        && let Some(home) = inherited("HOME")
    {
        env.push(pair("XAUTHORITY", format!("{home}/.Xauthority")));
    }
    env
}

fn orbweave_env(profile: &Path) -> Vec<(String, String)> {
    let mut env = vec![
        pair("ORBWEAVE_DATA_DIR", profile.join("data").display().to_string()),
        pair("ORBWEAVE_FILTER_DOWNLOADS", "off"),
        pair("ORBWEAVE_WATCH_PID", std::process::id().to_string()),
        pair("ORBWEAVE_KEYCHAIN_SERVICE", "orbweave-bench"),
        pair("ORBWEAVE_DOWNLOADS_DIR", profile.join("downloads").display().to_string()),
    ];
    if cfg!(target_os = "macos") {
        env.push(pair("ORBWEAVE_HIDDEN", "1"));
    }
    env
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

pub fn ps_lines() -> Vec<(u32, String)> {
    let Ok(out) = Command::new("/bin/ps").args(["-axww", "-o", "pid=,command="]).output() else { return Vec::new() };
    parse_ps(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_ps(text: &str) -> Vec<(u32, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (pid, command) = line.split_once(' ')?;
            Some((pid.parse().ok()?, command.trim_start().to_owned()))
        })
        .collect()
}

pub fn find_root(lines: &[(u32, String)], browser: Browser, marker: &str) -> Option<u32> {
    lines
        .iter()
        .find(|(_, command)| match browser {
            Browser::Orbweave | Browser::OrbweaveOpen => command.starts_with(marker),
            _ => command.contains(marker) && !command.contains("--type=") && !command.contains("-contentproc"),
        })
        .map(|(pid, _)| *pid)
}

fn poll_root(browser: Browser, marker: &str, timeout: Duration) -> Option<u32> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(pid) = find_root(&ps_lines(), browser, marker) {
            return Some(pid);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

#[cfg(unix)]
fn signal(pid: u32, signal: i32) {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    if pid > 1 {
        unsafe { kill(pid as i32, signal) };
    }
}

#[cfg(not(unix))]
fn signal(pid: u32, _signal: i32) {
    let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).status();
}

const SIGKILL: i32 = 9;
const SIGTERM: i32 = 15;

fn wait_gone(pids: &BTreeSet<u32>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if pids.iter().all(|pid| !probe::running(*pid)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Setup {
    fn installed(&self, browser: Browser) -> Result<&Installed, String> {
        self.competitors.iter().find(|i| i.browser == browser).ok_or_else(|| format!("{} is not installed", browser.id()))
    }

    fn executable(&self, browser: Browser) -> Result<PathBuf, String> {
        if browser.is_orbweave() { Ok(self.app.clone()) } else { Ok(self.installed(browser)?.executable()) }
    }

    fn new_profile(&self, name: &str) -> Result<(PathBuf, String), String> {
        let mark = format!("{name}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let profile = self.work.join(&mark);
        for dir in ["data", "browser", "downloads", "home", "runtime"] {
            create_private_dir(&profile.join(dir)).map_err(|e| format!("cannot create the profile: {e}"))?;
        }
        Ok((profile, mark))
    }

    pub fn version(&self, browser: Browser) -> Option<String> {
        if !browser.is_orbweave() && cfg!(target_os = "macos") {
            return machine::app_version(&self.installed(browser).ok()?.path);
        }
        let (profile, _) = self.new_profile("version").ok()?;
        let env = spawn::environment(std::env::vars(), &home_env(&profile, |key| std::env::var(key).ok()));
        let out = Command::new(self.executable(browser).ok()?).arg("--version").env_clear().envs(env).stdin(Stdio::null()).output().ok();
        let _ = std::fs::remove_dir_all(&profile);
        let out = out.filter(|out| out.status.success())?;
        String::from_utf8_lossy(&out.stdout).lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned)
    }

    pub fn launch(&self, browser: Browser, launch: Launch) -> Result<Session, String> {
        let (profile, mark) = self.new_profile(browser.id())?;
        if let Some(settings) = &launch.settings {
            std::fs::write(profile.join("data/settings.json"), settings.to_string()).map_err(|e| format!("cannot write settings: {e}"))?;
        }
        for (name, text) in &launch.files {
            std::fs::write(profile.join("data").join(name), text).map_err(|e| format!("cannot write {name}: {e}"))?;
        }
        if browser.family() == Family::Firefox {
            std::fs::write(profile.join("browser/user.js"), FIREFOX_PREFS).map_err(|e| format!("cannot write user.js: {e}"))?;
        }
        let mut added = vec![pair(probe::MARK_ENV, mark.clone())];
        if cfg!(target_os = "linux") {
            added.extend(home_env(&profile, |key| std::env::var(key).ok()));
        }
        if browser.is_orbweave() {
            added.extend(orbweave_env(&profile));
        }
        added.extend(launch.env.iter().cloned());
        let environment = spawn::environment(std::env::vars(), &added);
        let log = browser.is_orbweave().then(|| profile.join(BENCH_LOG));
        let at_start = if opens_one_address(browser.family()) { launch.urls.len().min(1) } else { launch.urls.len() };
        let (first, later) = launch.urls.split_at(at_start);
        let args = launch_args(browser, &profile, first);
        let through_open = cfg!(target_os = "macos") && browser != Browser::Orbweave;
        let spawn_wall_us = orbweave_sys::clock::now_us();
        let spawn_ns = orbweave_sys::clock::monotonic_ns();
        let root = if through_open {
            let marker = match (&self.bundle, browser) {
                (Some(bundle), Browser::OrbweaveOpen) => bundle.join("Contents/MacOS/orbweave").display().to_string(),
                _ => profile.join("browser").display().to_string(),
            };
            let bundle = match browser {
                Browser::OrbweaveOpen => self.bundle.as_ref().ok_or("no app bundle was assembled")?,
                _ => &self.installed(browser)?.path,
            };
            open_bundle(bundle, &added, &args)?;
            poll_root(browser, &marker, Duration::from_secs(15)).ok_or_else(|| format!("{} did not start", browser.id()))?
        } else {
            let (pid, disclaimed) = spawn::spawn_disclaimed(&self.executable(browser)?, &args, &environment, &profile.join("stderr.log"))
                .map_err(|e| format!("cannot start {}: {e}", browser.id()))?;
            if cfg!(target_os = "macos") && !disclaimed {
                eprintln!("bench: warning: could not disclaim responsibility; WebKit helpers may be missing from the process tree");
            }
            pid
        };
        let session = Session { browser, root, mark, profile, spawn_ns, spawn_wall_us, log, environment, own_child: !through_open };
        if let Err(problem) = session.open_later(later) {
            session.stop();
            return Err(problem);
        }
        Ok(session)
    }

    pub fn open_tab(&self, session: &Session, url: &str) -> Result<(u64, Child), String> {
        let mut command = Command::new(self.executable(session.browser)?);
        command.args(handoff_args(session.browser, &session.profile, url)).env_clear().envs(session.environment.iter().cloned());
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let start = orbweave_sys::clock::monotonic_ns();
        let child = command.spawn().map_err(|e| format!("cannot start {}: {e}", session.browser.id()))?;
        Ok((start, child))
    }

    pub fn client(&self, session: &Session, agent: &str) -> Command {
        let mut command = Command::new(&self.app);
        command.env_clear().envs(session.environment.iter().cloned()).env("ORBWEAVE_AGENT", agent);
        command
    }

    pub fn cli(&self, session: &Session, agent: &str, args: &[String]) -> (u64, Result<Value, String>) {
        let mut command = self.client(session, agent);
        command.arg("--json").arg("--no-launch").args(args).stdin(Stdio::null());
        let start = orbweave_sys::clock::monotonic_ns();
        let out = command.output();
        let spent = orbweave_sys::clock::monotonic_ns() - start;
        let result = match out {
            Ok(out) if out.status.success() => serde_json::from_slice(&out.stdout).map_err(|e| format!("bad JSON from the CLI: {e}")),
            Ok(out) => Err(format!("exit {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())),
            Err(error) => Err(error.to_string()),
        };
        (spent, result)
    }
}

impl Session {
    fn open_later(&self, urls: &[String]) -> Result<(), String> {
        if urls.is_empty() {
            return Ok(());
        }
        let port = wait_debugging_port(&self.profile, Duration::from_secs(15))?;
        urls.iter().try_for_each(|url| open_through_port(port, url))
    }

    pub fn members(&self) -> Vec<probe::Member> {
        probe::live_members(self.root, &self.mark)
    }

    pub fn running(&self) -> bool {
        if self.own_child { !spawn::reaped(self.root) } else { probe::running(self.root) }
    }

    pub fn last_message(&self) -> Option<String> {
        let text = std::fs::read(self.profile.join("stderr.log")).ok()?;
        String::from_utf8_lossy(&text).lines().rev().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned)
    }

    pub fn log_events(&self) -> Vec<Value> {
        self.log.as_ref().and_then(|path| std::fs::read_to_string(path).ok()).map(|text| parse_log(&text)).unwrap_or_default()
    }

    fn wait_root(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.running() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    pub fn stop(self) -> Value {
        let mut members = self.members();
        signal(self.root, SIGTERM);
        let mut forced = 0;
        if !self.wait_root(Duration::from_secs(5)) {
            signal(self.root, SIGKILL);
            forced += 1;
            self.wait_root(Duration::from_secs(5));
        }
        members.extend(probe::live_members(self.root, &self.mark));
        let pids: BTreeSet<u32> = members.iter().map(|m| m.pid).filter(|pid| *pid != self.root).collect();
        if !wait_gone(&pids, Duration::from_secs(5)) {
            let current = probe::processes();
            let left = current.iter().filter(|p| pids.contains(&p.pid) && members.iter().any(|m| m.pid == p.pid && m.name == p.name));
            for proc in left {
                signal(proc.pid, SIGKILL);
                forced += 1;
            }
        }
        let all_gone = wait_gone(&pids, Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&self.profile);
        json!({ "processes": pids.len() + 1, "force_killed": forced, "all_gone": all_gone })
    }
}

fn open_bundle(bundle: &Path, env: &[(String, String)], args: &[String]) -> Result<(), String> {
    let mut command = Command::new("/usr/bin/open");
    command.args(["-g", "-n", "-a"]).arg(bundle);
    for (key, value) in env {
        command.arg("--env").arg(format!("{key}={value}"));
    }
    let status = command.arg("--args").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("open failed: {status}")),
        Err(error) => Err(format!("cannot run open: {error}")),
    }
}

pub fn parse_log(text: &str) -> Vec<Value> {
    text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|v| v.get("ev").is_some()).collect()
}

pub fn milestone(events: &[Value], ev: &str) -> Option<u64> {
    events.iter().find(|e| e["ev"] == ev).and_then(|e| e["t_ns"].as_u64())
}

pub fn command_spans(events: &[Value]) -> Vec<(String, u64)> {
    let mut open: HashMap<u64, (String, u64)> = HashMap::new();
    let mut spans = Vec::new();
    for event in events {
        let (Some(seq), Some(t)) = (event["seq"].as_u64(), event["t_ns"].as_u64()) else { continue };
        let cmd = event["cmd"].as_str().unwrap_or("").to_owned();
        match event["ev"].as_str() {
            Some("command_received") => {
                open.insert(seq, (cmd, t));
            }
            Some("command_replied") => {
                if let Some((cmd, start)) = open.remove(&seq) {
                    spans.push((cmd, t.saturating_sub(start)));
                }
            }
            _ => {}
        }
    }
    spans
}

pub fn assemble_bundle(binary: &Path, root: &Path, out: &Path) -> Result<PathBuf, String> {
    let app = out.join("Orbweave.app");
    let _ = std::fs::remove_dir_all(&app);
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(app.join("Contents/Resources")).map_err(|e| e.to_string())?;
    let plist = std::fs::read_to_string(root.join("packaging/macos/Info.plist")).map_err(|e| e.to_string())?;
    let version = env!("CARGO_PKG_VERSION");
    std::fs::write(app.join("Contents/Info.plist"), plist.replace("@VERSION@", version).replace("@BUILD@", "0"))
        .map_err(|e| e.to_string())?;
    std::fs::write(app.join("Contents/PkgInfo"), "APPL????").map_err(|e| e.to_string())?;
    std::fs::copy(root.join("packaging/macos/AppIcon.icns"), app.join("Contents/Resources/AppIcon.icns")).map_err(|e| e.to_string())?;
    std::fs::copy(binary, macos.join("orbweave")).map_err(|e| e.to_string())?;
    let signed =
        Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if !signed.is_ok_and(|s| s.success()) {
        return Err("ad hoc signing of the bundle failed".into());
    }
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps_output_is_split_into_pid_and_command() {
        let text = "    1 /sbin/launchd\n  412 /Applications/X.app/Contents/MacOS/X --flag a\nbad line\n";
        assert_eq!(
            parse_ps(text),
            vec![(1, "/sbin/launchd".to_string()), (412, "/Applications/X.app/Contents/MacOS/X --flag a".to_string())]
        );
    }

    #[test]
    fn the_chrome_root_is_the_process_without_a_type() {
        let lines = vec![
            (5, "/A/Google Chrome Helper --type=renderer --user-data-dir=/tmp/p1".to_string()),
            (4, "/A/Google Chrome --user-data-dir=/tmp/p1 --no-first-run".to_string()),
            (3, "/A/Google Chrome --user-data-dir=/tmp/p0".to_string()),
        ];
        assert_eq!(find_root(&lines, Browser::Chrome, "--user-data-dir=/tmp/p1"), Some(4));
        let lines = vec![(9, "/w/Orbweave.app/Contents/MacOS/orbweave http://x".to_string())];
        assert_eq!(find_root(&lines, Browser::OrbweaveOpen, "/w/Orbweave.app/Contents/MacOS/orbweave"), Some(9));
    }

    #[test]
    fn bench_logs_give_milestones_and_command_spans() {
        let text = concat!(
            "{\"ev\":\"process_start\",\"t_ns\":100}\n",
            "not json\n",
            "{\"ev\":\"main_entered\",\"t_ns\":130}\n",
            "{\"ev\":\"command_received\",\"t_ns\":200,\"seq\":1,\"cmd\":\"tab.open\"}\n",
            "{\"ev\":\"command_received\",\"t_ns\":210,\"seq\":2,\"cmd\":\"text\"}\n",
            "{\"ev\":\"command_replied\",\"t_ns\":215,\"seq\":2,\"cmd\":\"text\",\"ok\":true}\n",
            "{\"ev\":\"command_replied\",\"t_ns\":260,\"seq\":1,\"cmd\":\"tab.open\",\"ok\":true}\n",
        );
        let events = parse_log(text);
        assert_eq!(events.len(), 6);
        assert_eq!(milestone(&events, "main_entered"), Some(130));
        assert_eq!(milestone(&events, "chrome_ready"), None);
        assert_eq!(command_spans(&events), vec![("text".to_string(), 5), ("tab.open".to_string(), 60)]);
    }

    #[test]
    fn browser_ids_round_trip() {
        for browser in Browser::ALL {
            assert_eq!(Browser::parse(browser.id()), Some(browser));
        }
        assert_eq!(Browser::parse("safari"), None);
    }

    #[test]
    fn an_address_keeps_its_query_when_a_tab_is_asked_for() {
        assert_eq!(encoded("http://a/b?r=1&i=2"), "http%3A%2F%2Fa%2Fb%3Fr%3D1%26i%3D2");
    }

    #[test]
    fn the_debugging_port_is_the_first_line_of_its_file() {
        assert_eq!(debugging_port("51234\n/devtools/browser/abc\n"), Some(51234));
        assert_eq!(debugging_port(""), None);
    }

    #[test]
    fn every_browser_gets_a_profile_inside_the_work_directory() {
        let profile = Path::new("/work/p1");
        let inside = |name: &str| profile.join(name).display().to_string();
        let urls = ["http://127.0.0.1:9/a".to_string()];
        for browser in [Browser::Chromium, Browser::Chrome, Browser::Brave, Browser::Firefox, Browser::Epiphany] {
            let launched = launch_args(browser, profile, &urls);
            assert!(launched.iter().any(|arg| arg.ends_with(&inside("browser"))), "{launched:?}");
            assert_eq!(launched.last(), urls.last());
            if browser.tab_handoff().is_ok() {
                let handed = handoff_args(browser, profile, &urls[0]);
                assert!(handed.iter().any(|arg| arg.ends_with(&inside("browser"))), "{handed:?}");
            }
        }
        assert_eq!(launch_args(Browser::Orbweave, profile, &urls), ["--bench-log", &inside("bench.jsonl"), &urls[0]]);
    }

    #[test]
    fn the_home_directory_moves_into_the_profile_but_the_display_stays_reachable() {
        let env = home_env(Path::new("/work/p1"), |key| (key == "HOME").then(|| "/home/someone".to_string()));
        let get = |key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        for key in ["HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"] {
            assert!(get(key).is_some_and(|value| Path::new(value).starts_with("/work/p1")), "{key}");
        }
        assert_eq!(get("XAUTHORITY"), Some("/home/someone/.Xauthority"));
        let env = home_env(Path::new("/work/p1"), |key| Some(format!("set {key}")));
        assert!(!env.iter().any(|(key, _)| key == "XDG_RUNTIME_DIR" || key == "XAUTHORITY"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn browsers_are_found_in_the_search_path_and_snaps_are_refused() {
        let dir = std::env::temp_dir().join(format!("bench-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let search = [dir.clone()];
        assert!(find(Browser::Firefox, None, &search).unwrap_err().contains("firefox-esr"));
        std::fs::write(dir.join("firefox"), "#!/bin/sh\nexec /snap/bin/firefox \"$@\"\n").unwrap();
        assert!(find(Browser::Firefox, None, &search).unwrap_err().contains("snap"));
        std::fs::write(dir.join("brave"), "#!/bin/sh\n").unwrap();
        assert_eq!(find(Browser::Brave, None, &search), Ok(dir.join("brave")));
        assert_eq!(find(Browser::Chrome, Some(&dir.join("brave")), &[]), Ok(dir.join("brave")));
        assert!(find(Browser::Chrome, Some(&dir.join("gone")), &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
