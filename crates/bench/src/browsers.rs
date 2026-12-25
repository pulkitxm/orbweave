use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::probe;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Orbweave,
    OrbweaveOpen,
    Chrome,
}

impl Browser {
    pub fn id(self) -> &'static str {
        match self {
            Browser::Orbweave => "orbweave",
            Browser::OrbweaveOpen => "orbweave-open",
            Browser::Chrome => "chrome",
        }
    }

    pub fn parse(name: &str) -> Option<Browser> {
        match name {
            "orbweave" => Some(Browser::Orbweave),
            "orbweave-open" => Some(Browser::OrbweaveOpen),
            "chrome" => Some(Browser::Chrome),
            _ => None,
        }
    }

    pub fn is_orbweave(self) -> bool {
        matches!(self, Browser::Orbweave | Browser::OrbweaveOpen)
    }
}

pub const CHROME_FLAGS: [&str; 11] = [
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-sync",
    "--use-mock-keychain",
    "--password-store=basic",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-default-apps",
    "--disable-backgrounding-occluded-windows",
    "--window-position=-30000,-30000",
    "--window-size=1280,800",
];

pub struct Setup {
    pub app: PathBuf,
    pub bundle: Option<PathBuf>,
    pub chrome: Option<PathBuf>,
    pub work: PathBuf,
}

#[derive(Default)]
pub struct Launch {
    pub urls: Vec<String>,
    pub settings: Option<Value>,
    pub env: Vec<(String, String)>,
}

pub struct Session {
    pub browser: Browser,
    pub root: u32,
    pub profile: PathBuf,
    pub spawn_ns: u64,
    pub spawn_wall_us: u64,
    pub log: Option<PathBuf>,
    own_child: bool,
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn orbweave_env(profile: &Path) -> Vec<(String, String)> {
    vec![
        ("ORBWEAVE_DATA_DIR".into(), profile.join("data").display().to_string()),
        ("ORBWEAVE_HIDDEN".into(), "1".into()),
        ("ORBWEAVE_BENCH_LOG".into(), profile.join("bench.jsonl").display().to_string()),
        ("ORBWEAVE_WATCH_PID".into(), std::process::id().to_string()),
        ("ORBWEAVE_KEYCHAIN_SERVICE".into(), "orbweave-bench".into()),
        ("ORBWEAVE_DOWNLOADS_DIR".into(), profile.join("downloads").display().to_string()),
    ]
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
            Browser::Chrome => command.contains(marker) && !command.contains("--type="),
            _ => command.starts_with(marker),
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

pub fn wait_gone(pids: &[u32], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if pids.iter().all(|pid| !orbweave_sys::process::alive(*pid)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Setup {
    pub fn launch(&self, browser: Browser, launch: Launch) -> Result<Session, String> {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let profile = self.work.join(format!("{}-{}-{n}", browser.id(), std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(profile.join("data")).map_err(|e| format!("cannot create the profile: {e}"))?;
        if let Some(settings) = &launch.settings {
            std::fs::write(profile.join("data/settings.json"), settings.to_string()).map_err(|e| format!("cannot write settings: {e}"))?;
        }
        let mut env = orbweave_env(&profile);
        env.extend(launch.env.iter().cloned());
        let spawn_wall_us = orbweave_sys::time::now_us();
        let spawn_ns = orbweave_sys::time::monotonic_ns();
        let (root, own_child, log) = match browser {
            Browser::Orbweave => {
                let environment = crate::spawn::environment(&["ORBWEAVE_AGENT", "ORBWEAVE_URL", "ORBWEAVE_INSTANCE"], &env);
                let (pid, disclaimed) = crate::spawn::spawn_disclaimed(&self.app, &launch.urls, &environment, &profile.join("stderr.log"))
                    .map_err(|e| format!("cannot start orbweave: {e}"))?;
                if !disclaimed {
                    eprintln!("bench: warning: could not disclaim responsibility; WebKit helpers are attributed by process-set diff only");
                }
                (pid, true, Some(profile.join("bench.jsonl")))
            }
            Browser::OrbweaveOpen => {
                let bundle = self.bundle.as_ref().ok_or("no app bundle was assembled")?;
                let mut command = Command::new("/usr/bin/open");
                command.args(["-g", "-n", "-a"]).arg(bundle);
                for (key, value) in &env {
                    command.arg("--env").arg(format!("{key}={value}"));
                }
                command.arg("--args").args(&launch.urls).stdout(Stdio::null()).stderr(Stdio::null());
                let status = command.status().map_err(|e| format!("cannot run open: {e}"))?;
                if !status.success() {
                    return Err(format!("open failed: {status}"));
                }
                let marker = bundle.join("Contents/MacOS/orbweave").display().to_string();
                let root = poll_root(browser, &marker, Duration::from_secs(15)).ok_or("the orbweave app did not start")?;
                (root, false, Some(profile.join("bench.jsonl")))
            }
            Browser::Chrome => {
                let chrome = self.chrome.as_ref().ok_or("Chrome is not installed")?;
                let data = profile.join("chrome");
                let marker = format!("--user-data-dir={}", data.display());
                let mut command = Command::new("/usr/bin/open");
                command.args(["-g", "-n", "-a"]).arg(chrome).arg("--args").arg(&marker).args(CHROME_FLAGS).args(&launch.urls);
                let status = command.stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| format!("cannot run open: {e}"))?;
                if !status.success() {
                    return Err(format!("open failed: {status}"));
                }
                let root = poll_root(browser, &marker, Duration::from_secs(15)).ok_or("Chrome did not start")?;
                (root, false, None)
            }
        };
        Ok(Session { browser, root, profile, spawn_ns, spawn_wall_us, log, own_child })
    }

    pub fn cli(&self, session: &Session, agent: &str, args: &[String]) -> (u64, Result<Value, String>) {
        let mut command = Command::new(&self.app);
        command.arg("--json").arg("--no-launch").args(args).stdin(Stdio::null());
        command.env("ORBWEAVE_DATA_DIR", session.profile.join("data")).env("ORBWEAVE_AGENT", agent);
        command.env("ORBWEAVE_KEYCHAIN_SERVICE", "orbweave-bench");
        let start = orbweave_sys::time::monotonic_ns();
        let out = command.output();
        let spent = orbweave_sys::time::monotonic_ns() - start;
        let result = match out {
            Ok(out) if out.status.success() => serde_json::from_slice(&out.stdout).map_err(|e| format!("bad JSON from the CLI: {e}")),
            Ok(out) => Err(format!("exit {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())),
            Err(error) => Err(error.to_string()),
        };
        (spent, result)
    }
}

impl Session {
    pub fn members(&self) -> Vec<probe::Member> {
        probe::live_tree(self.root)
    }

    pub fn log_events(&self) -> Vec<Value> {
        self.log.as_ref().and_then(|path| std::fs::read_to_string(path).ok()).map(|text| parse_log(&text)).unwrap_or_default()
    }

    fn wait_root(&self, timeout: Duration) -> bool {
        if !self.own_child {
            return wait_gone(&[self.root], timeout);
        }
        let deadline = Instant::now() + timeout;
        loop {
            if crate::spawn::reaped(self.root) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn stop(self) -> Value {
        let members = self.members();
        let pids: Vec<u32> = members.iter().map(|m| m.pid).collect();
        signal(self.root, SIGTERM);
        let root_gone = self.wait_root(Duration::from_secs(5));
        let mut forced = Vec::new();
        if !root_gone {
            signal(self.root, SIGKILL);
            forced.push(self.root);
            self.wait_root(Duration::from_secs(5));
        }
        if !wait_gone(&pids, Duration::from_secs(5)) {
            let current = probe::processes();
            for member in &members {
                if current.iter().any(|p| p.pid == member.pid && p.name == member.name) {
                    signal(member.pid, SIGKILL);
                    forced.push(member.pid);
                }
            }
        }
        let all_gone = wait_gone(&pids, Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&self.profile);
        json!({ "processes": pids.len(), "force_killed": forced.len(), "all_gone": all_gone })
    }
}

pub fn parse_log(text: &str) -> Vec<Value> {
    text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|v| v.get("ev").is_some()).collect()
}

pub fn milestone(events: &[Value], ev: &str) -> Option<u64> {
    events.iter().find(|e| e["ev"] == ev).and_then(|e| e["t_ns"].as_u64())
}

pub fn command_spans(events: &[Value]) -> Vec<(String, u64)> {
    let mut open: std::collections::HashMap<u64, (String, u64)> = std::collections::HashMap::new();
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
        for browser in [Browser::Orbweave, Browser::OrbweaveOpen, Browser::Chrome] {
            assert_eq!(Browser::parse(browser.id()), Some(browser));
        }
        assert_eq!(Browser::parse("safari"), None);
    }
}
