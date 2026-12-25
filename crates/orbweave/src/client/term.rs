use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use orbweave_sys::tty;
use serde_json::{Value, json};

use super::{Connection, RUN, ensure_running, hello, outcome_from_value};
use crate::role::CliOptions;

const CHUNK: usize = 4096;
const FAST: Duration = Duration::from_millis(60);
const STEADY: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_millis(1000);
const BUSY_WINDOW: Duration = Duration::from_millis(1500);
const IDLE_AFTER: Duration = Duration::from_secs(5);
const MIN_VIEWPORT: f64 = 200.0;
const WHEEL_STEP: f64 = 80.0;
const HELP: &str = "Usage: orbweave term [url] [--mode kitty|iterm|text]\n\nBrowse in this terminal with a hidden tab. Ctrl+L opens an address, Ctrl+R reloads, Alt+Left and Alt+Right go back and forward, Ctrl+Q quits.\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Kitty,
    Iterm,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Click { col: u16, row: u16, button: &'static str },
    Wheel { col: u16, row: u16, dy: f64 },
    Key(&'static str),
    Text(String),
    Quit,
    Address,
    Reload,
    Back,
    Forward,
}

pub fn detect(env: &dyn Fn(&str) -> Option<String>) -> Mode {
    let term = env("TERM").unwrap_or_default();
    let program = env("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    if term.contains("kitty")
        || env("KITTY_WINDOW_ID").is_some()
        || program == "ghostty"
        || program == "wezterm"
        || term.contains("ghostty")
    {
        return Mode::Kitty;
    }
    if program == "iterm.app" {
        return Mode::Iterm;
    }
    Mode::Text
}

fn sgr_mouse(body: &str, pressed: bool) -> Option<Input> {
    let mut parts = body.split(';').map(|part| part.parse::<u16>().ok());
    let (code, col, row) = (parts.next()??, parts.next()??, parts.next()??);
    if code & 32 != 0 {
        return None;
    }
    let base = code & !(4 | 8 | 16);
    match base {
        64 => Some(Input::Wheel { col, row, dy: -WHEEL_STEP }),
        65 => Some(Input::Wheel { col, row, dy: WHEEL_STEP }),
        0..=2 if pressed => Some(Input::Click { col, row, button: ["left", "middle", "right"][usize::from(base)] }),
        _ => None,
    }
}

fn csi_key(body: &str, last: u8) -> Option<Input> {
    let alt = body.ends_with(";3");
    Some(match (last, alt) {
        (b'D', true) => Input::Back,
        (b'C', true) => Input::Forward,
        (b'A', _) => Input::Key("ArrowUp"),
        (b'B', _) => Input::Key("ArrowDown"),
        (b'C', _) => Input::Key("ArrowRight"),
        (b'D', _) => Input::Key("ArrowLeft"),
        (b'H', _) => Input::Key("Home"),
        (b'F', _) => Input::Key("End"),
        (b'Z', _) => Input::Key("Shift+Tab"),
        (b'~', _) => match body {
            "3" => Input::Key("Delete"),
            "5" => Input::Key("PageUp"),
            "6" => Input::Key("PageDown"),
            "1" | "7" => Input::Key("Home"),
            "4" | "8" => Input::Key("End"),
            _ => return None,
        },
        _ => return None,
    })
}

pub fn parse_input(bytes: &[u8]) -> Vec<Input> {
    let mut inputs = Vec::new();
    let mut text = String::new();
    let mut index = 0;
    let flush = |text: &mut String, inputs: &mut Vec<Input>| {
        if !text.is_empty() {
            inputs.push(Input::Text(std::mem::take(text)));
        }
    };
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0x1b {
            flush(&mut text, &mut inputs);
            match bytes.get(index + 1) {
                Some(b'[') => {
                    let start = index + 2;
                    let end = (start..bytes.len()).find(|&at| (0x40..=0x7e).contains(&bytes[at]));
                    let Some(end) = end else { break };
                    let body = String::from_utf8_lossy(&bytes[start..end]).into_owned();
                    let parsed = match body.strip_prefix('<') {
                        Some(mouse) => sgr_mouse(mouse, bytes[end] == b'M'),
                        None => csi_key(&body, bytes[end]),
                    };
                    inputs.extend(parsed);
                    index = end + 1;
                }
                Some(b'O') if index + 2 < bytes.len() => {
                    inputs.extend(csi_key("", bytes[index + 2]));
                    index += 3;
                }
                Some(b'b') => {
                    inputs.push(Input::Back);
                    index += 2;
                }
                Some(b'f') => {
                    inputs.push(Input::Forward);
                    index += 2;
                }
                _ => {
                    inputs.push(Input::Key("Escape"));
                    index += 1;
                }
            }
            continue;
        }
        let special = match byte {
            0x11 | 0x03 => Some(Input::Quit),
            0x0c => Some(Input::Address),
            0x12 => Some(Input::Reload),
            b'\r' | b'\n' => Some(Input::Key("Enter")),
            b'\t' => Some(Input::Key("Tab")),
            0x7f | 0x08 => Some(Input::Key("Backspace")),
            0x01..=0x1a => None,
            _ => {
                let width = match byte {
                    0x00..=0x7f => 1,
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                let end = (index + width).min(bytes.len());
                text.push_str(&String::from_utf8_lossy(&bytes[index..end]));
                index = end;
                continue;
            }
        };
        flush(&mut text, &mut inputs);
        inputs.extend(special);
        index += 1;
    }
    flush(&mut text, &mut inputs);
    inputs
}

pub fn kitty_frame(png_base64: &str, cols: u16, rows: u16) -> String {
    let mut out = String::from("\x1b[H");
    let chunks: Vec<&[u8]> = png_base64.as_bytes().chunks(CHUNK).collect();
    for (index, chunk) in chunks.iter().enumerate() {
        let more = u8::from(index + 1 < chunks.len());
        let chunk = std::str::from_utf8(chunk).unwrap_or_default();
        if index == 0 {
            out.push_str(&format!("\x1b_Ga=T,f=100,i=1,p=1,q=2,C=1,c={cols},r={rows},m={more};{chunk}\x1b\\"));
        } else {
            out.push_str(&format!("\x1b_Gm={more};{chunk}\x1b\\"));
        }
    }
    out
}

pub fn iterm_frame(png_base64: &str, cols: u16, rows: u16) -> String {
    format!("\x1b[H\x1b]1337;File=inline=1;width={cols};height={rows};preserveAspectRatio=0:{png_base64}\x07")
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
        (f64::from(size.cols) * 8.0, rows * 16.0)
    };
    let cell_width = width / f64::from(size.cols.max(1));
    let density = if cell_width >= 14.0 { 2.0 } else { 1.0 };
    ((width / density).round().max(MIN_VIEWPORT), (height / density).round().max(MIN_VIEWPORT))
}

pub fn fit(text: &str, cols: usize) -> String {
    let mut line: String = text.chars().filter(|c| !c.is_control()).take(cols).collect();
    let used = line.chars().count();
    line.extend(std::iter::repeat_n(' ', cols.saturating_sub(used)));
    line
}

struct Session {
    connection: Connection,
    tab: String,
    mode: Mode,
    size: tty::Size,
    viewport: (f64, f64),
    last_frame: Option<[u8; 32]>,
    text_lines: Vec<String>,
    text_offset: usize,
    status: String,
}

impl Session {
    fn run(&mut self, id: &str, mut args: Value) -> Result<Value, String> {
        if !self.tab.is_empty() && args.get("tab").is_none() && id != "tab.open" {
            args["tab"] = json!(self.tab);
        }
        let result = self.connection.request(RUN, json!({ "id": id, "args": args })).map_err(|error| error.to_string())?;
        outcome_from_value(&result).map_err(|failure| failure.line())
    }

    fn resize(&mut self, size: tty::Size) {
        self.size = size;
        self.viewport = viewport_for(size);
        if self.mode != Mode::Text {
            let _ = self.run("viewport.set", json!({ "width": self.viewport.0 as u64, "height": self.viewport.1 as u64 }));
        }
        self.last_frame = None;
        let _ = write(&format!("\x1b[2J{}", if self.mode == Mode::Kitty { "\x1b_Ga=d,d=A,q=2\x1b\\" } else { "" }));
    }

    fn draw_status(&mut self) -> io::Result<()> {
        let info = self.run("page.info", json!({})).unwrap_or(Value::Null);
        let title = info["title"].as_str().unwrap_or_default();
        let url = info["url"].as_str().unwrap_or_default();
        self.status = format!(" {title}  {url}  ^L address ^R reload ^Q quit");
        let line = fit(&self.status, usize::from(self.size.cols));
        write(&format!("\x1b[{};1H\x1b[7m{line}\x1b[0m", self.size.rows))
    }

    fn paint(&mut self) -> io::Result<bool> {
        let rows = self.size.rows.saturating_sub(1).max(1);
        if self.mode == Mode::Text {
            return self.paint_text(rows);
        }
        let shot = self.run("screenshot", json!({ "format": "png", "maxWidth": self.viewport.0 as u64 })).map_err(io::Error::other)?;
        let data = shot["image"]["data"].as_str().unwrap_or_default();
        let digest = orbweave_sys::sha256(data.as_bytes());
        if self.last_frame == Some(digest) {
            return Ok(false);
        }
        self.last_frame = Some(digest);
        let frame = match self.mode {
            Mode::Kitty => kitty_frame(data, self.size.cols, rows),
            _ => iterm_frame(data, self.size.cols, rows),
        };
        write(&frame)?;
        self.draw_status()?;
        Ok(true)
    }

    fn paint_text(&mut self, rows: u16) -> io::Result<bool> {
        let page = self.run("markdown", json!({ "maxChars": 200_000 })).unwrap_or(Value::Null);
        let body = page["markdown"].as_str().or_else(|| page["text"].as_str()).unwrap_or_default();
        let digest = orbweave_sys::sha256(format!("{}:{body}", self.text_offset).as_bytes());
        if self.last_frame == Some(digest) {
            return Ok(false);
        }
        self.last_frame = Some(digest);
        let cols = usize::from(self.size.cols);
        self.text_lines = wrap(body, cols);
        let mut out = String::from("\x1b[H");
        for row in 0..usize::from(rows) {
            let line = self.text_lines.get(self.text_offset + row).map(String::as_str).unwrap_or_default();
            out.push_str(&fit(line, cols));
            out.push_str("\r\n");
        }
        write(&out)?;
        self.draw_status()?;
        Ok(true)
    }

    fn act(&mut self, input: Input) -> Result<bool, String> {
        let rows = self.size.rows.saturating_sub(1).max(1);
        match input {
            Input::Quit => return Ok(false),
            Input::Click { col, row, button } if row <= rows && self.mode != Mode::Text => {
                let (x, y) = point(col, row, self.size.cols, rows, self.viewport);
                self.run("mouse.click", json!({ "x": x, "y": y, "button": button }))?;
            }
            Input::Wheel { dy, .. } if self.mode == Mode::Text => {
                let step = if dy > 0.0 { 3 } else { 0 };
                self.text_offset = if step > 0 { self.text_offset + step } else { self.text_offset.saturating_sub(3) };
            }
            Input::Wheel { col, row, dy } => {
                let (x, y) = point(col, row.min(rows), self.size.cols, rows, self.viewport);
                self.run("mouse.wheel", json!({ "x": x, "y": y, "dy": dy }))?;
            }
            Input::Key(key) if self.mode == Mode::Text && matches!(key, "PageDown" | "PageUp" | "ArrowDown" | "ArrowUp") => {
                let step = if key.starts_with("Page") { usize::from(rows) } else { 1 };
                self.text_offset = if key.ends_with("Down") || key == "PageDown" {
                    self.text_offset + step
                } else {
                    self.text_offset.saturating_sub(step)
                };
            }
            Input::Key(key) => {
                self.run("press", json!({ "keys": key, "input": "native", "quiet": true, "settle": "none" }))?;
            }
            Input::Text(text) => {
                self.run("keyboard.type", json!({ "text": text }))?;
            }
            Input::Reload => {
                self.run("history.nav", json!({ "action": "reload" }))?;
            }
            Input::Back => {
                self.run("history.nav", json!({ "action": "back" }))?;
            }
            Input::Forward => {
                self.run("history.nav", json!({ "action": "forward" }))?;
            }
            Input::Address => {
                if let Some(url) = self.prompt("Open: ").map_err(|error| error.to_string())? {
                    self.text_offset = 0;
                    self.run("navigate", json!({ "url": url }))?;
                }
            }
            Input::Click { .. } => {}
        }
        Ok(true)
    }

    fn prompt(&mut self, label: &str) -> io::Result<Option<String>> {
        let mut typed = String::new();
        let mut buffer = [0u8; 256];
        loop {
            let line = fit(&format!("{label}{typed}"), usize::from(self.size.cols));
            write(&format!("\x1b[{};1H\x1b[7m{line}\x1b[0m", self.size.rows))?;
            let count = tty::read_input(IDLE, &mut buffer)?;
            for input in parse_input(&buffer[..count]) {
                match input {
                    Input::Key("Enter") => return Ok(Some(typed.trim().to_owned()).filter(|url| !url.is_empty())),
                    Input::Key("Escape") | Input::Quit => return Ok(None),
                    Input::Key("Backspace") => {
                        typed.pop();
                    }
                    Input::Text(text) => typed.push_str(&text),
                    _ => {}
                }
            }
        }
    }
}

fn wrap(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut lines = Vec::new();
    for source in text.lines() {
        let chars: Vec<char> = source.chars().collect();
        if chars.is_empty() {
            lines.push(String::new());
        }
        for piece in chars.chunks(cols) {
            lines.push(piece.iter().collect());
        }
    }
    lines
}

fn write(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

struct Screen;

impl Screen {
    fn enter() -> io::Result<Screen> {
        write("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[2J")?;
        Ok(Screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = write("\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l");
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
                    Some("text") => Some(Mode::Text),
                    _ => {
                        eprintln!("orbweave: --mode takes kitty, iterm or text");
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
    match browse(options, &url, forced.unwrap_or_else(|| detect(&|key| std::env::var(key).ok()))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("orbweave: {message}");
            ExitCode::from(1)
        }
    }
}

fn browse(options: &CliOptions, url: &str, mode: Mode) -> Result<(), String> {
    let endpoint = ensure_running(options.client.no_launch).map_err(|error| error.message())?;
    let connection = Connection::open(&endpoint, &hello("cli", &options.client)).map_err(|error| error.to_string())?;
    let size = tty::size().ok_or("cannot read the terminal size")?;
    let mut session = Session {
        connection,
        tab: String::new(),
        mode,
        size,
        viewport: viewport_for(size),
        last_frame: None,
        text_lines: Vec::new(),
        text_offset: 0,
        status: String::new(),
    };
    let opened = session.run("tab.open", json!({ "url": url, "background": true }))?;
    session.tab = opened["tab"].as_str().ok_or("the browser did not open a tab")?.to_owned();
    let result = (|| {
        let _raw = tty::Raw::enter().map_err(|error| error.to_string())?;
        let _screen = Screen::enter().map_err(|error| error.to_string())?;
        session.resize(size);
        event_loop(&mut session)
    })();
    let tab = session.tab.clone();
    let _ = session.run("tab.close", json!({ "tab": tab }));
    result
}

fn event_loop(session: &mut Session) -> Result<(), String> {
    let mut buffer = [0u8; 4096];
    let mut last_input = Instant::now();
    let mut last_change = Instant::now();
    loop {
        if let Some(size) = tty::size().filter(|size| *size != session.size) {
            session.resize(size);
        }
        if session.paint().map_err(|error| error.to_string())? {
            last_change = Instant::now();
        }
        let wait = if last_input.elapsed() < BUSY_WINDOW {
            FAST
        } else if last_change.elapsed() < IDLE_AFTER {
            STEADY
        } else {
            IDLE
        };
        let count = tty::read_input(wait, &mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            continue;
        }
        last_input = Instant::now();
        for input in parse_input(&buffer[..count]) {
            match session.act(input) {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(message) => session.status = message,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_pick_the_best_image_protocol() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| pairs.iter().find(|(name, _)| *name == key).map(|(_, value)| (*value).to_owned())
        };
        assert_eq!(detect(&env(&[("TERM", "xterm-kitty")])), Mode::Kitty);
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "ghostty")])), Mode::Kitty);
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "WezTerm")])), Mode::Kitty);
        assert_eq!(detect(&env(&[("TERM_PROGRAM", "iTerm.app")])), Mode::Iterm);
        assert_eq!(detect(&env(&[("TERM", "xterm-256color")])), Mode::Text);
    }

    #[test]
    fn mouse_keys_and_text_are_parsed() {
        assert_eq!(parse_input(b"\x1b[<0;10;5M\x1b[<0;10;5m"), vec![Input::Click { col: 10, row: 5, button: "left" }]);
        assert_eq!(parse_input(b"\x1b[<2;1;1M"), vec![Input::Click { col: 1, row: 1, button: "right" }]);
        assert_eq!(parse_input(b"\x1b[<65;3;4M"), vec![Input::Wheel { col: 3, row: 4, dy: WHEEL_STEP }]);
        assert_eq!(parse_input(b"\x1b[<35;3;4M"), Vec::<Input>::new());
        assert_eq!(parse_input(b"hi\r"), vec![Input::Text("hi".into()), Input::Key("Enter")]);
        assert_eq!(parse_input("é".as_bytes()), vec![Input::Text("é".into())]);
        assert_eq!(parse_input(b"\x1b[A\x1b[5~\x1b[1;3D"), vec![Input::Key("ArrowUp"), Input::Key("PageUp"), Input::Back]);
        assert_eq!(parse_input(b"\x11"), vec![Input::Quit]);
        assert_eq!(parse_input(b"\x0c\x12\x7f"), vec![Input::Address, Input::Reload, Input::Key("Backspace")]);
        assert_eq!(parse_input(b"\x1b"), vec![Input::Key("Escape")]);
    }

    #[test]
    fn frames_are_chunked_for_kitty_and_inline_for_iterm() {
        let data = "A".repeat(CHUNK + 10);
        let frame = kitty_frame(&data, 80, 23);
        assert!(frame.starts_with("\x1b[H\x1b_Ga=T,f=100,i=1,p=1,q=2,C=1,c=80,r=23,m=1;"));
        assert!(frame.ends_with(&format!("\x1b_Gm=0;{}\x1b\\", "A".repeat(10))));
        assert!(iterm_frame("QUJD", 80, 23).contains("File=inline=1;width=80;height=23;preserveAspectRatio=0:QUJD\x07"));
    }

    #[test]
    fn cells_map_to_viewport_points_and_sizes() {
        assert_eq!(point(1, 1, 100, 50, (1000.0, 500.0)), (5.0, 5.0));
        assert_eq!(point(100, 50, 100, 50, (1000.0, 500.0)), (995.0, 495.0));
        let retina = tty::Size { cols: 100, rows: 41, width: 1600, height: 1640 };
        assert_eq!(viewport_for(retina), (800.0, 800.0));
        let unknown = tty::Size { cols: 100, rows: 31, width: 0, height: 0 };
        assert_eq!(viewport_for(unknown), (800.0, 480.0));
        assert_eq!(fit("abc", 5), "abc  ");
        assert_eq!(wrap("abcdef\n\nxy", 4), vec!["abcd", "ef", "", "xy"]);
    }
}
