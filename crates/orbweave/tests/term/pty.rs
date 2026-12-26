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

use super::standin::{StandIn, eventually};
use super::support::{self, TempDir};

const COLS: u16 = 60;
const ROWS: u16 = 21;
const CELL: (u16, u16) = (10, 20);
const NOCTTY: i32 = if cfg!(target_vendor = "apple") { 0x20000 } else { 0x100 };
const READ_WRITE: i32 = 2;
const SET_SIZE: c_ulong = if cfg!(target_vendor = "apple") { 0x8008_7467 } else { 0x5414 };
const TAKE_TERMINAL: c_ulong = if cfg!(target_vendor = "apple") { 0x2000_7461 } else { 0x540e };
const SIGHUP: i32 = 1;
const SIGKILL: i32 = 9;
const SIGABRT: i32 = 6;
const SIGTERM: i32 = 15;
const LEAVE: &str = "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l";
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
    keys: File,
    line: File,
    before: [u8; 256],
    seen: Arc<Mutex<Vec<u8>>>,
    reading: Arc<AtomicBool>,
}

fn modes(line: &File) -> [u8; 256] {
    let mut modes = [0; 256];
    assert_eq!(unsafe { tcgetattr(line.as_raw_fd(), &mut modes) }, 0);
    modes
}

fn set_size(line: &File, cols: u16, rows: u16) {
    let size = [rows, cols, cols * CELL.0, rows * CELL.1];
    assert_eq!(unsafe { ioctl(line.as_raw_fd(), SET_SIZE, &size) }, 0);
}

fn occurrences(bytes: &[u8], text: &str) -> usize {
    bytes.windows(text.len()).filter(|window| *window == text.as_bytes()).count()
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
                ioctl(0, TAKE_TERMINAL, 0);
                Ok(())
            })
        };
        let child = command.spawn().unwrap();
        let (seen, reading) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(true)));
        let (sink, open) = (seen.clone(), reading.clone());
        let (mut screen, mut replies) = (keys.try_clone().unwrap(), keys.try_clone().unwrap());
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            let mut answered = 0;
            let mut asked = 0;
            loop {
                while !open.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let Ok(count @ 1..) = screen.read(&mut buffer) else { return };
                let mut seen = sink.lock().unwrap();
                seen.extend_from_slice(&buffer[..count]);
                let Some(attributes) = attributes else { continue };
                let (ready, attribute_queries) = (occurrences(&seen, "\x1b[5n"), occurrences(&seen, "\x1b[c"));
                for _ in answered..ready {
                    let _ = replies.write_all(b"\x1b[0n");
                }
                for _ in asked..attribute_queries {
                    let _ = replies.write_all(attributes);
                }
                (answered, asked) = (ready, attribute_queries);
            }
        });
        Terminal { child, keys, line, before, seen, reading }
    }

    fn press(&mut self, keys: impl AsRef<[u8]>) {
        self.keys.write_all(keys.as_ref()).unwrap();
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

fn checksum(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| if sum & 1 == 1 { 0xedb8_8320 ^ (sum >> 1) } else { sum >> 1 })
    })
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    png.extend((body.len() as u32).to_be_bytes());
    let named = [kind.as_slice(), body].concat();
    png.extend(&named);
    png.extend(checksum(&named).to_be_bytes());
}

fn image(cols: u16, rows: u16, color: impl Fn(usize, usize) -> [u8; 3]) -> String {
    let (width, height) = (usize::from(cols * CELL.0), usize::from((rows - 1) * CELL.1));
    let raw: Vec<u8> =
        (0..height).flat_map(|y| std::iter::once(0).chain((0..width).flat_map(|x| color(x, y)).collect::<Vec<_>>())).collect();
    let mut data = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff).count();
    for (index, block) in raw.chunks(0xffff).enumerate() {
        let length = block.len() as u16;
        data.push(u8::from(index + 1 == blocks));
        data.extend(length.to_le_bytes());
        data.extend((!length).to_le_bytes());
        data.extend(block);
    }
    let (low, high) = raw.iter().fold((1u32, 0u32), |(low, high), byte| {
        let low = (low + u32::from(*byte)) % 65_521;
        (low, (high + low) % 65_521)
    });
    data.extend((high << 16 | low).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let header = [(width as u32).to_be_bytes(), (height as u32).to_be_bytes()].concat();
    chunk(&mut png, b"IHDR", &[header.as_slice(), &[8, 2, 0, 0, 0]].concat());
    chunk(&mut png, b"IDAT", &data);
    chunk(&mut png, b"IEND", &[]);
    orbweave_sys::base64::encode(&png)
}

fn noise(seed: usize) -> impl Fn(usize, usize) -> [u8; 3] {
    move |x, y| {
        let mixed = (x * 7919 + y * 104_729 + seed * 1_299_709).wrapping_mul(2_654_435_761);
        [(mixed >> 8) as u8, (mixed >> 16) as u8, (mixed >> 24) as u8]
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
