use std::ffi::{CStr, c_char, c_ulong};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use super::standin::{Picture, StandIn, eventually};
use super::support::{self, TempDir};

const COLS: u16 = 60;
const ROWS: u16 = 21;
const CELL: (u16, u16) = (10, 20);
const NOCTTY: i32 = if cfg!(target_vendor = "apple") { 0x20000 } else { 0x100 };
const READ_WRITE: i32 = 2;
const SET_SIZE: c_ulong = if cfg!(target_vendor = "apple") { 0x8008_7467 } else { 0x5414 };
const TAKE_TERMINAL: c_ulong = 0x540e;
const INPUT_PENDING: (usize, u8) = (27, 0x20);
const OUTLIVES_ITS_LEADER: bool = !cfg!(target_vendor = "apple");
const SIGHUP: i32 = 1;
const SIGKILL: i32 = 9;
const SIGABRT: i32 = 6;
const SIGTERM: i32 = 15;
const LEAVE: &str = "\x1b[?2026l\x1b[r\x1b[?7h\x1b[?2004l\x1b[?1004l\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l";
const NO_IMAGES: &[u8] = b"\x1b[?62;22c";
const SIXEL: &[u8] = b"\x1b[?62;4;22c";
const MARKERS: [&str; 6] = ["TMUX", "STY", "KITTY_WINDOW_ID", "TERM_PROGRAM", "LC_TERMINAL", "WT_SESSION"];

unsafe extern "C" {
    fn posix_openpt(flags: i32) -> i32;
    fn grantpt(fd: i32) -> i32;
    fn unlockpt(fd: i32) -> i32;
    fn ptsname(fd: i32) -> *const c_char;
    fn setsid() -> i32;
    fn ioctl(fd: i32, request: c_ulong, ...) -> i32;
    fn tcgetattr(fd: i32, termios: *mut [u8; 256]) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
}

struct Terminal {
    child: Child,
    keys: Arc<Mutex<File>>,
    line: File,
    before: [u8; 256],
    seen: Arc<Mutex<Vec<u8>>>,
    reading: Arc<AtomicBool>,
}

fn modes(line: &File) -> [u8; 256] {
    let mut modes = [0; 256];
    assert_eq!(unsafe { tcgetattr(line.as_raw_fd(), &mut modes) }, 0);
    if cfg!(target_vendor = "apple") {
        modes[INPUT_PENDING.0] &= !INPUT_PENDING.1;
    }
    modes
}

fn set_size(line: &File, cols: u16, rows: u16) {
    let size = [rows, cols, cols * CELL.0, rows * CELL.1];
    assert_eq!(unsafe { ioctl(line.as_raw_fd(), SET_SIZE, &size) }, 0);
}

fn occurrences(bytes: &[u8], text: &str) -> usize {
    String::from_utf8_lossy(bytes).matches(text).count()
}

fn open() -> (File, File) {
    unsafe {
        let master = posix_openpt(READ_WRITE | NOCTTY);
        assert!(master >= 0 && grantpt(master) == 0 && unlockpt(master) == 0);
        let name = CStr::from_ptr(ptsname(master)).to_str().unwrap().to_owned();
        let line = {
            use std::os::unix::fs::OpenOptionsExt;
            File::options().read(true).write(true).custom_flags(NOCTTY).open(name).unwrap()
        };
        (File::from(OwnedFd::from_raw_fd(master)), line)
    }
}

impl Terminal {
    fn start(data: &Path, args: &[&str], env: &[(&str, &str)], attributes: Option<&'static [u8]>) -> Terminal {
        let (keys, line) = open();
        set_size(&line, COLS, ROWS);
        let before = modes(&line);
        let mut command: Command = support::command(data);
        for marker in MARKERS {
            command.env_remove(marker);
        }
        command.env("TERM", "xterm-256color").envs(env.iter().copied());
        command.args(["term", "https://example.com/", "--no-launch"]).args(args);
        command.stdin(Stdio::from(line.try_clone().unwrap()));
        command.stdout(Stdio::from(line.try_clone().unwrap()));
        command.stderr(Stdio::from(line.try_clone().unwrap()));
        unsafe {
            command.pre_exec(|| {
                setsid();
                if OUTLIVES_ITS_LEADER {
                    ioctl(0, TAKE_TERMINAL, 0);
                }
                Ok(())
            })
        };
        let child = command.spawn().unwrap();
        let (seen, reading) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(true)));
        let (sink, open) = (seen.clone(), reading.clone());
        let mut screen = keys.try_clone().unwrap();
        let keys = Arc::new(Mutex::new(keys));
        let replies = keys.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            let mut unread = Vec::new();
            loop {
                while !open.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let Ok(count @ 1..) = screen.read(&mut buffer) else { return };
                sink.lock().unwrap().extend_from_slice(&buffer[..count]);
                let Some(attributes) = attributes else { continue };
                unread.extend_from_slice(&buffer[..count]);
                for (query, reply) in [("\x1b[5n", b"\x1b[0n".as_slice()), ("\x1b[c", attributes)] {
                    for _ in 0..occurrences(&unread, query) {
                        let _ = replies.lock().unwrap().write_all(reply);
                    }
                }
                let start = unread.iter().rposition(|&byte| byte == 0x1b).unwrap_or(unread.len());
                let whole = [b"\x1b[5n".as_slice(), b"\x1b[c"].iter().any(|query| unread[start..].starts_with(query));
                unread.drain(..if whole { unread.len() } else { start });
            }
        });
        Terminal { child, keys, line, before, seen, reading }
    }

    fn press(&mut self, keys: impl AsRef<[u8]>) {
        self.keys.lock().unwrap().write_all(keys.as_ref()).unwrap();
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, text: &str) {
        self.wait_after(0, text);
    }

    fn wait_after(&self, start: usize, text: &str) {
        eventually(text, || (occurrences(&self.seen.lock().unwrap()[start..], text) > 0).then_some(()));
    }

    fn shown(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn read(&self, on: bool) {
        self.reading.store(on, Ordering::SeqCst);
    }

    fn signal(&self, signal: i32) {
        assert_eq!(unsafe { kill(self.child.id() as i32, signal) }, 0);
    }

    fn end(&mut self) -> ExitStatus {
        eventually("the exit", || self.child.try_wait().unwrap())
    }

    fn assert_restored(&self) {
        self.wait_for(LEAVE);
        eventually("the saved terminal modes", || (modes(&self.line) == self.before).then_some(()));
    }

    fn quit(&mut self) {
        self.press("\x11");
        let status = self.end();
        assert_eq!(status.code(), Some(0), "{:?}", self.text());
        self.assert_restored();
        assert_eq!(self.text().matches(LEAVE).count(), 1);
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.read(true);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn image(cols: u16, rows: u16, color: impl Fn(usize, usize) -> [u8; 3]) -> Picture {
    let (width, height) = (usize::from(cols * CELL.0), usize::from((rows - 1) * CELL.1));
    Picture { width, height, rgb: (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| color(x, y)).collect() }
}

fn noise(seed: usize) -> impl Fn(usize, usize) -> [u8; 3] {
    move |x, y| {
        let mixed = (x * 7919 + y * 104_729 + seed * 1_299_709).wrapping_mul(2_654_435_761);
        [(mixed >> 8) as u8, (mixed >> 16) as u8, (mixed >> 24) as u8]
    }
}

fn assert_whole_sequences(output: &[u8]) {
    let mut at = 0;
    while at < output.len() {
        if output[at] == 0x1b && matches!(output.get(at + 1), Some(b'_' | b'P')) {
            let end = output[at + 2..].iter().position(|&byte| byte == 0x1b).map(|end| at + 2 + end);
            let Some(end) = end else { return };
            assert!(end + 1 >= output.len() || output[end + 1] == b'\\', "an image was cut at byte {end}");
            at = end;
        }
        at += 1;
    }
}

#[test]
fn a_resize_in_the_middle_of_a_frame_repaints_at_the_new_size() {
    for mode in ["kitty", "sixel"] {
        let data = TempDir::new("pty-resize");
        let browser = StandIn::start(data.path());
        browser.show(|page| page.image = image(COLS, ROWS, noise(1)));
        let mut terminal = Terminal::start(data.path(), &["--mode", mode], &[], Some(SIXEL));
        terminal.wait_for("Term fixture");
        terminal.read(false);
        let captures = browser.count("screenshot");
        browser.show(|page| page.image = image(COLS, ROWS, noise(2)));
        terminal.press("x");
        eventually("another capture", || (browser.count("screenshot") > captures).then_some(()));
        set_size(&terminal.line, COLS / 2, ROWS);
        browser.show(|page| page.image = image(COLS / 2, ROWS, noise(3)));
        terminal.read(true);
        browser.find("viewport.set", |args| args["width"] == COLS * CELL.0 / 2);
        let whole = if mode == "kitty" { format!("c={},r={}", COLS / 2, ROWS - 1) } else { format!("\"1;1;{};", COLS * CELL.0 / 2) };
        terminal.wait_for(&whole);
        terminal.quit();
        let output = terminal.seen.lock().unwrap().clone();
        assert_whole_sequences(&output);
        let output = String::from_utf8_lossy(&output).into_owned();
        assert!(output.rfind("\x1b[2J") < output.find(&whole), "the old frame is cleared before the new one");
    }
}

#[test]
fn a_terminal_without_images_gets_text() {
    for attributes in [None, Some(NO_IMAGES)] {
        let data = TempDir::new("pty-plain");
        let browser = StandIn::start(data.path());
        let mut terminal = Terminal::start(data.path(), &[], &[], attributes);
        terminal.wait_for("plain caf\u{e9} text");
        terminal.quit();
        assert_eq!(browser.count("screenshot"), 0);
        let output = terminal.text();
        let output = &output[..output.rfind("\x1b\\\x1b_Ga=d").unwrap()];
        assert!(!output.contains("\x1b_G") && !output.contains("\x1bP") && !output.contains("\x1b]1337"), "{output:?}");
    }
}

#[test]
fn multiplexers_hide_the_outer_terminal() {
    let inherited = [("KITTY_WINDOW_ID", "1"), ("TERM_PROGRAM", "iTerm.app")];
    for inside in
        [("TMUX", "/tmp/tmux-0/default,1,0"), ("STY", "1.pts-0.test"), ("TERM", "tmux-256color"), ("TERM", "screen.xterm-256color")]
    {
        let env = [inherited[0], inherited[1], inside];
        let data = TempDir::new("pty-multiplexer");
        let _browser = StandIn::start(data.path());
        let mut terminal = Terminal::start(data.path(), &[], &env, Some(NO_IMAGES));
        terminal.wait_for("plain caf\u{e9} text");
        terminal.quit();
        let data = TempDir::new("pty-multiplexer-sixel");
        let browser = StandIn::start(data.path());
        browser.show(|page| page.image = image(COLS, ROWS, |_, _| [9, 99, 199]));
        let mut terminal = Terminal::start(data.path(), &[], &env, Some(SIXEL));
        terminal.wait_for("\x1bP0;1;0q");
        terminal.quit();
    }
}

#[test]
fn wide_text_never_overflows_a_row() {
    let data = TempDir::new("pty-width");
    let browser = StandIn::start(data.path());
    browser.show(|page| {
        page.title = "漢".repeat(80);
        page.markdown = format!("{}\ncafe\u{301} 😀 end", "字".repeat(45));
    });
    let mut terminal = Terminal::start(data.path(), &["--mode", "text"], &[], Some(NO_IMAGES));
    terminal.wait_for(&format!("\x1b[7m {} \x1b[0m", "漢".repeat(29)));
    let output = terminal.text();
    assert!(output.contains(&"字".repeat(30)) && !output.contains(&"字".repeat(31)), "{output:?}");
    assert!(output.contains(&"字".repeat(15)) && output.contains("cafe\u{301} 😀 end"));
    terminal.quit();
}

#[test]
fn a_paste_reaches_the_page_whole_and_the_address_line_without_line_breaks() {
    let data = TempDir::new("pty-paste");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::start(data.path(), &["--mode", "kitty"], &[], Some(NO_IMAGES));
    terminal.wait_for("\x1b[?2004h");
    let long = "line é\r".repeat(2000);
    terminal.press(format!("\x1b[200~{long}\x11\x1b[201~"));
    let pasted = browser.find("paste", |_| true);
    assert_eq!(pasted["text"], format!("{}\x11", long.replace('\r', "\n")));
    terminal.press("\x0c\x1b[200~https://example.com/\rnext\n\x1b[201~\r");
    browser.find("navigate", |args| args["url"] == "https://example.com/next");
    assert_eq!((browser.count("keyboard.type"), browser.count("press")), (0, 0));
    terminal.quit();
}

#[test]
fn focus_reports_and_replies_are_never_typed() {
    let data = TempDir::new("pty-focus");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::start(data.path(), &["--mode", "kitty"], &[], Some(NO_IMAGES));
    terminal.wait_for("\x1b[?1004h");
    let captures = browser.count("screenshot");
    terminal.press("\x1b[O\x1b[I\x1b_Gi=1;OK\x1b\\\x1b[?62;4cz");
    assert_eq!(browser.find("keyboard.type", |_| true)["text"], "z");
    eventually("a capture after the focus came back", || (browser.count("screenshot") > captures).then_some(()));
    assert_eq!((browser.count("keyboard.type"), browser.count("press")), (1, 0));
    terminal.quit();
}

#[test]
fn keys_reach_the_page_while_the_terminal_reads_nothing_and_stale_frames_are_dropped() {
    let data = TempDir::new("pty-stalled");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::start(data.path(), &["--mode", "kitty"], &[], Some(NO_IMAGES));
    terminal.wait_for("Term fixture");
    terminal.read(false);
    let captures = browser.count("screenshot");
    for turn in 0..20 {
        browser.show(|page| page.image = image(COLS, ROWS, noise(turn)));
        terminal.press("k");
        eventually("the key", || {
            let calls = browser.count("keyboard.type");
            (calls > turn).then_some(())
        });
    }
    assert!(browser.count("screenshot") - captures <= 2, "no frame is captured for a terminal that is behind");
    let start = terminal.shown();
    terminal.read(true);
    let last = image(COLS, ROWS, noise(19)).encoded(None);
    terminal.wait_after(start, &last[last.len() - 100..]);
    let whole = format!("c={COLS},r={}", ROWS - 1);
    assert!(terminal.text()[start..].matches(&whole).count() <= 3);
    terminal.quit();
}

#[test]
fn the_terminal_is_restored_after_a_signal_a_crash_or_a_kill() {
    for (signal, closes) in [(SIGTERM, true), (SIGHUP, true), (SIGABRT, false), (SIGKILL, false)] {
        let data = TempDir::new("pty-signal");
        let browser = StandIn::start(data.path());
        let mut terminal = Terminal::start(data.path(), &["--mode", "text"], &[], Some(NO_IMAGES));
        terminal.wait_for("Term fixture  https://example.com/");
        assert_ne!(modes(&terminal.line), terminal.before);
        terminal.signal(signal);
        assert_eq!(terminal.end().signal(), Some(signal));
        terminal.assert_restored();
        assert_eq!(browser.count("tab.close") == 1, closes, "signal {signal}");
    }
}

#[test]
fn a_kill_in_the_middle_of_an_image_still_restores_the_terminal() {
    let data = TempDir::new("pty-killed-frame");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::start(data.path(), &["--mode", "kitty"], &[], Some(NO_IMAGES));
    terminal.wait_for("Term fixture");
    terminal.read(false);
    let captures = browser.count("screenshot");
    browser.show(|page| page.image = image(COLS, ROWS, noise(4)));
    terminal.press("x");
    eventually("another capture", || (browser.count("screenshot") > captures).then_some(()));
    terminal.signal(SIGKILL);
    terminal.end();
    terminal.read(true);
    terminal.wait_for(&format!("\x1b\\\x1b_Ga=d,d=A,q=2\x1b\\{LEAVE}"));
    terminal.assert_restored();
}

#[test]
fn a_scroll_moves_the_screen_except_inside_a_multiplexer() {
    let lines = |offset: usize| image(COLS, ROWS, move |_, y| [((y + offset) * 37 % 251) as u8, ((y + offset) / 251) as u8, 90]);
    for (mode, env, moved) in [
        ("kitty", None, Some("\x1b_Ga=p,i=1,p=1,z=1,q=2,C=1,x=0,y=80,")),
        ("sixel", None, Some("\x1b[1;20r\x1b[4S\x1b[r")),
        ("sixel", Some(("TMUX", "/tmp/tmux-0/default,1,0")), None),
    ] {
        let data = TempDir::new("pty-scroll");
        let browser = StandIn::start(data.path());
        browser.show(|page| page.image = lines(0));
        let mut terminal = Terminal::start(data.path(), &["--mode", mode], env.as_slice(), Some(SIXEL));
        terminal.wait_for("Term fixture");
        let start = terminal.shown();
        browser.show(|page| page.image = lines(4 * usize::from(CELL.1)));
        terminal.press("\x1b[<65;5;5M");
        assert_eq!(browser.find("mouse.wheel", |_| true)["dy"], 80.0);
        terminal.wait_after(start, moved.unwrap_or("\x1b[H\x1bP0;1;0q"));
        terminal.quit();
        assert_eq!(terminal.text().contains("\x1b[1;20r"), mode == "sixel" && moved.is_some());
    }
}

#[test]
fn typing_captures_only_the_part_that_changes_and_then_checks_the_rest() {
    let spots = |near: u8, far: u8| {
        image(COLS, ROWS, move |x, y| match (x / 10, y / 20) {
            (20..24, 10) => [near, 0, 0],
            (50, 2) => [0, far, 0],
            _ => [250; 3],
        })
    };
    let data = TempDir::new("pty-parts");
    let browser = StandIn::start(data.path());
    browser.show(|page| page.image = spots(1, 1));
    let mut terminal = Terminal::start(data.path(), &["--mode", "sixel"], &[], Some(SIXEL));
    terminal.wait_for("Term fixture");
    let start = terminal.shown();
    browser.show(|page| page.image = spots(120, 1));
    terminal.press("a");
    terminal.wait_after(start, "\x1b[11;21H\x1bP0;1;0q\"1;1;40;20#0;2;47;0;0");
    let start = terminal.shown();
    browser.show(|page| page.image = spots(240, 240));
    terminal.press("b");
    let clip = browser.find("screenshot", |args| args["clip"].is_object())["clip"].clone();
    assert_eq!(clip, json!({ "x": 120.0, "y": 180.0, "width": 200.0, "height": 60.0 }));
    terminal.wait_after(start, "\x1b[11;21H\x1bP0;1;0q\"1;1;40;20#0;2;94;0;0");
    terminal.wait_after(start, "\x1b[3;51H\x1bP0;1;0q\"1;1;10;20#0;2;0;94;0");
    terminal.quit();
}

#[test]
fn tmux_draws_sixel_only_when_its_own_terminal_does() {
    use std::os::unix::fs::PermissionsExt;
    for (features, shown) in [("256,RGB,sixel", "\x1bP0;1;0q"), ("256,RGB", "plain caf\u{e9} text")] {
        let data = TempDir::new("pty-tmux");
        let _browser = StandIn::start(data.path());
        let tmux = data.path().join("tmux");
        std::fs::write(&tmux, format!("#!/bin/sh\necho {features}\n")).unwrap();
        std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:/usr/bin:/bin", data.path().display());
        let env = [("TMUX", "/tmp/tmux-0/default,1,0"), ("PATH", path.as_str())];
        let mut terminal = Terminal::start(data.path(), &[], &env, Some(SIXEL));
        terminal.wait_for(shown);
        terminal.quit();
    }
}
