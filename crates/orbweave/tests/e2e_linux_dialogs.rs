#![cfg(target_os = "linux")]

mod support;

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};
use support::display::{self, OwnDisplay, half, padded, word};
use support::{Seat, TempDir};

const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);
const QUIET: Duration = Duration::from_millis(1400);
const MIDDLE: (i16, i16) = (700, 450);
const PAGE_EDGE: (i16, i16) = (320, 100);
const PAGE_COLOR: [u8; 3] = [0xcc, 0xee, 0xdd];
const BUTTON_COLORS: [[u8; 3]; 2] = [[0x4f, 0x46, 0xe5], [0x5b, 0x54, 0xe8]];
const BUTTON_PATCH: usize = 6;
const SIDEBAR: (u16, u16) = (300, 700);
const ABOVE_PAGE: (u16, u16) = (1000, 160);
const SEATLESS_KEYBOARD: &str = "gdk_seat_get_keyboard: assertion 'GDK_IS_SEAT (seat)' failed";

const ESCAPE: u8 = 9;
const RETURN: u8 = 36;

const PAGES: &[(&str, &str)] = &[
    ("plain", ""),
    ("alert", "alert('hello'); document.title = 'alerted'"),
    ("confirm", "document.title = String(confirm('sure?'))"),
    ("prompt", "document.title = 'name ' + prompt('name?', 'Ada')"),
    ("twice", "document.title = [confirm('first'), confirm('second '.repeat(20))].join()"),
    ("file", "document.querySelector('input').click()"),
    ("print", "print()"),
    ("location", "navigator.geolocation.getCurrentPosition(() => {}, (error) => { document.title = 'refused ' + error.code; })"),
    ("full", "document.documentElement.requestFullscreen()"),
    ("leave", "document.title = 'touched'"),
];

const PAGE_SCRIPT: &str = "addEventListener('cancel', () => { document.title = 'cancelled'; }, true); addEventListener('fullscreenchange', () => { document.title = document.fullscreenElement ? 'entered' : 'left'; }); if (document.title === 'leave') addEventListener('beforeunload', (event) => event.preventDefault());";

struct Pages {
    server: Server,
}

impl Pages {
    fn start() -> Pages {
        let router = Router::new()
            .get("/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or("plain").to_owned();
                let action = PAGES.iter().find(|(known, _)| *known == name).map_or("", |(_, action)| *action);
                let html = format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>{name}</title><body style=\"height:95vh;background:#cceedd\"><h1>{name}</h1><input type=\"file\" hidden><script>{PAGE_SCRIPT} document.querySelector('input').addEventListener('click', (event) => event.stopPropagation()); document.addEventListener('click', () => {{ {action} }});</script></body>"
                );
                ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes()))
            })
            .get("/files/report.txt", |_req: Request, ex: &mut Exchange<'_>| {
                let response = Response::new(200).header("Content-Type", "application/octet-stream");
                ex.respond(response.header("Content-Disposition", "attachment; filename=\"report.txt\"").body(b"synthetic\n".to_vec()))
            })
            .get("/staff/door", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(401).header("WWW-Authenticate", "Basic realm=\"Staff\"").body(b"denied".to_vec()))
            });
        Pages { server: Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts") }
    }

    fn url(&self, name: &str) -> String {
        format!("http://{}/{name}", self.server.local_addr())
    }
}

struct Screen {
    stream: UnixStream,
    root: u32,
    test_extension: u8,
}

impl Screen {
    fn open(display: &str) -> Screen {
        let (stream, body) = display::connect(display).expect("the display answers");
        let mut screen = Screen { stream, root: word(&body, display::first_screen(&body)), test_extension: 0 };
        let mut query = vec![5, 0, 0, 0];
        query.extend(padded(b"XTEST"));
        let found = screen.ask(98, 0, &query).expect("the answer about XTEST");
        screen.test_extension = found[9];
        assert_eq!(found[8], 1, "the display has XTEST");
        screen
    }

    fn send(&mut self, opcode: u8, detail: u8, body: &[u8]) {
        let mut request = vec![opcode, detail];
        request.extend(((body.len() / 4 + 1) as u16).to_le_bytes());
        request.extend(body);
        self.stream.write_all(&request).expect("write to the display");
    }

    fn ask(&mut self, opcode: u8, detail: u8, body: &[u8]) -> Option<Vec<u8>> {
        self.send(opcode, detail, body);
        loop {
            let mut packet = vec![0; 32];
            self.stream.read_exact(&mut packet).expect("read from the display");
            match packet[0] {
                0 => return None,
                1 => {
                    let mut rest = vec![0; word(&packet, 4) as usize * 4];
                    self.stream.read_exact(&mut rest).expect("read from the display");
                    packet.extend(rest);
                    return Some(packet);
                }
                _ => {}
            }
        }
    }

    fn property(&mut self, window: u32, name: u32) -> Option<u32> {
        let body: Vec<u8> = [window, name, 0, 0, 1].iter().flat_map(|value| value.to_le_bytes()).collect();
        self.ask(20, 0, &body).filter(|reply| word(reply, 16) > 0 && reply.len() >= 36).map(|reply| word(&reply, 32))
    }

    fn class(&mut self, window: u32) -> String {
        const WM_CLASS: u32 = 67;
        let body: Vec<u8> = [window, WM_CLASS, 0, 0, 64].iter().flat_map(|value| value.to_le_bytes()).collect();
        let reply = self.ask(20, 0, &body).expect("the class of the window");
        let words = String::from_utf8_lossy(&reply[32..32 + word(&reply, 16) as usize]).into_owned();
        words.split('\0').nth(1).unwrap_or_default().to_owned()
    }

    fn atom(&mut self, name: &str) -> u32 {
        let mut body = (name.len() as u32).to_le_bytes().to_vec();
        body.extend(padded(name.as_bytes()));
        self.ask(16, 0, &body).map_or(0, |reply| word(&reply, 8))
    }

    fn below(&mut self, window: u32) -> Vec<u32> {
        let children: Vec<u32> = self
            .ask(15, 0, &window.to_le_bytes())
            .map_or_else(Vec::new, |reply| (0..usize::from(half(&reply, 16))).map(|index| word(&reply, 32 + index * 4)).collect());
        children.into_iter().flat_map(|child| std::iter::once(child).chain(self.below(child)).collect::<Vec<_>>()).collect()
    }

    fn windows(&mut self, pid: u32) -> Vec<Window> {
        const TRANSIENT_FOR: u32 = 68;
        const VIEWABLE: u8 = 2;
        let owner = self.atom("_NET_WM_PID");
        let mut found = Vec::new();
        for id in self.below(self.root) {
            let Some(attributes) = self.ask(3, 0, &id.to_le_bytes()) else { continue };
            if attributes[26] == VIEWABLE && self.property(id, owner) == Some(pid) {
                let popup = attributes[27] != 0;
                let dialog = !popup && self.property(id, TRANSIENT_FOR).is_some_and(|parent| parent != 0);
                found.push(Window { id, popup, dialog });
            }
        }
        found
    }

    fn picture(&mut self, (left, top): (i16, i16), (width, height): (u16, u16)) -> Vec<[u8; 3]> {
        const GET_IMAGE: u8 = 73;
        const Z_PIXMAP: u8 = 2;
        let mut body = self.root.to_le_bytes().to_vec();
        body.extend([left.to_le_bytes(), top.to_le_bytes()].concat());
        body.extend([width.to_le_bytes(), height.to_le_bytes()].concat());
        body.extend(u32::MAX.to_le_bytes());
        let reply = self.ask(GET_IMAGE, Z_PIXMAP, &body).unwrap_or_default();
        reply.get(32..).unwrap_or_default().as_chunks::<4>().0.iter().map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect()
    }

    fn origin(&mut self, window: u32) -> (i16, i16) {
        let mut body = [window.to_le_bytes(), self.root.to_le_bytes()].concat();
        body.extend([0; 4]);
        self.ask(40, 0, &body).map_or((0, 0), |reply| (half(&reply, 12) as i16, half(&reply, 14) as i16))
    }

    fn drawn(&mut self, window: u32) -> bool {
        const PIXMAP: u8 = 2;
        const STRIP: [u16; 4] = [0, 20, 200, 1];
        let mut body = window.to_le_bytes().to_vec();
        body.extend(STRIP.iter().flat_map(|side| side.to_le_bytes()));
        body.extend(u32::MAX.to_le_bytes());
        let reply = self.ask(73, PIXMAP, &body).unwrap_or_default();
        let mut pixels = reply.get(32..).unwrap_or_default().as_chunks::<4>().0.iter();
        pixels.next().is_some_and(|first| pixels.any(|pixel| pixel != first))
    }

    fn fake(&mut self, kind: u8, detail: u8, (x, y): (i16, i16)) {
        let mut body = vec![kind, detail, 0, 0, 0, 0, 0, 0];
        body.extend(self.root.to_le_bytes());
        body.extend([0; 8]);
        body.extend(x.to_le_bytes());
        body.extend(y.to_le_bytes());
        body.extend([0; 8]);
        self.send(self.test_extension, 2, &body);
    }

    fn click(&mut self, at: (i16, i16), button: u8) {
        self.fake(6, 0, at);
        self.root_is_reached();
        std::thread::sleep(POLL);
        self.fake(4, button, (0, 0));
        self.fake(5, button, (0, 0));
        self.root_is_reached();
    }

    #[track_caller]
    fn press(&mut self, key: u8) {
        self.fake(2, key, (0, 0));
        self.fake(3, key, (0, 0));
        self.root_is_reached();
    }

    fn focus(&mut self, window: u32) {
        const REVERT_TO_PARENT: u8 = 2;
        self.send(42, REVERT_TO_PARENT, &[window.to_le_bytes(), [0; 4]].concat());
    }

    fn root_is_reached(&mut self) {
        self.ask(3, 0, &self.root.to_le_bytes());
    }
}

#[derive(Clone, Copy)]
struct Window {
    id: u32,
    popup: bool,
    dialog: bool,
}

struct Shown {
    child: Child,
    data: TempDir,
    _home: TempDir,
    screen: Screen,
    pages: Pages,
    prompts: usize,
    card: Option<usize>,
    _display: OwnDisplay,
    _seat: Seat,
}

fn ask(run_dir: &RunDir, id: &str, args: Value) -> Value {
    let endpoint = run_dir.live_endpoint().ok().flatten().unwrap_or_else(|| panic!("{id}: the browser is gone"));
    let hello = json!({ "client": "cli", "human": true });
    let mut connection = Connection::open(&endpoint, &hello).expect("connect to the browser");
    connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id}: {error}"))
}

#[track_caller]
fn eventually<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(started.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

impl Shown {
    fn launch(hidden: bool) -> Option<Shown> {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipped: these tests are for X11");
            return None;
        }
        let seat = Seat::take();
        let display = OwnDisplay::start();
        let screen = Screen::open(&display.name);
        let (data, home) = (TempDir::new("dialogs-data"), TempDir::new("dialogs-home"));
        let log = File::create(data.path().join("stderr.log")).expect("a log file");
        let child = support::home(&mut support::command(data.path()), home.path())
            .env("ORBWEAVE_HIDDEN", if hidden { "1" } else { "0" })
            .env("DISPLAY", &display.name)
            .env("GDK_BACKEND", "x11")
            .env("GTK_A11Y", "none")
            .env("GDK_DEBUG", "no-portals")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove(support::DRAWN_WITHOUT_OPENGL[0].0)
            .env_remove(support::DRAWN_WITHOUT_OPENGL[1].0)
            .env_remove("ORBWEAVE_HEADLESS")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("the browser starts");
        let mut shown =
            Shown { child, data, _home: home, screen, pages: Pages::start(), prompts: 0, card: None, _display: display, _seat: seat };
        support::wait_ready(&mut shown.child, shown.data.path());
        if !hidden {
            let window = eventually("a window", || shown.main_window());
            eventually("the interface to be drawn", || shown.screen.drawn(window).then_some(()));
        }
        Some(shown)
    }

    fn run_dir(&self) -> RunDir {
        RunDir::new(self.data.path().join("run"))
    }

    fn call(&self, id: &str, args: Value) -> Value {
        ask(&self.run_dir(), id, args)
    }

    fn ok(&self, id: &str, args: Value) -> Value {
        let reply = self.call(id, args);
        reply.get("ok").unwrap_or_else(|| panic!("{id} failed: {reply}")).clone()
    }

    fn title(&self, tab: &str) -> String {
        let listed = self.ok("tabs.list", json!({}));
        let tabs = listed["tabs"].as_array().cloned().unwrap_or_default();
        tabs.iter().find(|entry| entry["tab"] == tab).and_then(|entry| entry["title"].as_str()).unwrap_or_default().to_owned()
    }

    fn titled(&self, tab: &str, wanted: &str) {
        let started = Instant::now();
        while self.title(tab) != wanted {
            assert!(started.elapsed() < WAIT, "the title is {:?}, not {wanted:?}: {}", self.title(tab), self.ok("tabs.list", json!({})));
            std::thread::sleep(POLL);
        }
    }

    #[track_caller]
    fn open(&mut self, name: &str) -> String {
        let opened = self.ok("tab.open", json!({ "url": self.pages.url(name), "background": false, "waitUntil": "none" }));
        let tab = opened["tab"].as_str().expect("a tab id").to_owned();
        if name.contains('/') {
            eventually("the sign-in box over the page", || (self.color(MIDDLE) != self.color(PAGE_EDGE)).then_some(()));
        } else {
            self.titled(&tab, name);
            self.wait_page();
        }
        tab
    }

    #[track_caller]
    fn corner(&mut self) -> (i16, i16) {
        let window = eventually("a window", || self.main_window());
        self.screen.origin(window)
    }

    fn color(&mut self, (x, y): (i16, i16)) -> Option<[u8; 3]> {
        let (left, top) = self.corner();
        self.screen.picture((left + x, top + y), (1, 1)).first().copied()
    }

    #[track_caller]
    fn wait_page(&mut self) {
        eventually("the page on the screen", || (self.color(MIDDLE) == Some(PAGE_COLOR)).then_some(()));
    }

    #[track_caller]
    fn wait_prompt(&mut self) {
        let wanted = self.prompts + 1;
        self.prompts = eventually("a prompt", || {
            let events = self.ok("events.read", json!({ "types": ["prompt_opened"], "limit": 100 }));
            events["events"].as_array().map(Vec::len).filter(|opened| *opened >= wanted)
        });
    }

    fn button_row(&mut self, area: (u16, u16)) -> Option<usize> {
        let corner = self.corner();
        let picture = self.screen.picture(corner, area);
        let width = usize::from(area.0);
        let filled = |at: usize| {
            (0..BUTTON_PATCH).all(|row| {
                let start = at + row * width;
                picture.get(start..start + BUTTON_PATCH).is_some_and(|line| line.iter().all(|pixel| BUTTON_COLORS.contains(pixel)))
            })
        };
        (0..picture.len()).find(|at| filled(*at)).map(|at| at / width)
    }

    #[track_caller]
    fn wait_card(&mut self) {
        self.wait_prompt();
        let last = self.card;
        self.card = eventually("the prompt in the sidebar", || self.button_row(SIDEBAR).filter(|row| Some(*row) != last).map(Some));
    }

    #[track_caller]
    fn wait_no_card(&mut self) {
        eventually("the prompt to leave the sidebar", || self.button_row(SIDEBAR).is_none().then_some(()));
        self.card = None;
    }

    fn windows(&mut self) -> Vec<Window> {
        self.screen.windows(self.child.id())
    }

    fn main_window(&mut self) -> Option<u32> {
        self.windows().into_iter().find(|window| !window.dialog && !window.popup).map(|window| window.id)
    }

    #[track_caller]
    fn click_page(&mut self, button: u8) {
        let (left, top) = self.corner();
        self.screen.click((left + MIDDLE.0, top + MIDDLE.1), button);
    }

    #[track_caller]
    fn press(&mut self, key: u8) {
        let windows = self.windows();
        let front = windows.iter().find(|window| window.dialog).or_else(|| windows.iter().find(|window| !window.popup)).expect("a window");
        self.screen.focus(front.id);
        std::thread::sleep(POLL);
        self.screen.press(key);
    }

    fn dialogs(&mut self) -> usize {
        self.windows().iter().filter(|window| window.dialog).count()
    }

    #[track_caller]
    fn wait_menu(&mut self) {
        eventually("a menu", || self.windows().iter().any(|window| window.popup).then_some(()));
    }

    #[track_caller]
    fn wait_dialogs(&mut self, count: usize, what: &str) {
        eventually(what, || (self.dialogs() == count).then_some(()));
    }

    #[track_caller]
    fn click_for_dialog(&mut self) {
        self.click_page(1);
        self.wait_dialogs(1, "a dialog window");
    }

    fn no_prompt_waits(&self) {
        let reply = self.call("permission.respond", json!({ "allow": true }));
        assert_eq!(reply["error"]["code"], "not_found", "{reply}");
    }

    fn close_window(&mut self) {
        self.ok("window.close", json!({}));
        eventually("the window and its dialogs to close", || self.windows().is_empty().then_some(()));
    }

    fn close_tab(&self, tab: &str) {
        self.ok("tab.close", json!({ "tab": tab }));
    }

    fn finish(mut self) {
        self.ok("app.quit", json!({}));
        eventually("the browser to quit", || self.child.try_wait().ok().flatten());
        let log = std::fs::read_to_string(self.data.path().join("stderr.log")).expect("the log");
        let own = format!(":{}): ", self.child.id());
        let trouble = |line: &&str| line.contains(&own) && line.contains("-CRITICAL") && !line.contains(SEATLESS_KEYBOARD);
        let critical: Vec<&str> = log.lines().filter(trouble).collect();
        assert!(critical.is_empty(), "{critical:#?}");
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn every_window_carries_the_class_of_the_desktop_entry() {
    let Some(mut shown) = Shown::launch(false) else { return };
    shown.open("print");
    shown.click_for_dialog();
    for window in shown.windows() {
        assert_eq!(shown.screen.class(window.id), "page.pulkit.orbweave");
    }
    shown.finish();
}

#[test]
fn page_dialogs_are_answered_from_the_keyboard() {
    let Some(mut shown) = Shown::launch(false) else { return };
    for (page, keys, title) in [
        ("alert", &[RETURN][..], "alerted"),
        ("confirm", &[RETURN][..], "true"),
        ("confirm", &[ESCAPE][..], "false"),
        ("prompt", &[RETURN][..], "name Ada"),
        ("prompt", &[ESCAPE][..], "name null"),
        ("twice", &[RETURN, ESCAPE][..], "true,false"),
    ] {
        let tab = shown.open(page);
        shown.click_page(1);
        for key in keys {
            shown.wait_card();
            shown.press(*key);
        }
        shown.titled(&tab, title);
        shown.wait_no_card();
    }
    shown.ok("sidebar.toggle", json!({ "hidden": true }));
    let tab = shown.open("confirm");
    shown.click_page(1);
    eventually("the prompt above the page", || shown.button_row(ABOVE_PAGE).map(|_| ()));
    shown.press(RETURN);
    shown.titled(&tab, "true");
    shown.finish();
}

#[test]
fn a_peek_shows_its_dialogs_in_the_page() {
    let Some(mut shown) = Shown::launch(false) else { return };
    let peek = shown.ok("peek", json!({ "url": shown.pages.url("alert") }));
    let tab = peek["tab"].as_str().expect("a tab id").to_owned();
    shown.titled(&tab, "alert");
    shown.wait_page();
    shown.click_page(1);
    eventually("the dialog over the page", || (shown.color(MIDDLE) != Some(PAGE_COLOR)).then_some(()));
    shown.press(RETURN);
    shown.titled(&tab, "alerted");
    shown.press(ESCAPE);
    eventually("the peek to close", || shown.call("peek.close", json!({})).get("error").map(|_| ()));
    shown.finish();
}

#[test]
fn file_dialogs_close_with_their_page_tab_or_window() {
    let Some(mut shown) = Shown::launch(false) else { return };
    let tab = shown.open("file");
    shown.click_for_dialog();
    shown.press(ESCAPE);
    shown.wait_dialogs(0, "the cancelled dialog to close");
    shown.titled(&tab, "cancelled");

    shown.click_for_dialog();
    shown.ok("navigate", json!({ "tab": tab, "url": shown.pages.url("plain"), "snapshot": false }));
    shown.wait_dialogs(0, "the dialog of the page that left to close");

    let tab = shown.open("file");
    shown.click_for_dialog();
    shown.close_tab(&tab);
    shown.wait_dialogs(0, "the dialog of the closed tab to close");

    shown.open("file");
    shown.click_for_dialog();
    shown.close_window();
    shown.finish();
}

#[test]
fn a_save_dialog_closes_with_its_window() {
    let Some(mut shown) = Shown::launch(false) else { return };
    shown.ok("settings.set", json!({ "key": "general.ask_where_to_save", "value": true }));
    shown.open("plain");
    for count in 1..=2 {
        shown.call("tab.open", json!({ "url": shown.pages.url("files/report.txt"), "background": false }));
        shown.wait_dialogs(count, "a save dialog");
    }
    shown.close_window();
    shown.finish();
}

#[test]
fn a_setting_is_chosen_in_the_system_dialog() {
    let Some(mut shown) = Shown::launch(false) else { return };
    let key = "general.downloads_dir";
    let folder = shown.data.path().join("chosen");
    std::fs::create_dir_all(&folder).expect("create the folder");
    shown.open("plain");
    shown.ok("settings.set", json!({ "key": key, "value": folder }));
    let choose = |shown: &mut Shown, act: &dyn Fn(&mut Shown)| {
        let run_dir = shown.run_dir();
        let waiting = std::thread::spawn(move || ask(&run_dir, "settings.choose", json!({ "key": key })));
        shown.wait_dialogs(1, "the folder dialog");
        let second = shown.call("settings.choose", json!({ "key": key }));
        assert_eq!(second["error"]["code"], "dialog_open", "{second}");
        act(shown);
        waiting.join().expect("the command answers")
    };
    assert_eq!(choose(&mut shown, &|shown| shown.press(ESCAPE)), json!({ "ok": { "key": key } }));
    shown.wait_dialogs(0, "the cancelled dialog to close");
    assert_eq!(choose(&mut shown, &|shown| shown.press(RETURN)), json!({ "ok": { "key": key, "path": folder } }));
    shown.wait_dialogs(0, "the answered dialog to close");
    assert_eq!(choose(&mut shown, &|shown| shown.close_window()), json!({ "ok": { "key": key } }));
    shown.finish();
}

#[test]
fn print_dialogs_are_shared_and_close_with_their_tab() {
    let Some(mut shown) = Shown::launch(false) else { return };
    let tab = shown.open("print");
    shown.ok("tab.print", json!({}));
    shown.ok("tab.print", json!({}));
    shown.wait_dialogs(1, "one print dialog");
    shown.press(ESCAPE);
    shown.wait_dialogs(0, "the print dialog to close");

    shown.click_for_dialog();
    shown.press(ESCAPE);
    shown.wait_dialogs(0, "the page's print dialog to close");
    shown.click_for_dialog();
    shown.close_tab(&tab);
    shown.wait_dialogs(0, "the print dialog of the closed tab to close");

    shown.open("print");
    shown.click_for_dialog();
    shown.finish();
}

#[test]
fn escape_leaves_page_full_screen() {
    let Some(mut shown) = Shown::launch(false) else { return };
    let tab = shown.open("full");
    shown.click_page(1);
    shown.titled(&tab, "entered");
    shown.press(ESCAPE);
    shown.titled(&tab, "left");
    shown.finish();
}

#[test]
fn prompts_and_menus_go_with_their_tab_or_window() {
    let Some(mut shown) = Shown::launch(false) else { return };
    for page in ["confirm", "location"] {
        let tab = shown.open(page);
        shown.click_page(1);
        shown.wait_prompt();
        shown.close_tab(&tab);
        shown.no_prompt_waits();
    }
    let tab = shown.open("staff/door");
    shown.close_tab(&tab);
    let tab = shown.open("plain");
    shown.click_page(3);
    shown.wait_menu();
    shown.close_tab(&tab);
    eventually("the menu to close", || shown.windows().iter().all(|window| !window.popup).then_some(()));
    for (page, button) in [("confirm", 1), ("location", 1), ("staff/door", 1), ("plain", 3)] {
        shown.open(page);
        shown.click_page(button);
        match page {
            "confirm" | "location" => shown.wait_prompt(),
            "plain" => shown.wait_menu(),
            _ => {}
        }
        shown.close_window();
        shown.ok("window.new", json!({}));
        eventually("a new window", || shown.main_window());
    }
    shown.finish();
}

#[test]
fn a_page_that_asks_before_it_is_left_can_be_kept() {
    let Some(mut shown) = Shown::launch(false) else { return };
    let tab = shown.open("leave");
    shown.click_page(1);
    shown.titled(&tab, "touched");
    let away = shown.pages.url("plain");
    let leave = json!({ "tab": tab, "url": away, "waitUntil": "none", "snapshot": false });
    shown.call("navigate", leave.clone());
    shown.wait_card();
    shown.press(ESCAPE);
    shown.wait_no_card();
    assert_eq!(shown.title(&tab), "touched");
    shown.call("navigate", leave);
    shown.wait_card();
    shown.press(RETURN);
    shown.titled(&tab, "plain");
    shown.finish();
}

#[test]
fn a_hidden_browser_prints_no_dialog() {
    let Some(mut shown) = Shown::launch(true) else { return };
    shown.open("print");
    shown.click_page(1);
    std::thread::sleep(QUIET);
    assert_eq!(shown.dialogs(), 0);
    shown.finish();
}
