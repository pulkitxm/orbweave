mod canvas;
mod frame;
#[cfg(windows)]
mod imaging;
mod keys;
mod probe;
mod sixel;
mod text;
pub mod tty;
mod view;

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use canvas::Surface;
use keys::{Decoder, Input};
use view::{Painter, View};

use super::{Connection, RUN, ensure_running, hello, outcome_from_value};
use crate::role::CliOptions;

const TEXT_WHEEL_LINES: isize = 3;
const LOOK_UP: Duration = Duration::from_millis(250);
const LAST_ANSWER: Duration = Duration::from_millis(300);
const MIN_VIEWPORT: f64 = 200.0;
const WHEEL_STEP: f64 = 80.0;
const GUESSED_CELL: (u16, u16) = (8, 16);
const HELP: &str = "Usage: orbweave term [url] [--mode kitty|iterm|sixel|text]\n\nBrowse in this terminal with a hidden tab. Ctrl+L opens an address, Ctrl+R reloads, Alt+Left and Alt+Right go back and forward, Ctrl+Q quits.\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Kitty,
    Iterm,
    Sixel,
    Text,
}

pub fn multiplexed(env: &dyn Fn(&str) -> Option<String>) -> bool {
    let term = env("TERM").unwrap_or_default();
    env("TMUX").is_some() || env("STY").is_some() || term.starts_with("tmux") || term.starts_with("screen")
}

fn tmux_passes_sixel() -> bool {
    if std::env::var_os("TMUX").is_none() {
        return true;
    }
    let asked = std::process::Command::new("tmux").args(["display-message", "-p", "#{client_termfeatures}"]).output();
    asked.map_or(true, |reply| !reply.status.success() || String::from_utf8_lossy(&reply.stdout).contains("sixel"))
}

pub fn wheel_step(viewport: (f64, f64), rows: u16) -> f64 {
    let row = viewport.1 / f64::from(rows.max(1));
    (WHEEL_STEP / row).round().max(1.0) * row
}

pub fn detect(env: &dyn Fn(&str) -> Option<String>) -> Option<Mode> {
    let term = env("TERM").unwrap_or_default();
    if multiplexed(env) {
        return None;
    }
    let program = env("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    if term.contains("kitty")
        || env("KITTY_WINDOW_ID").is_some()
        || program == "ghostty"
        || program == "wezterm"
        || term.contains("ghostty")
    {
        return Some(Mode::Kitty);
    }
    (program == "iterm.app").then_some(Mode::Iterm)
}

pub fn choose(forced: Option<Mode>, detected: Option<Mode>, sixel: bool) -> Mode {
    forced.or(detected).unwrap_or(if sixel { Mode::Sixel } else { Mode::Text })
}

pub fn asks_terminal(known: Option<Mode>, size: tty::Size, reports_pixels: bool) -> bool {
    match known {
        None => true,
        Some(Mode::Text) => false,
        Some(mode) => size.width == 0 && (mode == Mode::Sixel || !reports_pixels),
    }
}

pub fn measured(size: tty::Size, cell: Option<(u16, u16)>) -> tty::Size {
    let (cols, rows) = (size.cols.max(1), size.rows.max(1));
    let (width, height) = match (size.width / cols, size.height / rows) {
        (0, _) | (_, 0) => cell.unwrap_or_default(),
        known => known,
    };
    tty::Size { width: width.saturating_mul(cols), height: height.saturating_mul(rows), ..size }
}

pub fn surface_for(size: tty::Size) -> Surface {
    let measured = size.width > 0 && size.height > 0;
    let (width, height) = if measured { (size.width / size.cols, size.height / size.rows) } else { GUESSED_CELL };
    let rows = size.rows.saturating_sub(1).max(1);
    Surface {
        cols: size.cols,
        rows,
        width: usize::from(width) * usize::from(size.cols),
        height: usize::from(height) * usize::from(rows),
        measured,
    }
}

pub fn point(col: u16, row: u16, cols: u16, rows: u16, viewport: (f64, f64)) -> (f64, f64) {
    let x = (f64::from(col.max(1)) - 0.5) / f64::from(cols.max(1)) * viewport.0;
    let y = (f64::from(row.max(1)) - 0.5) / f64::from(rows.max(1)) * viewport.1;
    (x.clamp(0.0, viewport.0 - 1.0), y.clamp(0.0, viewport.1 - 1.0))
}

pub fn viewport_for(size: tty::Size) -> (f64, f64) {
    let rows = f64::from(size.rows.saturating_sub(1).max(1));
    let (width, height) = if size.width > 0 && size.height > 0 {
        let cell_height = f64::from(size.height) / f64::from(size.rows);
        (f64::from(size.width), cell_height * rows)
    } else {
        (f64::from(size.cols) * f64::from(GUESSED_CELL.0), rows * f64::from(GUESSED_CELL.1))
    };
    let cell_width = width / f64::from(size.cols.max(1));
    let density = if cell_width >= 14.0 { 2.0 } else { 1.0 };
    ((width / density).round().max(MIN_VIEWPORT), (height / density).round().max(MIN_VIEWPORT))
}

struct Remote {
    connection: Connection,
    tab: String,
}

impl Remote {
    fn run(&mut self, id: &str, mut args: Value) -> Result<Value, String> {
        if !self.tab.is_empty() && args.get("tab").is_none() && id != "tab.open" {
            args["tab"] = json!(self.tab);
        }
        let result = self.connection.request(RUN, json!({ "id": id, "args": args })).map_err(|error| error.to_string())?;
        outcome_from_value(&result).map_err(|failure| failure.line())
    }
}

struct Session<'a> {
    remote: &'a mut Remote,
    view: &'a View,
    mode: Mode,
    cell: Option<(u16, u16)>,
    size: tty::Size,
    address: Option<String>,
}

impl Session<'_> {
    fn rows(&self) -> u16 {
        self.size.rows.saturating_sub(1).max(1)
    }

    fn scroll_text(&self, lines: isize) {
        self.view.update(|state| state.wanted.offset = state.wanted.offset.saturating_add_signed(lines));
    }

    fn act(&mut self, input: Input) -> Result<bool, String> {
        let rows = self.rows();
        let page = isize::try_from(rows).unwrap_or(1);
        let viewport = viewport_for(self.size);
        let mut turned = 0;
        let (id, args) = match input {
            Input::Ready => {
                self.view.update(|state| state.answered += 1);
                return Ok(true);
            }
            Input::Focus(focused) => {
                self.view.update(|state| {
                    state.wanted.away = !focused;
                    state.wanted.inputs += u64::from(focused);
                });
                return Ok(true);
            }
            input if self.address.is_some() => {
                self.edit_address(input)?;
                return Ok(true);
            }
            Input::Quit => return Ok(false),
            Input::Address => {
                self.show_address(Some(String::new()));
                return Ok(true);
            }
            Input::Wheel { turns, .. } if self.mode == Mode::Text => {
                self.scroll_text(turns as isize * TEXT_WHEEL_LINES);
                return Ok(true);
            }
            Input::Key(key @ ("PageDown" | "PageUp" | "ArrowDown" | "ArrowUp")) if self.mode == Mode::Text => {
                let step = if key.starts_with("Page") { page } else { 1 };
                self.scroll_text(if key.ends_with("Down") { step } else { -step });
                return Ok(true);
            }
            Input::Click { col, row, button } if row <= rows && self.mode != Mode::Text => {
                let (x, y) = point(col, row, self.size.cols, rows, viewport);
                ("mouse.click", json!({ "x": x, "y": y, "button": button }))
            }
            Input::Click { .. } => return Ok(true),
            Input::Wheel { col, row, turns } => {
                let step = wheel_step(viewport, rows);
                let dy = f64::from(turns) * step;
                turned = (dy * f64::from(rows) / viewport.1).round() as i32;
                let (x, y) = point(col, row.min(rows), self.size.cols, rows, viewport);
                ("mouse.wheel", json!({ "x": x, "y": y, "dy": dy }))
            }
            Input::Key(key) => ("press", json!({ "keys": key, "input": "native", "quiet": true, "settle": "none" })),
            Input::Text(text) => ("keyboard.type", json!({ "text": text })),
            Input::Paste(text) => ("paste", json!({ "target": "", "text": text, "quiet": true, "settle": "none" })),
            Input::Reload => ("history.nav", json!({ "action": "reload" })),
            Input::Back => ("history.nav", json!({ "action": "back" })),
            Input::Forward => ("history.nav", json!({ "action": "forward" })),
        };
        self.send(id, args, turned)?;
        Ok(true)
    }

    fn send(&mut self, id: &str, args: Value, turned: i32) -> Result<(), String> {
        let result = self.remote.run(id, args);
        self.view.update(|state| {
            state.wanted.inputs += 1;
            state.wanted.turned = state.wanted.turned.wrapping_add(turned);
        });
        result.map(drop)
    }

    fn show_address(&mut self, address: Option<String>) {
        let line = address.as_ref().map(|typed| format!("Open: {typed}"));
        self.address = address;
        self.view.update(|state| state.wanted.line = line);
    }

    fn edit_address(&mut self, input: Input) -> Result<(), String> {
        let mut typed = self.address.take().unwrap_or_default();
        match input {
            Input::Key("Enter") => {
                self.show_address(None);
                let url = typed.trim();
                if !url.is_empty() {
                    self.view.update(|state| state.wanted.offset = 0);
                    self.send("navigate", json!({ "url": url }), 0)?;
                }
                return Ok(());
            }
            Input::Key("Escape") | Input::Quit => {
                self.show_address(None);
                return Ok(());
            }
            Input::Key("Backspace") => drop(typed.pop()),
            Input::Text(text) | Input::Paste(text) => typed.extend(text.chars().filter(|c| !c.is_control())),
            _ => {}
        }
        self.show_address(Some(typed));
        Ok(())
    }

    fn take(&mut self, inputs: Vec<Input>) -> bool {
        for input in merged(inputs) {
            if self.address.is_none() && !matches!(input, Input::Ready | Input::Focus(_)) {
                self.view.update(|state| state.wanted.line = None);
            }
            match self.act(input) {
                Ok(true) => {}
                Ok(false) => return false,
                Err(message) => self.view.update(|state| state.wanted.line = Some(format!(" {message}"))),
            }
        }
        true
    }

    fn listen(&mut self, typed: &[u8]) -> Result<(), String> {
        let mut decoder = Decoder::default();
        let mut inputs = decoder.feed(typed);
        let mut buffer = [0u8; 4096];
        while self.take(inputs) && !self.view.read(|state| state.finished) && !tty::asked_to_end() {
            if let Some(size) = tty::size().map(|size| measured(size, self.cell)).filter(|size| *size != self.size) {
                self.size = size;
                self.view.update(|state| state.wanted.size = size);
            }
            let count = tty::read_input(decoder.patience().unwrap_or(LOOK_UP), &mut buffer).map_err(|error| error.to_string())?;
            inputs = if count == 0 { decoder.give_up() } else { decoder.feed(&buffer[..count]) };
        }
        Ok(())
    }

    fn drain_answers(&mut self) {
        let started = Instant::now();
        let mut decoder = Decoder::default();
        let mut buffer = [0u8; 4096];
        let mut missing = self.view.read(|state| state.asked.saturating_sub(state.answered));
        while missing > 0 && started.elapsed() < LAST_ANSWER {
            let Ok(count) = tty::read_input(LAST_ANSWER.saturating_sub(started.elapsed()), &mut buffer) else { return };
            let ready = decoder.feed(&buffer[..count]).iter().filter(|input| **input == Input::Ready).count();
            missing = missing.saturating_sub(ready as u64);
        }
    }
}

fn merged(inputs: Vec<Input>) -> Vec<Input> {
    let mut merged: Vec<Input> = Vec::with_capacity(inputs.len());
    for input in inputs {
        match (merged.last_mut(), input) {
            (Some(Input::Wheel { turns: total, .. }), Input::Wheel { turns, .. }) => *total += turns,
            (_, input) => merged.push(input),
        }
    }
    merged
}

fn write(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

static ON_SCREEN: AtomicBool = AtomicBool::new(false);

fn leave_screen() {
    if ON_SCREEN.swap(false, Ordering::SeqCst) {
        let _ =
            write("\x1b\\\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?2026l\x1b[r\x1b[?7h\x1b[?2004l\x1b[?1004l\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l");
    }
}

struct Screen;

impl Screen {
    fn enter(raw: &tty::Raw) -> io::Result<Screen> {
        ON_SCREEN.store(true, Ordering::SeqCst);
        tty::on_abrupt_exit(raw, leave_screen);
        write("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[?7l\x1b[2J")?;
        Ok(Screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        leave_screen();
    }
}

pub fn run(options: &CliOptions, words: &[String]) -> ExitCode {
    let mut url = "about:blank".to_owned();
    let mut forced = None;
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--mode" => {
                forced = match rest.next().map(String::as_str) {
                    Some("kitty") => Some(Mode::Kitty),
                    Some("iterm") => Some(Mode::Iterm),
                    Some("sixel") => Some(Mode::Sixel),
                    Some("text") => Some(Mode::Text),
                    _ => {
                        eprintln!("orbweave: --mode takes kitty, iterm, sixel or text");
                        return ExitCode::from(2);
                    }
                };
            }
            other => url = other.to_owned(),
        }
    }
    if !tty::is_terminal() {
        eprintln!("orbweave: term needs an interactive terminal");
        return ExitCode::from(2);
    }
    let browsed = browse(options, &url, forced);
    tty::end_as_asked();
    match browsed {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("orbweave: {message}");
            ExitCode::from(1)
        }
    }
}

fn browse(options: &CliOptions, url: &str, forced: Option<Mode>) -> Result<(), String> {
    let endpoint = ensure_running(options.client.no_launch).map_err(|error| error.message())?;
    let connect = || Connection::open(&endpoint, &hello("cli", &options.client)).map_err(|error| error.to_string());
    let mut remote = Remote { connection: connect()?, tab: String::new() };
    let size = measured(tty::size().ok_or("cannot read the terminal size")?, None);
    let env = |key: &str| std::env::var(key).ok();
    let (detected, regions) = (detect(&env), !multiplexed(&env));
    let opened = remote.run("tab.open", json!({ "url": url, "background": true }))?;
    remote.tab = opened["tab"].as_str().ok_or("the browser did not open a tab")?.to_owned();
    let painting = Remote { connection: connect()?, tab: remote.tab.clone() };
    let result = show(&mut remote, painting, size, forced, detected, regions);
    let _ = remote.run("tab.close", json!({}));
    result
}

fn show(
    remote: &mut Remote,
    painting: Remote,
    size: tty::Size,
    forced: Option<Mode>,
    detected: Option<Mode>,
    regions: bool,
) -> Result<(), String> {
    let raw = tty::Raw::enter().map_err(|error| error.to_string())?;
    let replies = if asks_terminal(forced.or(detected), size, tty::REPORTS_PIXELS) {
        probe::ask().map_err(|error| error.to_string())?
    } else {
        probe::Replies::default()
    };
    let mode = choose(forced, detected, replies.sixel && tmux_passes_sixel());
    let cell = replies.cell_in(size);
    let size = measured(size, cell);
    let _screen = Screen::enter(&raw).map_err(|error| error.to_string())?;
    let view = View::new(size);
    let painter = Painter::new(&view, painting, mode, regions);
    std::thread::scope(|scope| {
        let painting = scope.spawn(|| painter.run());
        let mut session = Session { remote, view: &view, mode, cell, size, address: None };
        let listened = session.listen(&replies.typed);
        view.update(|state| state.wanted.ended = true);
        let painted = painting.join().unwrap_or_else(|_| Err("the terminal view stopped".to_owned()));
        session.drain_answers();
        listened.and(painted)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_pick_the_best_image_protocol() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| pairs.iter().find(|(name, _)| *name == key).map(|(_, value)| (*value).to_owned())
        };
        assert_eq!(detect(&env(&[("TERM", "xterm-kitty")])), Some(Mode::Kitty));
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "ghostty")])), Some(Mode::Kitty));
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "WezTerm")])), Some(Mode::Kitty));
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "iTerm.app")])), Some(Mode::Iterm));
        assert_eq!(detect(&env(&[("TERM", "xterm-256color")])), None);
        assert_eq!(detect(&env(&[("KITTY_WINDOW_ID", "1"), ("TMUX", "/tmp/tmux-0/default,1,0")])), None);
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "iTerm.app"), ("TERM", "screen-256color")])), None);
    }

    #[test]
    fn modes_are_chosen_in_order_and_the_flag_wins() {
        assert_eq!(choose(None, Some(Mode::Kitty), true), Mode::Kitty);
        assert_eq!(choose(None, Some(Mode::Iterm), true), Mode::Iterm);
        assert_eq!(choose(None, None, true), Mode::Sixel);
        assert_eq!(choose(None, None, false), Mode::Text);
        for forced in [Mode::Kitty, Mode::Iterm, Mode::Sixel, Mode::Text] {
            assert_eq!(choose(Some(forced), Some(Mode::Kitty), true), forced);
            assert_eq!(choose(Some(forced), None, false), forced);
        }
    }

    #[test]
    fn the_terminal_is_asked_only_for_what_is_unknown() {
        let unknown = tty::Size { cols: 100, rows: 30, width: 0, height: 0 };
        let known = tty::Size { width: 800, height: 600, ..unknown };
        for size in [unknown, known] {
            for reports_pixels in [true, false] {
                assert!(asks_terminal(None, size, reports_pixels));
                assert!(!asks_terminal(Some(Mode::Text), size, reports_pixels));
            }
        }
        assert!(asks_terminal(Some(Mode::Sixel), unknown, true));
        assert!(!asks_terminal(Some(Mode::Sixel), known, true));
        assert!(!asks_terminal(Some(Mode::Kitty), unknown, true));
        assert!(asks_terminal(Some(Mode::Kitty), unknown, false));
        assert!(!asks_terminal(Some(Mode::Kitty), known, false));
    }

    #[test]
    fn cells_are_measured_in_whole_pixels() {
        let bordered = tty::Size { cols: 100, rows: 30, width: 604, height: 394 };
        let size = measured(bordered, Some((9, 9)));
        assert_eq!((size.width, size.height), (600, 390));
        assert_eq!(surface_for(size), Surface { cols: 100, rows: 29, width: 600, height: 377, measured: true });
        let unknown = tty::Size { cols: 100, rows: 30, width: 0, height: 0 };
        assert_eq!(measured(unknown, None), unknown);
        assert_eq!(surface_for(unknown), Surface { cols: 100, rows: 29, width: 800, height: 464, measured: false });
        let asked = measured(unknown, Some((10, 20)));
        assert_eq!((asked.width, asked.height), (1000, 600));
        assert!(surface_for(asked).measured);
    }

    #[test]
    fn a_burst_of_wheel_turns_is_one_scroll() {
        let turn = |turns| Input::Wheel { col: 3, row: 4, turns };
        assert_eq!(merged(vec![turn(1), turn(1), turn(-1), Input::Ready, turn(1)]), vec![turn(1), Input::Ready, turn(1)]);
        assert_eq!((wheel_step((1600.0, 944.0), 59), wheel_step((800.0, 580.0), 29)), (80.0, 80.0));
        assert_eq!((wheel_step((800.0, 510.0), 30), wheel_step((800.0, 3000.0), 30)), (85.0, 100.0));
    }

    #[test]
    fn cells_map_to_viewport_points_and_sizes() {
        assert_eq!(point(1, 1, 100, 50, (1000.0, 500.0)), (5.0, 5.0));
        assert_eq!(point(100, 50, 100, 50, (1000.0, 500.0)), (995.0, 495.0));
        let retina = tty::Size { cols: 100, rows: 41, width: 1600, height: 1640 };
        assert_eq!(viewport_for(retina), (800.0, 800.0));
        let unknown = tty::Size { cols: 100, rows: 31, width: 0, height: 0 };
        assert_eq!(viewport_for(unknown), (800.0, 480.0));
    }
}
