use crate::role::LaunchOptions;

pub const MODES: &[&str] = &["auto", "xvfb", "none"];
pub const HEADLESS_HOSTS: (&str, &str) = ("ORBWEAVE_HEADLESS", "1");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Display {
    Existing,
    Virtual(String),
    Missing(String),
    NotNeeded,
}

pub fn needs_virtual_display(mode: &str, display: Option<&str>, wayland: Option<&str>) -> bool {
    match mode {
        "xvfb" => true,
        "none" => false,
        _ => cfg!(all(unix, not(target_os = "macos"))) && display.is_none_or(str::is_empty) && wayland.is_none_or(str::is_empty),
    }
}

pub fn prepare(mut options: LaunchOptions) -> LaunchOptions {
    let Some(mode) = options.headless.clone() else {
        return options;
    };
    options.hidden = true;
    options.agents_only = true;
    if let Some((name, value)) = host_environment(std::env::var_os(HEADLESS_HOSTS.0).is_some()) {
        unsafe { std::env::set_var(name, value) };
    }
    match display(&mode) {
        Display::Virtual(name) => eprintln!("orbweave: headless on virtual display {name}"),
        Display::Missing(reason) => eprintln!("orbweave: headless mode has no display: {reason}"),
        Display::Existing | Display::NotNeeded => {}
    }
    options
}

pub fn host_environment(already_set: bool) -> Option<(&'static str, &'static str)> {
    (cfg!(all(unix, not(target_os = "macos"))) && !already_set).then_some(HEADLESS_HOSTS)
}

fn display(mode: &str) -> Display {
    let current = std::env::var("DISPLAY").ok();
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    if !needs_virtual_display(mode, current.as_deref(), wayland.as_deref()) {
        return if current.is_some() || wayland.is_some() { Display::Existing } else { Display::NotNeeded };
    }
    start_xvfb()
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn prctl(option: std::ffi::c_int, ...) -> std::ffi::c_int;
}

#[cfg(target_os = "linux")]
fn die_with_parent(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    const PR_SET_PDEATHSIG: std::ffi::c_int = 1;
    const SIGTERM: std::ffi::c_ulong = 15;
    unsafe {
        command.pre_exec(|| {
            prctl(PR_SET_PDEATHSIG, SIGTERM, 0 as std::ffi::c_ulong, 0 as std::ffi::c_ulong, 0 as std::ffi::c_ulong);
            Ok(())
        });
    }
}

#[cfg(all(unix, not(target_os = "macos"), not(target_os = "linux")))]
fn die_with_parent(_command: &mut std::process::Command) {}

#[cfg(all(unix, not(target_os = "macos")))]
fn start_xvfb() -> Display {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let mut command = Command::new("Xvfb");
    command
        .args(["-displayfd", "1", "-screen", "0", "1920x1080x24", "-nolisten", "tcp", "-terminate"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    die_with_parent(&mut command);
    let child = command.spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return Display::Missing(format!("Xvfb could not start: {error}; install xvfb or run under xvfb-run")),
    };
    let Some(stdout) = child.stdout.take() else {
        return Display::Missing("Xvfb gave no display number".into());
    };
    let mut line = String::new();
    if BufReader::new(stdout).read_line(&mut line).is_err() || line.trim().is_empty() {
        let _ = child.kill();
        return Display::Missing("Xvfb gave no display number".into());
    }
    let name = format!(":{}", line.trim());
    unsafe { std::env::set_var("DISPLAY", &name) };
    std::mem::forget(child);
    Display::Virtual(name)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn start_xvfb() -> Display {
    Display::NotNeeded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_launches_hide_every_window() {
        let options = prepare(LaunchOptions { headless: Some("none".into()), ..LaunchOptions::default() });
        assert!(options.hidden);
        assert!(options.agents_only);
        let normal = prepare(LaunchOptions::default());
        assert!(!normal.hidden);
    }

    #[test]
    fn headless_runs_map_background_hosts_on_linux_unless_the_user_chose() {
        let expected = cfg!(all(unix, not(target_os = "macos"))).then_some(HEADLESS_HOSTS);
        assert_eq!(host_environment(false), expected);
        assert_eq!(host_environment(true), None);
    }

    #[test]
    fn virtual_displays_start_only_when_needed() {
        assert!(needs_virtual_display("xvfb", Some(":0"), None));
        assert!(!needs_virtual_display("none", None, None));
        assert!(!needs_virtual_display("auto", Some(":0"), None));
        assert!(!needs_virtual_display("auto", None, Some("wayland-0")));
        assert_eq!(needs_virtual_display("auto", None, None), cfg!(all(unix, not(target_os = "macos"))));
    }
}
