use std::io::{self, Write};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::canvas::{Canvas, Part, Surface};
use super::frame::Area;
use super::text::{fit, text_rows, wrap};
use super::{Mode, Remote, surface_for, tty, viewport_for};

const FRAME: Duration = Duration::from_millis(16);
const FIRST_RETRY: Duration = Duration::from_millis(10);
const TEXT_RETRY: Duration = Duration::from_millis(60);
const STEADY: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_millis(1000);
const AWAY: Duration = Duration::from_secs(5);
const FRESH: Duration = Duration::from_secs(1);
const INFO_GAP: Duration = Duration::from_secs(1);
const REPAINT: Duration = Duration::from_millis(40);
const QUIET: Duration = Duration::from_millis(400);
const LOOK_AROUND: Duration = Duration::from_millis(500);
const LOOK_ANYWAY: Duration = Duration::from_secs(2);
const FIRST_ANSWER: Duration = Duration::from_millis(100);
const ANSWER: Duration = Duration::from_secs(2);
const REST: u32 = 15;
const TRIALS: u64 = 3;
const PIECE: usize = 16 * 1024;
const SMALL_CHANGE: usize = 4;
const SMALLEST_CLIP: usize = 16;
const MAX_FAILURES: u32 = 5;
const ASK_READY: &str = "\x1b[5n";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    pub size: tty::Size,
    pub inputs: u64,
    pub turned: i32,
    pub away: bool,
    pub offset: usize,
    pub line: Option<String>,
    pub ended: bool,
}

#[derive(Default)]
pub struct State {
    pub wanted: Wanted,
    pub asked: u64,
    pub answered: u64,
    pub finished: bool,
}

#[derive(Default)]
pub struct View {
    state: Mutex<State>,
    changed: Condvar,
}

impl View {
    pub fn new(size: tty::Size) -> View {
        let state = State { wanted: Wanted { size, ..Wanted::default() }, ..State::default() };
        View { state: Mutex::new(state), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn read<T>(&self, look: impl FnOnce(&State) -> T) -> T {
        look(&self.lock())
    }

    pub fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    fn wait(&self, limit: Duration, until: impl Fn(&State) -> bool) -> bool {
        let waited = self.changed.wait_timeout_while(self.lock(), limit, |state| !until(state));
        !waited.unwrap_or_else(PoisonError::into_inner).1.timed_out()
    }
}

struct Finish<'a>(&'a View);

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.0.update(|state| state.finished = true);
    }
}

#[derive(Default)]
struct Pace {
    delay: Duration,
}

impl Pace {
    fn after(&mut self, changed_cells: Option<usize>, fresh: bool, first: Duration, longest: Duration) -> Duration {
        self.delay = match changed_cells {
            Some(cells) if fresh || cells > SMALL_CHANGE => Duration::ZERO,
            Some(_) => STEADY,
            None => (self.delay * 2).clamp(first, longest),
        };
        self.delay
    }
}

pub struct Painter<'a> {
    view: &'a View,
    remote: Remote,
    mode: Mode,
    regions: bool,
    size: tty::Size,
    viewport: (f64, f64),
    canvas: Canvas,
    unchecked: Option<Instant>,
    turned: i32,
    hunting: bool,
    input_at: Instant,
    whole_at: Instant,
    whole_cost: Duration,
    page: String,
    lines: Vec<String>,
    shown_text: Vec<String>,
    shown_offset: usize,
    info: String,
    info_stale: bool,
    info_read: Option<Instant>,
    shown_line: String,
    failures: u32,
}

impl<'a> Painter<'a> {
    pub fn new(view: &'a View, remote: Remote, mode: Mode, regions: bool) -> Painter<'a> {
        Painter {
            view,
            remote,
            mode,
            regions,
            size: tty::Size::default(),
            viewport: (0.0, 0.0),
            canvas: Canvas::new(mode, regions),
            unchecked: None,
            turned: 0,
            hunting: false,
            input_at: Instant::now(),
            whole_at: Instant::now(),
            whole_cost: Duration::ZERO,
            page: String::new(),
            lines: Vec::new(),
            shown_text: Vec::new(),
            shown_offset: 0,
            info: String::new(),
            info_stale: true,
            info_read: None,
            shown_line: String::new(),
            failures: 0,
        }
    }

    pub fn run(mut self) -> Result<(), String> {
        let _finish = Finish(self.view);
        let mut pace = Pace::default();
        let mut seen = 0;
        let mut next = Instant::now();
        loop {
            let wanted = self.view.read(|state| state.wanted.clone());
            if wanted.ended {
                return Ok(());
            }
            if wanted.size != self.size {
                self.resize(wanted.size).map_err(|error| error.to_string())?;
                next = Instant::now();
            }
            if wanted.inputs != seen {
                seen = wanted.inputs;
                pace = Pace::default();
                next = Instant::now();
                self.input_at = next;
                self.hunting = true;
                self.info_stale = true;
            }
            self.draw_line(&wanted).map_err(|error| error.to_string())?;
            if self.mode == Mode::Text {
                self.paint_text(wanted.offset).map_err(|error| error.to_string())?;
            }
            let started = Instant::now();
            if started < next {
                self.view.wait(next - started, |state| state.wanted != wanted);
                continue;
            }
            let fresh = self.input_at.elapsed() < FRESH;
            self.hunting &= fresh;
            let changed = self.capture(&wanted)?;
            self.hunting &= changed.is_none();
            self.read_info(changed.is_some());
            let first = if self.mode == Mode::Text { TEXT_RETRY } else { FIRST_RETRY };
            let delay = pace.after(changed, fresh, first, if wanted.away { AWAY } else { IDLE.max(self.whole_cost * REST) });
            next = (Instant::now() + delay).max(started + FRAME);
        }
    }

    fn rows(&self) -> u16 {
        self.size.rows.saturating_sub(1).max(1)
    }

    fn resize(&mut self, size: tty::Size) -> io::Result<()> {
        self.size = size;
        self.viewport = viewport_for(size);
        if self.mode != Mode::Text {
            let _ = self.remote.run("viewport.set", json!({ "width": self.viewport.0 as u64, "height": self.viewport.1 as u64 }));
        }
        self.canvas = Canvas::new(self.mode, self.regions);
        self.lines = wrap(&self.page, usize::from(size.cols));
        self.shown_text.clear();
        self.shown_line.clear();
        self.send(if self.mode == Mode::Kitty { "\x1b[2J\x1b_Ga=d,d=A,q=2\x1b\\" } else { "\x1b[2J" })
    }

    fn capture(&mut self, wanted: &Wanted) -> Result<Option<usize>, String> {
        let taken = if self.mode == Mode::Text { self.capture_text() } else { self.capture_image(wanted) };
        match taken {
            Ok(changed) => {
                self.failures = 0;
                Ok(changed)
            }
            Err(message) => {
                self.failures += 1;
                self.info = format!(" {message}");
                if self.failures < MAX_FAILURES { Ok(None) } else { Err(message) }
            }
        }
    }

    fn capture_text(&mut self) -> Result<Option<usize>, String> {
        let page = self.remote.run("markdown", json!({ "maxChars": 200_000 }))?;
        let body = page["markdown"].as_str().or_else(|| page["text"].as_str()).unwrap_or_default();
        if body == self.page {
            return Ok(None);
        }
        self.page = body.to_owned();
        self.lines = wrap(body, usize::from(self.size.cols));
        self.paint_text(self.view.read(|state| state.wanted.offset)).map_err(|error| error.to_string())?;
        Ok(Some(usize::from(self.size.cols) * usize::from(self.rows())))
    }

    fn capture_image(&mut self, wanted: &Wanted) -> Result<Option<usize>, String> {
        let surface = surface_for(self.size);
        let turned = wanted.turned.wrapping_sub(self.turned);
        if turned != 0 {
            if let Some(cells) = self.capture_scroll(turned, &surface)? {
                return Ok(Some(cells));
            }
        } else if let Some(area) = self.canvas.busy_area(&surface).filter(|_| !self.should_look_around()) {
            let png = self.screenshot(Some(&area)).unwrap_or_default();
            match self.canvas.draw_part(&png, &area, &surface) {
                Part::Drawn(drawing) => {
                    self.unchecked.get_or_insert_with(Instant::now);
                    return self.present(&drawing.out, drawing.cells);
                }
                Part::Same if !self.hunting || self.input_at.elapsed() < REPAINT => return Ok(None),
                Part::Same | Part::Missed => {}
            }
        }
        self.whole_at = Instant::now();
        self.unchecked = None;
        let png = self.screenshot(None)?;
        self.whole_cost = self.whole_at.elapsed();
        self.turned = wanted.turned;
        match self.canvas.draw(&png, &surface)? {
            Some(drawing) => self.present(&drawing.out, drawing.cells),
            None => Ok(None),
        }
    }

    fn capture_scroll(&mut self, turned: i32, surface: &Surface) -> Result<Option<usize>, String> {
        let Some(area) = self.canvas.new_rows(turned, surface).filter(|_| !self.overdue()) else {
            return Ok(None);
        };
        let png = self.screenshot(Some(&area)).unwrap_or_default();
        let Some((shift, drawing)) = self.canvas.draw_scroll(&png, &area, turned, surface) else { return Ok(None) };
        self.turned = self.turned.wrapping_add(shift);
        self.unchecked.get_or_insert_with(Instant::now);
        self.present(&drawing.out, drawing.cells)
    }

    fn overdue(&self) -> bool {
        self.unchecked.is_some_and(|since| since.elapsed() > LOOK_ANYWAY)
    }

    fn should_look_around(&self) -> bool {
        if self.input_at.elapsed() < QUIET { self.overdue() && !self.hunting } else { self.whole_at.elapsed() > LOOK_AROUND }
    }

    fn present(&self, out: &str, cells: usize) -> Result<Option<usize>, String> {
        self.send_and_settle(out).map_err(|error| error.to_string())?;
        Ok(Some(cells))
    }

    fn screenshot(&mut self, area: Option<&Area>) -> Result<String, String> {
        let width = if self.mode == Mode::Sixel { surface_for(self.size).width } else { self.viewport.0 as usize };
        let mut args = json!({ "format": "png", "scale": "device", "maxWidth": width });
        if let (Some(area), Some(page_width)) = (area, self.canvas.page_width()) {
            let css = |pixels: usize| pixels as f64 * self.viewport.0 / page_width as f64;
            args["clip"] = json!({ "x": css(area.x), "y": css(area.y), "width": css(area.width), "height": css(area.height) });
            args["maxWidth"] = json!(area.width.max(SMALLEST_CLIP));
        }
        let mut shot = self.remote.run("screenshot", args)?;
        match shot["image"]["data"].take() {
            Value::String(data) => Ok(data),
            _ => Err("the browser sent no image".to_owned()),
        }
    }

    fn paint_text(&mut self, offset: usize) -> io::Result<()> {
        let rows = usize::from(self.rows());
        let cols = usize::from(self.size.cols);
        let last = self.lines.len().saturating_sub(rows);
        if offset > last && !self.lines.is_empty() {
            self.view.update(|state| state.wanted.offset = state.wanted.offset.min(last));
        }
        let offset = offset.min(last);
        let line = |row: usize| fit(self.lines.get(offset + row).map(String::as_str).unwrap_or_default(), cols);
        let page: Vec<String> = (0..rows).map(line).collect();
        let shift = offset as i64 - self.shown_offset as i64;
        let out = text_rows(&mut self.shown_text, page, shift);
        self.shown_offset = offset;
        if out.is_empty() { Ok(()) } else { self.send_and_settle(&out) }
    }

    fn read_info(&mut self, changed: bool) {
        self.info_stale |= changed;
        if !self.info_stale || self.info_read.is_some_and(|read| read.elapsed() < INFO_GAP) || self.failures > 0 {
            return;
        }
        let info = self.remote.run("page.info", json!({})).unwrap_or(Value::Null);
        let (title, url) = (info["title"].as_str().unwrap_or_default(), info["url"].as_str().unwrap_or_default());
        self.info = format!(" {title}  {url}  ^L address ^R reload ^Q quit");
        self.info_stale = changed;
        self.info_read = Some(Instant::now());
    }

    fn draw_line(&mut self, wanted: &Wanted) -> io::Result<()> {
        let line = fit(wanted.line.as_ref().unwrap_or(&self.info), usize::from(self.size.cols));
        if line == self.shown_line {
            return Ok(());
        }
        self.send(&format!("\x1b[{};1H\x1b[7m{line}\x1b[0m", self.size.rows))?;
        self.shown_line = line;
        Ok(())
    }

    fn send(&self, text: &str) -> io::Result<()> {
        for piece in text.as_bytes().chunks(PIECE) {
            if self.view.read(|state| state.wanted.ended) {
                break;
            }
            let mut stdout = io::stdout().lock();
            stdout.write_all(piece)?;
            stdout.flush()?;
        }
        Ok(())
    }

    fn send_and_settle(&self, text: &str) -> io::Result<()> {
        self.send(text)?;
        let (asked, answered, ended) = self.view.read(|state| (state.asked, state.answered, state.wanted.ended));
        if ended || (answered == 0 && asked >= TRIALS) {
            return Ok(());
        }
        let asked = asked + 1;
        self.view.update(|state| state.asked = asked);
        self.send(ASK_READY)?;
        let limit = if answered == 0 { FIRST_ANSWER } else { ANSWER };
        if !self.view.wait(limit, |state| state.answered >= asked || state.wanted.ended) && answered > 0 {
            self.view.update(|state| state.asked = state.answered);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONGEST: Duration = Duration::from_millis(100);

    #[test]
    fn polling_backs_off_while_nothing_changes() {
        let mut pace = Pace::default();
        let waits: Vec<u128> = (0..6).map(|_| pace.after(None, true, FIRST_RETRY, LONGEST).as_millis()).collect();
        assert_eq!(waits, [10, 20, 40, 80, 100, 100]);
        assert_eq!(pace.after(Some(500), false, FIRST_RETRY, LONGEST), Duration::ZERO);
        assert_eq!(pace.after(Some(1), true, FIRST_RETRY, LONGEST), Duration::ZERO);
        assert_eq!(pace.after(Some(1), false, FIRST_RETRY, LONGEST), STEADY);
    }

    #[test]
    fn waiting_ends_when_the_state_matches() {
        let view = View::new(tty::Size::default());
        assert!(!view.wait(Duration::ZERO, |state| state.wanted.ended));
        view.update(|state| state.wanted.ended = true);
        assert!(view.wait(Duration::from_secs(60), |state| state.wanted.ended));
    }
}
