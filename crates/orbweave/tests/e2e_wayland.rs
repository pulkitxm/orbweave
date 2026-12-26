#![cfg(target_os = "linux")]

mod support;

use std::fs::File;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use support::TempDir;

const WAIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn until<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(started.elapsed() < WAIT, "waited too long for {what}");
        std::thread::sleep(POLL);
    }
}

#[test]
fn every_window_names_the_desktop_entry_to_the_compositor() {
    let data = TempDir::new("wayland");
    let folder = data.path();
    let weston = Command::new("weston")
        .args(["--backend=headless", "--socket=orbweave-test", "--idle-time=0"])
        .env("XDG_RUNTIME_DIR", folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(weston) = weston else {
        eprintln!("skipped: weston is not installed, so there is no Wayland compositor to ask");
        return;
    };
    let _weston = Running(weston);
    until("weston to start", || folder.join("orbweave-test").exists().then_some(()));
    let log = folder.join("protocol.log");
    let _app = Running(
        support::command(folder)
            .env("XDG_RUNTIME_DIR", folder)
            .env("HOME", folder)
            .env("GDK_BACKEND", "wayland")
            .env("WAYLAND_DISPLAY", "orbweave-test")
            .env("WAYLAND_DEBUG", "1")
            .env_remove("DISPLAY")
            .env_remove("ORBWEAVE_HIDDEN")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(&log).expect("a log"))
            .spawn()
            .expect("start the browser"),
    );
    let ids = || -> Vec<String> {
        let text = std::fs::read(&log).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        text.lines().filter_map(|line| Some(line.split_once("set_app_id(\"")?.1.split('"').next()?.to_owned())).collect()
    };
    let opened = |count: usize| {
        until("the window to be named", || {
            let ids = ids();
            assert!(ids.iter().all(|id| id == "page.pulkit.orbweave"), "{ids:?}");
            (ids.len() >= count).then_some(ids.len())
        })
    };
    let first = opened(1);
    until("the browser to answer", || {
        let args = ["window", "new", "--no-launch"];
        support::command(folder)
            .env("XDG_RUNTIME_DIR", folder)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .ok()?
            .status
            .success()
            .then_some(())
    });
    opened(first + 1);
}
