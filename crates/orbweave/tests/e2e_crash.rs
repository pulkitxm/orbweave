#[cfg(target_os = "linux")]
mod secure;
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::commands::surfaces::audit::verify_chain;
use orbweave::server::RUN;
use orbweave_core::State;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};
use support::TempDir;

const WAIT: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(50);

static RUNS: Mutex<()> = Mutex::new(());

struct Pages {
    server: Server,
    loads: Arc<Mutex<Vec<String>>>,
}

impl Pages {
    fn start() -> Pages {
        let loads = Arc::new(Mutex::new(Vec::new()));
        let seen = loads.clone();
        let router = Router::new().get("/page/{name}", move |req: Request, ex: &mut Exchange<'_>| {
            let name = req.param("name").unwrap_or("page").to_owned();
            seen.lock().expect("the loads").push(name.clone());
            let body = format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>{name}</title></head><body><h1>{name}</h1><div style=\"height:6000px\"></div></body></html>"
            );
            ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(body.into_bytes()))
        });
        let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the pages");
        Pages { server, loads }
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn loads(&self, name: &str) -> usize {
        self.loads.lock().expect("the loads").iter().filter(|load| *load == name).count()
    }

    fn url(&self, name: &str) -> String {
        format!("http://{}/page/{name}", self.server.local_addr())
    }
}

struct Desk {
    child: Option<Child>,
    data: TempDir,
    starts: usize,
    _guard: MutexGuard<'static, ()>,
}

impl Desk {
    fn new() -> Desk {
        let guard = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
        Desk { child: None, data: TempDir::new("crash"), starts: 0, _guard: guard }
    }

    fn started() -> Desk {
        let mut desk = Desk::new();
        desk.start();
        desk
    }

    fn file(&self, name: &str) -> PathBuf {
        self.data.path().join(name)
    }

    fn log(&self, start: usize) -> PathBuf {
        self.file(&format!("stderr-{start}.txt"))
    }

    fn said(&self) -> String {
        std::fs::read_to_string(self.log(self.starts)).unwrap_or_default()
    }

    fn start(&mut self) {
        self.starts += 1;
        let log = std::fs::File::create(self.log(self.starts)).expect("a log");
        let child = support::command(self.data.path()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn();
        self.child = Some(child.expect("start the browser"));
        let run = RunDir::new(self.file("run"));
        self.eventually("the browser to be ready", |desk| {
            let child = desk.child.as_ref().map(Child::id);
            run.live_endpoint().ok().flatten().filter(|endpoint| Some(endpoint.pid) == child)
        });
    }

    #[track_caller]
    fn eventually<T>(&mut self, what: &str, mut probe: impl FnMut(&mut Desk) -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = probe(self) {
                return found;
            }
            assert!(started.elapsed() < WAIT, "timed out waiting for {what}; the browser said: {}", self.said());
            std::thread::sleep(PAUSE);
        }
    }

    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn crash(&mut self) {
        self.kill();
        self.start();
    }

    fn call_as(&self, hello: Value, id: &str, args: Value) -> Result<Value, String> {
        call(self.data.path(), hello, id, args)
    }

    fn call(&self, id: &str, args: Value) -> Result<Value, String> {
        self.call_as(person(), id, args)
    }

    #[track_caller]
    fn ok(&self, id: &str, args: Value) -> Value {
        self.call(id, args.clone()).unwrap_or_else(|error| panic!("{id} {args} failed: {error}"))
    }

    fn open(&self, url: &str) -> String {
        self.ok("tab.open", json!({ "url": url, "background": false }))["tab"].as_str().expect("a tab id").to_owned()
    }

    fn tabs(&self) -> BTreeSet<String> {
        let listed = self.ok("tabs.list", json!({ "scope": "user" }));
        listed["tabs"].as_array().expect("tabs").iter().filter_map(|tab| tab["tab"].as_str().map(str::to_owned)).collect()
    }

    fn saved(&self) -> Option<State> {
        saved(self.data.path())
    }

    fn kept_copies(&self) -> Vec<String> {
        let names = std::fs::read_dir(self.data.path()).expect("the data folder").flatten();
        names.map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name.contains(".corrupt-")).collect()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.kill();
    }
}

fn person() -> Value {
    json!({ "client": "cli", "human": true })
}

fn helper() -> Value {
    json!({ "client": "cli", "human": false, "agent": "helper" })
}

fn call(data: &Path, hello: Value, id: &str, args: Value) -> Result<Value, String> {
    let endpoint = RunDir::new(data.join("run")).live_endpoint().ok().flatten().ok_or("no browser is running")?;
    let mut connection = Connection::open(&endpoint, &hello).map_err(|error| error.to_string())?;
    let reply = connection.request(RUN, json!({ "id": id, "args": args })).map_err(|error| error.to_string())?;
    reply.get("ok").cloned().ok_or_else(|| reply.to_string())
}

fn saved(data: &Path) -> Option<State> {
    ["state.json", "state.previous.json"]
        .iter()
        .find_map(|name| std::fs::read(data.join(name)).ok())
        .map(|bytes| serde_json::from_slice(&bytes).expect("a state file on disk is always whole"))
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

fn from_env(name: &str, usual: u64) -> u64 {
    std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(usual)
}

fn use_until_it_dies(data: &Path, pages: &Pages, dice: &mut Dice, visit: &mut u64) {
    let mut open: Vec<String> = Vec::new();
    loop {
        *visit += 1;
        let step = match dice.roll(8) {
            0 | 1 if open.len() > 3 => {
                let tab = open.swap_remove(dice.roll(open.len() as u64) as usize);
                call(data, person(), "tab.close", json!({ "tab": tab }))
            }
            2 if open.len() > 2 => call(data, person(), "split.create", json!({ "tabs": [open[0], open[1]] })),
            3 if !open.is_empty() => call(data, person(), "tab.pin", json!({ "tab": open[0] })),
            4 => call(data, person(), "settings.set", json!({ "key": "tabs.sleep_after_minutes", "value": 10 + *visit % 50 })),
            5 => call(data, helper(), "tabs.list", json!({})),
            _ => call(data, person(), "tab.open", json!({ "url": pages.url(&visit.to_string()), "background": false })),
        };
        match step {
            Ok(value) => open.extend(value["tab"].as_str().filter(|_| value["url"].is_string()).map(str::to_owned)),
            Err(_) if RunDir::new(data.join("run")).live_endpoint().ok().flatten().is_none() => return,
            Err(_) => {}
        }
        open.sort();
        open.dedup();
    }
}

fn unfinished(data: &Path) -> Vec<String> {
    let names = std::fs::read_dir(data).into_iter().flatten().flatten();
    names.map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name.contains(".tmp-")).collect()
}

fn tab_ids(state: &State) -> BTreeSet<String> {
    state.all_tabs().iter().map(|(_, tab)| tab.id.clone()).collect()
}

fn lines(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let whole = text.rfind('\n').map_or("", |end| &text[..end]);
    whole.lines().map(str::to_owned).collect()
}

fn audit_lines(data: &Path) -> Vec<String> {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(data.join("audit")).map(|names| names.flatten().map(|entry| entry.path()).collect()).unwrap_or_default();
    files.sort();
    files.iter().flat_map(|file| lines(file)).collect()
}

#[test]
fn killing_the_browser_at_any_moment_loses_nothing_that_was_written() {
    let rounds = from_env("ORBWEAVE_KILL_ROUNDS", 6);
    let seed = from_env("ORBWEAVE_KILL_SEED", 0x5eed);
    let mut dice = Dice(seed);
    let pages = Pages::start();
    let mut desk = Desk::started();
    let mut visit = 0;
    let mut saves = 0;
    for round in 0..rounds {
        let mut child = desk.child.take().expect("a running browser");
        let before = saved(desk.data.path());
        let data = desk.data.path().to_path_buf();
        let (delay, mid_write) = (Duration::from_millis(dice.roll(1800)), round % 2 == 1);
        std::thread::scope(|scope| {
            scope.spawn(|| use_until_it_dies(&data, &pages, &mut dice, &mut visit));
            std::thread::sleep(delay);
            let started = Instant::now();
            while mid_write && unfinished(&data).is_empty() && started.elapsed() < WAIT {
                std::hint::spin_loop();
            }
            child.kill().expect("kill the browser");
            child.wait().expect("the browser ends");
        });
        let what = format!("seed {seed} round {round}");
        let state = desk.saved();
        saves += u32::from(state != before);
        let (history, audit) = (lines(&desk.file("history.jsonl")), audit_lines(&data));
        let unfinished = unfinished(&data);
        let settings: Option<Value> =
            std::fs::read(desk.file("settings.json")).ok().map(|bytes| serde_json::from_slice(&bytes).expect("whole settings"));
        desk.start();
        assert!(desk.kept_copies().is_empty(), "{what}: a killed browser left a damaged file: {:?}", desk.kept_copies());
        if let Some(state) = state {
            assert_eq!(desk.tabs(), tab_ids(&state), "{what}: tabs");
        }
        if let Some(settings) = settings {
            let now = desk.ok("settings.get", json!({ "key": "tabs.sleep_after_minutes" }));
            assert_eq!(now["value"], settings["tabs"]["sleep_after_minutes"], "{what}: settings");
        }
        assert!(lines(&desk.file("history.jsonl")).starts_with(&history), "{what}: history");
        desk.call_as(helper(), "tabs.list", json!({})).expect("an agent call");
        let audited = audit_lines(&data);
        assert!(audited.starts_with(&audit), "{what}: the audit log");
        let chain: Vec<&str> = audited.iter().map(String::as_str).collect();
        assert_eq!(verify_chain(&chain), Ok(()), "{what}: the audit chain");
        let stay: Vec<&String> = unfinished.iter().filter(|name| data.join(name).exists()).collect();
        assert!(stay.is_empty(), "{what}: unfinished files stay behind: {stay:?}");
    }
    assert!(saves > 0, "no round saved anything");
}

#[test]
fn a_crash_brings_back_windows_spaces_splits_pins_and_closed_tabs() {
    let pages = Pages::start();
    let mut desk = Desk::started();
    let pinned = desk.open(&pages.url("pinned"));
    desk.ok("tab.pin", json!({ "tab": pinned }));
    let (left, right) = (desk.open(&pages.url("left")), desk.open(&pages.url("right")));
    desk.ok("split.create", json!({ "tabs": [left, right], "layout": "rows" }));
    let gone = desk.open(&pages.url("gone"));
    desk.ok("tab.close", json!({ "tab": gone }));
    let space = desk.ok("space.create", json!({ "name": "Garden", "switch": true }))["space"].clone();
    let other = desk.open(&pages.url("other"));
    desk.ok("window.new", json!({}));
    desk.open(&pages.url("second"));
    desk.eventually("everything to be saved", |desk| {
        desk.saved().filter(|state| state.windows.len() == 2 && state.closed.len() == 1 && state.spaces.len() == 3)
    });
    let before = desk.saved().expect("a saved state");
    desk.crash();
    let after = desk.eventually("the second window", |desk| {
        desk.ok("tab.show", json!({ "tab": other }));
        desk.saved().filter(|state| state.windows.len() == 2)
    });
    assert_eq!(tab_ids(&after), tab_ids(&before));
    let home = after.space_of(&left).expect("the split's Space");
    assert!(home.is_pinned(&pinned));
    assert_eq!(home.splits.len(), 1);
    assert_eq!((home.splits[0].tabs.as_slice(), home.splits[0].layout), (&[left, right][..], orbweave_core::SplitLayout::Rows));
    assert_eq!(json!(after.space_of(&other).expect("the new Space").id), space);
    let reopened = desk.ok("tab.reopen", json!({}));
    assert_eq!(reopened["url"], json!(pages.url("gone")));
    assert!(!tab_ids(&before).contains(reopened["tab"].as_str().expect("a tab id")));
}

#[cfg(not(windows))]
#[test]
fn a_crash_keeps_the_back_history_and_the_scroll_position() {
    let pages = Pages::start();
    let mut desk = Desk::started();
    let tab = desk.open(&pages.url("first"));
    desk.ok("navigate", json!({ "tab": tab, "url": pages.url("second") }));
    let scrolled =
        |desk: &Desk| desk.call("evaluate", json!({ "tab": tab, "js": "return scrollY;" })).is_ok_and(|at| at["value"] == json!(2500));
    desk.ok("evaluate", json!({ "tab": tab, "js": "window.scrollTo(0, 2500); return scrollY;" }));
    let _ = std::fs::remove_file(desk.file("tab-history.json"));
    desk.open(&pages.url("other"));
    desk.eventually("the tab history to be saved", |desk| desk.file("tab-history.json").exists().then_some(()));
    desk.crash();
    desk.ok("tab.show", json!({ "tab": tab }));
    desk.eventually("the scroll position", |desk| scrolled(desk).then_some(()));
    let back = desk.ok("history.nav", json!({ "tab": tab, "action": "back" }));
    assert_eq!(back["url"], json!(pages.url("first")));
}

#[test]
fn a_backup_holds_the_history_and_a_restore_brings_it_back() {
    let pages = Pages::start();
    let desk = Desk::started();
    desk.open(&pages.url("garden"));
    let found = |desk: &Desk| desk.ok("history.search", json!({ "query": "garden" })).to_string().contains("/page/garden");
    let mut desk = desk;
    desk.eventually("the visit", |desk| found(desk).then_some(()));
    let target = format!("folder:{}", desk.file("copies").display());
    desk.ok("backup.run", json!({ "target": target, "exclude": ["sessions"], "password": "synthetic" }));
    desk.ok("history.clear", json!({}));
    assert!(!found(&desk));
    desk.ok("backup.restore", json!({ "bundle": "latest", "target": target, "password": "synthetic" }));
    assert!(found(&desk));
}

#[test]
fn damaged_files_never_stop_the_browser_and_are_kept() {
    let pages = Pages::start();
    let mut desk = Desk::started();
    let tab = desk.open(&pages.url("kept"));
    desk.ok("settings.set", json!({ "key": "tabs.sleep_after_minutes", "value": 77 }));
    desk.eventually("the tab to be saved", |desk| desk.saved().filter(|state| state.find_tab(&tab).is_some()));
    let settings_hold =
        |desk: &Desk, value: &str| std::fs::read_to_string(desk.file("settings.json")).ok().filter(|text| text.contains(value));
    desk.eventually("the setting to be saved", |desk| settings_hold(desk, "\"sleep_after_minutes\": 77"));
    desk.ok("settings.set", json!({ "key": "tabs.max_awake_tabs", "value": 33 }));
    desk.eventually("the second setting to be saved", |desk| settings_hold(desk, "\"max_awake_tabs\": 33"));
    desk.open(&pages.url("later"));
    desk.eventually("a second save", |desk| {
        desk.saved().filter(|state| state.all_tabs().iter().any(|(_, tab)| tab.url.ends_with("later")))
    });
    let names = ["state.json", "settings.json", "history.jsonl", "downloads.json", "tab-history.json", "watchers.json"];
    let damages: [&[u8]; 4] = [b"", b"{\"spaces\": [", b"\0\0\0\0\0\0\0\0", b"[\xff\xfe]\n"];
    for damage in damages {
        desk.kill();
        for name in names {
            std::fs::write(desk.file(name), damage).expect("damage a file");
        }
        let before = desk.kept_copies().len();
        desk.start();
        assert!(desk.tabs().contains(&tab), "{damage:?}: the tab is back");
        assert_eq!(desk.ok("settings.get", json!({ "key": "tabs.sleep_after_minutes" }))["value"], json!(77), "{damage:?}");
        assert!(desk.ok("history.search", json!({ "query": "kept" })).to_string().contains("/page/kept"), "{damage:?}: history");
        assert!(desk.kept_copies().len() >= before + names.len() - 1, "{damage:?}: {:?}", desk.kept_copies());
        let kept = desk.kept_copies().len();
        desk.crash();
        assert_eq!(desk.kept_copies().len(), kept, "{damage:?}: the damage is told once");
    }
}

#[test]
fn starts_at_the_same_moment_share_one_browser() {
    let mut desk = Desk::new();
    let mut starts: Vec<Child> = (0..4)
        .map(|_| {
            let mut command = support::command(desk.data.path());
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("start the browser")
        })
        .collect();
    let winner = desk.eventually("one browser", |_| {
        let running: Vec<usize> = (0..starts.len()).filter(|at| starts[*at].try_wait().expect("a start").is_none()).collect();
        (running.len() == 1).then(|| running[0])
    });
    desk.child = Some(starts.remove(winner));
    let pid = desk.child.as_ref().map(Child::id);
    let run = RunDir::new(desk.file("run"));
    desk.eventually("the browser to be ready", |_| run.live_endpoint().ok().flatten().filter(|endpoint| Some(endpoint.pid) == pid));
    for mut start in starts {
        assert!(start.wait().expect("a start ends").success(), "a second start hands over and ends well");
    }
    assert!(desk.kept_copies().is_empty());
    assert!(!desk.tabs().is_empty());
}

#[cfg(target_os = "linux")]
mod pages {
    use super::*;
    use crate::secure::SelfSigned;
    use crate::support::display;

    fn page_processes(desk: &Desk) -> BTreeSet<u32> {
        display::page_processes(desk.child.as_ref().expect("a running browser").id())
    }

    fn signal(pid: u32, name: &str) {
        let status = std::process::Command::new("/bin/kill").args([format!("-{name}"), pid.to_string()]).status();
        assert!(status.expect("send a signal").success());
    }

    fn page_of(desk: &mut Desk, open: impl FnOnce(&Desk) -> String) -> (String, u32) {
        let tab = open(desk);
        let page = page_process(desk, &tab);
        (tab, page)
    }

    fn page_process(desk: &mut Desk, tab: &str) -> u32 {
        desk.eventually("the process of the page", |desk| {
            let found = desk.call("perf.metrics", json!({ "tab": tab })).ok()?;
            found["process"].as_u64().and_then(|process| u32::try_from(process).ok())
        })
    }

    fn open_as_helper(desk: &Desk, url: &str) -> String {
        let opened = desk.call_as(helper(), "tab.open", json!({ "url": url })).expect("the helper opens a tab");
        opened["tab"].as_str().expect("a tab id").to_owned()
    }

    fn heading(desk: &Desk, hello: Value, tab: &str) -> Result<Value, String> {
        desk.call_as(hello, "evaluate", json!({ "tab": tab, "js": "return document.querySelector('h1').textContent;" }))
    }

    #[test]
    fn a_crashed_page_says_so_stays_put_and_comes_back_with_its_history() {
        let pages = Pages::start();
        let mut desk = Desk::started();
        let other = desk.open(&pages.url("other"));
        let tab = desk.open(&pages.url("first"));
        desk.ok("navigate", json!({ "tab": tab, "url": pages.url("second") }));
        let page = page_process(&mut desk, &tab);
        signal(page, "KILL");
        let refused = desk.eventually("the crash to be known", |desk| heading(desk, person(), &tab).err());
        assert!(refused.contains("crashed") && refused.contains("history_nav reload"), "{refused}");
        assert!(heading(&desk, person(), &other).is_ok(), "the other tab works");
        assert!(desk.tabs().is_superset(&BTreeSet::from([tab.clone(), other])), "both tabs stay");
        assert_eq!(pages.loads("second"), 1, "nothing reloads by itself");
        let reloaded = desk.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
        assert_eq!(reloaded["url"], json!(pages.url("second")));
        assert_eq!(pages.loads("second"), 2);
        assert!(heading(&desk, person(), &tab).is_ok());
        let back = desk.ok("history.nav", json!({ "tab": tab, "action": "back" }));
        assert_eq!(back["url"], json!(pages.url("first")));
    }

    #[test]
    fn a_helper_waiting_on_a_page_that_crashes_hears_of_it() {
        let pages = Pages::start();
        let mut desk = Desk::started();
        desk.ok("settings.set", json!({ "key": "agents.confirm_sensitive", "value": false }));
        let (tab, page) = page_of(&mut desk, |desk| open_as_helper(desk, &pages.url("work")));
        let data = desk.data.path().to_path_buf();
        let waiting = {
            let tab = tab.clone();
            std::thread::spawn(move || {
                call(&data, helper(), "evaluate", json!({ "tab": tab, "js": "document.title = 'busy'; await new Promise(() => {});" }))
            })
        };
        desk.eventually("the script to run", |desk| {
            let tabs = desk.ok("tabs.list", json!({ "scope": "all" }));
            tabs.to_string().contains("busy").then_some(())
        });
        signal(page, "KILL");
        let error = waiting.join().expect("the call ends").expect_err("the page crashed");
        assert!(error.contains("crashed"), "{error}");
        let again = heading(&desk, helper(), &tab).expect_err("the page is still gone");
        assert!(again.contains("crashed"), "{again}");
        assert!(!desk.tabs().contains(&tab), "a helper's tab stays out of the person's windows");
        desk.call_as(helper(), "navigate", json!({ "tab": tab, "url": pages.url("next") })).expect("the helper moves on");
        assert!(heading(&desk, helper(), &tab).is_ok());
    }

    #[test]
    fn a_hung_page_is_reported_and_returns_when_it_answers_again() {
        let pages = Pages::start();
        let mut desk = Desk::started();
        let (tab, page) = page_of(&mut desk, |desk| desk.open(&pages.url("stuck")));
        signal(page, "STOP");
        for _ in 0..2 {
            let error = heading(&desk, person(), &tab).expect_err("the page hangs");
            assert!(error.contains("does not respond"), "{error}");
        }
        signal(page, "CONT");
        let title = desk.eventually("the page to answer", |desk| heading(desk, person(), &tab).ok());
        assert_eq!(title["value"], json!("stuck"));
        assert!(page_processes(&desk).contains(&page), "it is the same page, not a new one");
        signal(page, "STOP");
        heading(&desk, person(), &tab).expect_err("the page hangs again");
        desk.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
        assert!(heading(&desk, person(), &tab).is_ok());
        assert!(!page_processes(&desk).contains(&page), "the hung process is gone");
    }

    #[test]
    fn a_page_that_dies_behind_a_certificate_page_opens_again_on_the_way_back() {
        let pages = Pages::start();
        let mut desk = Desk::started();
        let (tab, page) = page_of(&mut desk, |desk| desk.open(&pages.url("before")));
        let site = SelfSigned::start();
        desk.call("navigate", json!({ "tab": tab, "url": site.url() })).expect_err("a bad certificate");
        signal(page, "KILL");
        std::thread::sleep(Duration::from_secs(1));
        desk.ok("history.nav", json!({ "tab": tab, "action": "back" }));
        let title = desk.eventually("the page before", |desk| heading(desk, person(), &tab).ok());
        assert_eq!(title["value"], json!("before"));
    }

    #[test]
    fn the_window_comes_back_when_every_page_process_dies() {
        let pages = Pages::start();
        let mut desk = Desk::started();
        let tab = desk.open(&pages.url("kept"));
        page_processes(&desk).into_iter().for_each(|pid| signal(pid, "KILL"));
        desk.eventually("the crash to be known", |desk| heading(desk, person(), &tab).err());
        desk.eventually("the window to load again", |desk| (page_processes(desk).len() == ["window", "tab"].len()).then_some(()));
        desk.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
        assert!(heading(&desk, person(), &tab).is_ok());
    }
}
