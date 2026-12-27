use orbweave_sys::base64;

use super::Mode;
use super::frame::{Area, Change, Frame};
use super::sixel;

const CHUNK: usize = 4096;
const BASE_LAYER: u32 = 1;
const START_FRAME: &str = "\x1b[?2026h";
const END_FRAME: &str = "\x1b[?2026l";
const MAX_LAYERS: usize = 64;
const SIXEL_LIMIT: usize = 1000;
const BUSY_MARGIN: (u16, u16) = (8, 1);
const OVERLAP: u16 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub cols: u16,
    pub rows: u16,
    pub width: usize,
    pub height: usize,
    pub measured: bool,
}

#[derive(Debug, PartialEq)]
pub struct Drawing {
    pub out: String,
    pub cells: usize,
}

pub enum Part {
    Missed,
    Same,
    Drawn(Drawing),
}

struct Layer {
    id: u32,
    area: Area,
    hidden: usize,
}

impl Layer {
    fn moved(&mut self, shift: i32, rows: i32) -> bool {
        let step = self.area.height / usize::from(self.area.rows);
        let (top, bottom) = (i32::from(self.area.row) - shift, i32::from(self.area.row + self.area.rows) - shift);
        let (first, last) = (top.max(0), bottom.min(rows));
        if first >= last {
            return false;
        }
        self.hidden += (first - top) as usize * step;
        self.area.row = first as u16;
        self.area.rows = (last - first) as u16;
        self.area.y = first as usize * step;
        self.area.height = (last - first) as usize * step;
        true
    }
}

pub struct Canvas {
    regions: bool,
    mode: Mode,
    digest: Option<[u8; 32]>,
    shown: Option<Frame>,
    busy: Option<Area>,
    scrolls_whole: bool,
    layers: Vec<Layer>,
    next_layer: u32,
}

fn cursor(area: &Area) -> String {
    match (area.row, area.col) {
        (0, 0) => "\x1b[H".to_owned(),
        (row, col) => format!("\x1b[{};{}H", row + 1, col + 1),
    }
}

fn kitty_image(png: &str, area: &Area, layer: u32) -> String {
    let mut out = cursor(area);
    let chunks: Vec<&[u8]> = png.as_bytes().chunks(CHUNK).collect();
    for (index, chunk) in chunks.iter().enumerate() {
        let more = u8::from(index + 1 < chunks.len());
        let chunk = std::str::from_utf8(chunk).unwrap_or_default();
        if index == 0 {
            let (cols, rows) = (area.cols, area.rows);
            out.push_str(&format!("\x1b_Ga=T,f=100,i={layer},p=1,z={layer},q=2,C=1,c={cols},r={rows},m={more};{chunk}\x1b\\"));
        } else {
            out.push_str(&format!("\x1b_Gm={more};{chunk}\x1b\\"));
        }
    }
    out
}

fn kitty_delete(layer: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={layer},q=2\x1b\\")
}

fn kitty_move(layer: &Layer) -> String {
    let Layer { id, area, hidden } = layer;
    let Area { cols, rows, width, height, .. } = area;
    format!("{}\x1b_Ga=p,i={id},p=1,z={id},q=2,C=1,x=0,y={hidden},w={width},h={height},c={cols},r={rows}\x1b\\", cursor(area))
}

fn decoded_part(png: &str, area: &Area) -> Option<Frame> {
    let part = Frame::decode_png(&base64::decode(png).ok()?)?;
    ((part.width, part.height) == (area.width, area.height)).then_some(part)
}

fn framed(moves: &str, images: &str, areas: &[Area]) -> String {
    if moves.is_empty() && areas.len() < 2 { images.to_owned() } else { format!("{START_FRAME}{moves}{images}{END_FRAME}") }
}

pub fn scroll_region(shift: i32, rows: u16) -> String {
    if shift == 0 {
        return String::new();
    }
    let direction = if shift > 0 { 'S' } else { 'T' };
    format!("\x1b[1;{rows}r\x1b[{}{direction}\x1b[r", shift.unsigned_abs())
}

fn iterm_image(png: &str, area: &Area) -> String {
    let (cols, rows) = (area.cols, area.rows);
    format!("{}\x1b]1337;File=inline=1;width={cols};height={rows};preserveAspectRatio=0:{png}\x07", cursor(area))
}

fn sixel_images(frame: &Frame, areas: &[Area], surface: &Surface) -> String {
    let cell = (surface.width / usize::from(surface.cols), surface.height / usize::from(surface.rows));
    let scaled = |area: &Area| frame.scaled(area, usize::from(area.cols) * cell.0, usize::from(area.rows) * cell.1);
    let images: Vec<(&Area, Frame)> = areas.iter().map(|area| (area, scaled(area))).collect();
    let encode = |(area, image, part): (&Area, &Frame, Area)| {
        cursor(&Area { col: area.col + part.col, row: area.row + part.row, ..part }) + &sixel::encode(image, &part)
    };
    let split = |(area, image): &'_ (&Area, Frame)| image.whole(area.cols, area.rows).split(SIXEL_LIMIT);
    let mut parts: Vec<_> = images.iter().flat_map(|pair| split(pair).into_iter().map(move |part| (pair.0, &pair.1, part))).collect();
    let Some(last) = parts.pop() else { return String::new() };
    std::thread::scope(|scope| {
        let others: Vec<_> = parts.into_iter().map(|part| scope.spawn(move || encode(part))).collect();
        let last = encode(last);
        others.into_iter().map(|part| part.join().unwrap_or_default()).chain([last]).collect()
    })
}

impl Canvas {
    pub fn new(mode: Mode, regions: bool) -> Canvas {
        Canvas {
            regions,
            mode,
            digest: None,
            shown: None,
            busy: None,
            scrolls_whole: false,
            layers: Vec::new(),
            next_layer: BASE_LAYER + 1,
        }
    }

    pub fn draw(&mut self, png: &str, surface: &Surface) -> Result<Option<Drawing>, String> {
        let digest = orbweave_sys::sha256(png.as_bytes());
        if self.digest == Some(digest) {
            return Ok(None);
        }
        self.digest = Some(digest);
        let frame = Frame::decode_png(&base64::decode(png).map_err(|_| "the screenshot is not base64 text")?);
        let next = match (frame, self.mode) {
            (Some(frame), _) => frame,
            (None, Mode::Sixel) => return Err("the screenshot is not a readable PNG".into()),
            (None, _) => Frame { width: 0, height: 0, rgb: Vec::new(), color_chunks: Vec::new() },
        };
        let (shift, change) = self.change(&next, surface);
        self.learn(shift, &change, surface);
        Ok(self.show(Some(png), next, change, shift, surface))
    }

    pub fn page_width(&self) -> Option<usize> {
        self.shown.as_ref().map(|frame| frame.width)
    }

    fn draws_parts(&self) -> bool {
        self.mode == Mode::Sixel || Frame::encodes()
    }

    pub fn busy_area(&self, surface: &Surface) -> Option<Area> {
        let busy =
            self.busy.filter(|busy| self.draws_parts() && busy.cells() * 2 < usize::from(surface.cols) * usize::from(surface.rows))?;
        let (col, row) = (busy.col.saturating_sub(BUSY_MARGIN.0), busy.row.saturating_sub(BUSY_MARGIN.1));
        let cols = (busy.col + busy.cols + BUSY_MARGIN.0).min(surface.cols) - col;
        let rows = (busy.row + busy.rows + BUSY_MARGIN.1).min(surface.rows) - row;
        self.shown.as_ref()?.cells(col, row, cols, rows, (surface.cols, surface.rows))
    }

    pub fn new_rows(&self, rows: i32, surface: &Surface) -> Option<Area> {
        let count = u16::try_from(rows.unsigned_abs()).ok()?.checked_mul(2)?.checked_add(OVERLAP)?;
        if !self.scrolls_whole || !self.draws_parts() || rows == 0 || count > surface.rows / 2 {
            return None;
        }
        let row = if rows > 0 { surface.rows - count } else { 0 };
        self.shown.as_ref()?.cells(0, row, surface.cols, count, (surface.cols, surface.rows))
    }

    pub fn draw_part(&mut self, png: &str, area: &Area, surface: &Surface) -> Part {
        let Some((shown, part)) = self.shown.as_ref().zip(decoded_part(png, area)) else { return Part::Missed };
        let mut next = shown.clone();
        next.paste(&part, area);
        let change = shown.change(&next, surface.cols, surface.rows);
        self.busy = self.busy_after(&change);
        self.show(None, next, change, 0, surface).map_or(Part::Same, Part::Drawn)
    }

    pub fn draw_scroll(&mut self, png: &str, area: &Area, step: i32, surface: &Surface) -> Option<(i32, Drawing)> {
        let (shown, part) = self.shown.as_ref().zip(decoded_part(png, area))?;
        let (shift, next) = [step, step * 2].into_iter().find_map(|shift| {
            let mut next = shown.scrolled(shift, surface.rows, shown);
            let before = next.clone();
            next.paste(&part, area);
            let (first, count) = (shift.unsigned_abs() as u16, area.rows - shift.unsigned_abs() as u16);
            let row = if shift > 0 { area.row } else { first };
            let kept = next.cells(0, row, surface.cols, count, (surface.cols, surface.rows))?;
            let same = (0..kept.height).all(|line| before.line(&kept, line) == next.line(&kept, line));
            let start = next.line(&kept, 0);
            let detailed = (1..kept.height).any(|line| next.line(&kept, line) != start);
            (same && detailed).then_some((shift, next))
        })?;
        let change = shown.scrolled(shift, surface.rows, &next).change(&next, surface.cols, surface.rows);
        self.busy = None;
        self.show(None, next, change, shift, surface).map(|drawing| (shift, drawing))
    }

    fn busy_after(&self, change: &Change) -> Option<Area> {
        match change {
            Change::Same => self.busy,
            Change::Areas(areas) => areas.iter().copied().reduce(|all, area| all.joined(&area)),
            Change::Full => None,
        }
    }

    fn learn(&mut self, shift: i32, change: &Change, surface: &Surface) {
        self.busy = if shift == 0 { self.busy_after(change) } else { None };
        match change {
            Change::Areas(areas) if shift != 0 => {
                let row = if shift > 0 { i32::from(surface.rows) - shift } else { 0 };
                self.scrolls_whole =
                    areas.iter().all(|area| i32::from(area.row) >= row && i32::from(area.row + area.rows) <= row + shift.abs());
            }
            Change::Full => self.scrolls_whole = false,
            _ => {}
        }
    }

    fn show(&mut self, png: Option<&str>, next: Frame, change: Change, shift: i32, surface: &Surface) -> Option<Drawing> {
        if png.is_none() {
            self.digest = None;
        }
        let cells = change.cells(surface.cols, surface.rows);
        let out = match &change {
            Change::Same => None,
            Change::Areas(areas) => {
                self.draw_areas(png, &next, areas, shift, surface).or_else(|| Some(self.draw_whole(png, &next, surface)))
            }
            Change::Full => Some(self.draw_whole(png, &next, surface)),
        };
        self.shown = Some(next).filter(|frame| frame.width > 0);
        out.map(|out| Drawing { out, cells })
    }

    fn change(&self, next: &Frame, surface: &Surface) -> (i32, Change) {
        let Surface { cols, rows, .. } = *surface;
        let Some(shown) = &self.shown else { return (0, Change::Full) };
        let still = shown.change(next, cols, rows);
        let scrolls = match self.mode {
            Mode::Kitty => true,
            Mode::Iterm => self.regions,
            Mode::Sixel => self.regions && surface.measured,
            Mode::Text => false,
        };
        if !scrolls || still != Change::Full {
            return (0, still);
        }
        let Some(shift) = shown.scroll_to(next, rows) else { return (0, still) };
        match shown.scrolled(shift, rows, next).change(next, cols, rows) {
            Change::Full => (0, still),
            moved => (shift, moved),
        }
    }

    fn draw_whole(&mut self, png: Option<&str>, frame: &Frame, surface: &Surface) -> String {
        let whole = frame.whole(surface.cols, surface.rows);
        let encoded = || frame.encode_png(&whole).map(|png| base64::encode(&png)).unwrap_or_default();
        let png = match png {
            Some(png) => png.to_owned(),
            None if self.mode == Mode::Sixel => String::new(),
            None => encoded(),
        };
        match self.mode {
            Mode::Kitty => self.kitty_base(&png, whole),
            Mode::Sixel if surface.measured => sixel_images(frame, &[whole], surface),
            Mode::Sixel => {
                let image = frame.scaled(&whole, surface.width, surface.height);
                cursor(&whole) + &sixel::encode(&image, &image.whole(surface.cols, surface.rows))
            }
            _ => iterm_image(&png, &whole),
        }
    }

    fn draw_areas(&mut self, png: Option<&str>, frame: &Frame, areas: &[Area], shift: i32, surface: &Surface) -> Option<String> {
        if self.mode == Mode::Sixel {
            return surface.measured.then(|| framed(&scroll_region(shift, surface.rows), &sixel_images(frame, areas, surface), areas));
        }
        let parts: Vec<(Area, String)> =
            areas.iter().map(|area| Some((*area, base64::encode(&frame.encode_png(area)?)))).collect::<Option<_>>()?;
        if png.is_some_and(|png| parts.iter().map(|(_, part)| part.len()).sum::<usize>() >= png.len()) {
            return None;
        }
        if self.mode != Mode::Kitty {
            let images: String = parts.iter().map(|(area, part)| iterm_image(part, area)).collect();
            return Some(framed(&scroll_region(shift, surface.rows), &images, areas));
        }
        if self.layers.len() + parts.len() > MAX_LAYERS {
            return None;
        }
        let moves = self.move_layers(shift, surface.rows);
        Some(framed(&moves, &self.kitty_layers(&parts), areas))
    }

    fn kitty_base(&mut self, png: &str, whole: Area) -> String {
        let mut out = kitty_image(png, &whole, BASE_LAYER);
        out.extend(self.layers.drain(..).filter(|layer| layer.id != BASE_LAYER).map(|layer| kitty_delete(layer.id)));
        self.layers.push(Layer { id: BASE_LAYER, area: whole, hidden: 0 });
        self.next_layer = BASE_LAYER + 1;
        out
    }

    fn move_layers(&mut self, shift: i32, rows: u16) -> String {
        if shift == 0 {
            return String::new();
        }
        let mut out = String::new();
        self.layers.retain_mut(|layer| {
            let kept = layer.moved(shift, i32::from(rows));
            out.push_str(&if kept { kitty_move(layer) } else { kitty_delete(layer.id) });
            kept
        });
        out
    }

    fn kitty_layers(&mut self, parts: &[(Area, String)]) -> String {
        let mut out = String::new();
        for (area, png) in parts {
            out.push_str(&kitty_image(png, area, self.next_layer));
            self.layers.retain(|layer| {
                let keep = !area.contains(&layer.area);
                if !keep {
                    out.push_str(&kitty_delete(layer.id));
                }
                keep
            });
            self.layers.push(Layer { id: self.next_layer, area: *area, hidden: 0 });
            self.next_layer += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: Area = Area { col: 0, row: 0, cols: 80, rows: 23, x: 0, y: 0, width: 640, height: 368 };

    #[test]
    fn a_picture_that_is_not_base64_never_reaches_the_terminal() {
        let surface = Surface { cols: 80, rows: 23, width: 640, height: 368, measured: true };
        for mode in [Mode::Kitty, Mode::Iterm, Mode::Sixel] {
            for picture in ["QUJD\x1b\\\x1b]0;title\x07", "\x07rest", "é", "AAAA\u{9b}2J"] {
                assert!(Canvas::new(mode, true).draw(picture, &surface).is_err(), "{picture:?}");
            }
        }
    }

    #[test]
    fn images_are_chunked_for_kitty_and_inline_for_iterm() {
        let data = "A".repeat(CHUNK + 10);
        let image = kitty_image(&data, &WHOLE, 1);
        assert!(image.starts_with("\x1b[H\x1b_Ga=T,f=100,i=1,p=1,z=1,q=2,C=1,c=80,r=23,m=1;"));
        assert!(image.ends_with(&format!("\x1b_Gm=0;{}\x1b\\", "A".repeat(10))));
        assert_eq!(iterm_image("QUJD", &WHOLE), "\x1b[H\x1b]1337;File=inline=1;width=80;height=23;preserveAspectRatio=0:QUJD\x07");
        let part = Area { col: 4, row: 2, cols: 3, rows: 1, ..WHOLE };
        assert!(iterm_image("QUJD", &part).starts_with("\x1b[3;5H\x1b]1337;File=inline=1;width=3;height=1;"));
    }

    #[cfg(unix)]
    mod synthetic {
        use super::super::*;
        use std::time::{Duration, Instant};

        const CELL: (usize, usize) = (8, 16);
        const SURFACE: Surface = Surface { cols: 160, rows: 50, width: 1280, height: 800, measured: true };
        const LINE: usize = 20;
        const ROUNDS: usize = if cfg!(debug_assertions) { 1 } else { 5 };

        fn fill(frame: &mut Frame, x: usize, y: usize, width: usize, height: usize, color: [u8; 3]) {
            for line in y..y + height {
                let start = (line * frame.width + x) * 3;
                frame.rgb[start..start + width * 3].copy_from_slice(&color.repeat(width));
            }
        }

        fn write_line(frame: &mut Frame, row: usize, mut seed: u32, ink: u8, paper: u8) {
            fill(frame, 0, row * CELL.1, frame.width, CELL.1, [paper; 3]);
            for y in row * CELL.1 + 3..row * CELL.1 + 13 {
                for x in 40..frame.width - 200 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    if x % 8 < 6 && x % 56 < 48 && seed >> 30 == 0 {
                        let shade = if seed & (1 << 20) == 0 { ink } else { ink / 2 + paper / 2 };
                        fill(frame, x, y, 1, 1, [shade; 3]);
                    }
                }
            }
        }

        fn page(ink: u8, paper: u8) -> Frame {
            let (width, height) = (SURFACE.width, SURFACE.height);
            let mut frame = Frame { width, height, rgb: vec![paper; width * height * 3], color_chunks: Vec::new() };
            for row in (4..48).step_by(2) {
                write_line(&mut frame, row, row as u32, ink, paper);
            }
            fill(&mut frame, 0, 0, width, 48, [36, 87, 160]);
            frame
        }

        fn with_caret(frame: &Frame) -> Frame {
            let mut next = frame.clone();
            fill(&mut next, 333, LINE * CELL.1 + 1, 1, 14, [0; 3]);
            next
        }

        fn shot(frame: &Frame) -> String {
            base64::encode(&frame.encode_png(&frame.whole(1, 1)).unwrap())
        }

        fn drawn(mode: Mode, before: &str, after: &str) -> (usize, Duration) {
            let mut best = (0, Duration::MAX);
            for _ in 0..ROUNDS {
                let mut canvas = Canvas::new(mode, true);
                canvas.draw(before, &SURFACE).unwrap().expect("a first frame");
                let started = Instant::now();
                let bytes = canvas.draw(after, &SURFACE).unwrap().map_or(0, |drawing| drawing.out.len());
                best = (bytes, best.1.min(started.elapsed()));
            }
            best
        }

        #[test]
        fn bytes_and_time_follow_the_size_of_the_change() {
            let base = page(20, 250);
            let mut line = base.clone();
            write_line(&mut line, LINE, 999, 20, 250);
            let before = shot(&base);
            let cases = [
                ("unchanged", before.clone()),
                ("caret", shot(&with_caret(&base))),
                ("one line", shot(&line)),
                ("full repaint", shot(&page(230, 20))),
            ];
            for mode in [Mode::Kitty, Mode::Iterm, Mode::Sixel] {
                let results: Vec<(usize, Duration)> = cases.iter().map(|(_, after)| drawn(mode, &before, after)).collect();
                for ((name, after), (bytes, time)) in cases.iter().zip(&results) {
                    println!("{mode:?} {name}: {bytes} bytes in {time:?}, screenshot {} bytes", after.len());
                }
                let [unchanged, caret, line, full] = results[..] else { panic!("four cases") };
                assert_eq!(unchanged.0, 0);
                assert!(caret.0 > 0 && caret.0 < 400, "{mode:?} caret {}", caret.0);
                assert!(line.0 > caret.0 && line.0 * 10 < full.0, "{mode:?} line {} full {}", line.0, full.0);
            }
        }

        #[test]
        fn a_blinking_caret_keeps_one_kitty_layer() {
            let base = page(20, 250);
            let shots = [shot(&base), shot(&with_caret(&base))];
            let mut canvas = Canvas::new(Mode::Kitty, true);
            assert!(canvas.draw(&shots[0], &SURFACE).unwrap().unwrap().out.contains("i=1,p=1,z=1,"));
            assert!(
                canvas
                    .draw(&shots[1], &SURFACE)
                    .unwrap()
                    .unwrap()
                    .out
                    .starts_with("\x1b[21;42H\x1b_Ga=T,f=100,i=2,p=1,z=2,q=2,C=1,c=1,r=1,m=0;")
            );
            let third = canvas.draw(&shots[0], &SURFACE).unwrap().unwrap().out;
            assert!(third.contains("i=3,p=1,z=3,") && third.ends_with("\x1b_Ga=d,d=I,i=2,q=2\x1b\\"));
            assert_eq!(canvas.layers.len(), 2);
            let repaint = canvas.draw(&shot(&page(230, 20)), &SURFACE).unwrap().unwrap().out;
            assert!(repaint.contains("i=1,p=1,z=1,") && repaint.ends_with("\x1b_Ga=d,d=I,i=3,q=2\x1b\\"));
            assert_eq!(canvas.layers.len(), 1);
        }

        fn scrolled_page(rows: usize) -> Frame {
            let mut frame = page(20, 250);
            for row in 0..50 {
                write_line(&mut frame, row, 1 + (row + rows) as u32 * 7, 20, 250);
            }
            frame
        }

        #[test]
        fn a_scroll_moves_what_is_shown_and_sends_only_the_new_rows() {
            let shots = [0, 5, 10, 6].map(|rows| shot(&scrolled_page(rows)));
            let draw = |canvas: &mut Canvas, at: usize| canvas.draw(&shots[at], &SURFACE).unwrap().unwrap();
            for (mode, regions) in
                [(Mode::Kitty, false), (Mode::Iterm, true), (Mode::Sixel, true), (Mode::Iterm, false), (Mode::Sixel, false)]
            {
                let mut canvas = Canvas::new(mode, regions);
                let whole = draw(&mut canvas, 0);
                let down = draw(&mut canvas, 1);
                if mode != Mode::Kitty && !regions {
                    assert_eq!(down.cells, whole.cells);
                    assert!(!down.out.contains("\x1b[1;50r"));
                    continue;
                }
                assert_eq!((whole.cells, down.cells), (160 * 50, 160 * 5));
                assert!(down.out.len() * 5 < whole.out.len(), "{mode:?} {} of {}", down.out.len(), whole.out.len());
                assert!(down.out.starts_with(START_FRAME) && down.out.ends_with(END_FRAME));
                assert!(down.out.contains("\x1b[46;1H"));
                draw(&mut canvas, 2);
                let up = draw(&mut canvas, 3);
                assert_eq!(up.cells, 160 * 4);
                if mode != Mode::Kitty {
                    assert!(down.out.contains("\x1b[1;50r\x1b[5S\x1b[r") && up.out.contains("\x1b[1;50r\x1b[4T\x1b[r"));
                    continue;
                }
                assert!(down.out.contains("\x1b[H\x1b_Ga=p,i=1,p=1,z=1,q=2,C=1,x=0,y=80,w=1280,h=720,c=160,r=45\x1b\\"));
                assert!(up.out.contains("\x1b[5;1H\x1b_Ga=p,i=1,p=1,z=1,q=2,C=1,x=0,y=160,w=1280,h=640,c=160,r=40\x1b\\"));
                assert!(up.out.contains("\x1b[50;1H\x1b_Ga=p,i=3,p=1,z=3,q=2,C=1,x=0,y=0,w=1280,h=16,c=160,r=1\x1b\\"));
            }
        }

        fn part_of(frame: &Frame, area: &Area) -> String {
            base64::encode(&frame.encode_png(area).unwrap())
        }

        #[test]
        fn new_rows_are_drawn_only_when_the_rows_beside_them_match() {
            let pages = [0, 5, 10, 20].map(scrolled_page);
            let mut canvas = Canvas::new(Mode::Kitty, true);
            canvas.draw(&shot(&pages[0]), &SURFACE).unwrap();
            assert_eq!(canvas.new_rows(5, &SURFACE), None);
            canvas.draw(&shot(&pages[1]), &SURFACE).unwrap();
            let area = canvas.new_rows(5, &SURFACE).unwrap();
            assert_eq!((area.row, area.rows), (37, 13));
            assert!(canvas.draw_scroll(&part_of(&pages[3], &area), &area, 5, &SURFACE).is_none());
            assert!(canvas.draw_scroll(&shot(&pages[0]), &area, 5, &SURFACE).is_none());
            let (shift, drawing) = canvas.draw_scroll(&part_of(&pages[2], &area), &area, 5, &SURFACE).unwrap();
            assert_eq!((shift, drawing.cells), (5, 160 * 5));
            assert_eq!(canvas.shown.as_ref(), Some(&pages[2]));
            let above = canvas.new_rows(-5, &SURFACE).unwrap();
            assert_eq!((above.row, above.rows), (0, 13));
            let (shift, _) = canvas.draw_scroll(&part_of(&pages[0], &above), &above, -5, &SURFACE).unwrap();
            assert_eq!((shift, canvas.shown.as_ref()), (-10, Some(&pages[0])));
            assert_eq!(canvas.new_rows(12, &SURFACE), None);
        }

        #[test]
        fn a_whole_capture_corrects_what_a_part_left_out() {
            let base = page(20, 250);
            let caret = with_caret(&base);
            let mut canvas = Canvas::new(Mode::Kitty, true);
            canvas.draw(&shot(&base), &SURFACE).unwrap();
            assert_eq!(canvas.busy_area(&SURFACE), None);
            canvas.draw(&shot(&caret), &SURFACE).unwrap();
            let area = canvas.busy_area(&SURFACE).unwrap();
            assert_eq!((area.col, area.row, area.cols, area.rows), (33, 19, 17, 3));
            assert!(matches!(canvas.draw_part(&part_of(&caret, &area), &area, &SURFACE), Part::Same));
            assert!(matches!(canvas.draw_part("", &area, &SURFACE), Part::Missed));
            assert!(matches!(canvas.draw_part(&part_of(&base, &area), &area, &SURFACE), Part::Drawn(Drawing { cells: 1, .. })));
            assert_eq!(canvas.draw(&shot(&caret), &SURFACE).unwrap().unwrap().cells, 1);
        }

        #[test]
        fn wide_sixel_frames_are_split_and_unmeasured_ones_are_sent_whole() {
            let base = page(20, 250);
            let caret = shot(&with_caret(&base));
            let mut canvas = Canvas::new(Mode::Sixel, true);
            let first = canvas.draw(&shot(&base), &SURFACE).unwrap().unwrap().out;
            assert!(first.starts_with("\x1b[H\x1bP0;1;0q\"1;1;1000;800#"));
            assert!(first.contains("\x1b[1;126H\x1bP0;1;0q\"1;1;280;800#"));
            assert!(canvas.draw(&caret, &SURFACE).unwrap().unwrap().out.starts_with("\x1b[21;42H\x1bP0;1;0q\"1;1;8;16#"));
            let unmeasured = Surface { measured: false, ..SURFACE };
            let mut canvas = Canvas::new(Mode::Sixel, true);
            for png in [&shot(&base), &caret] {
                let out = canvas.draw(png, &unmeasured).unwrap().unwrap().out;
                assert!(out.starts_with("\x1b[H\x1bP0;1;0q\"1;1;1280;800#"));
                assert_eq!(out.matches("\x1bP").count(), 1);
            }
            assert!(canvas.draw("AAAA", &SURFACE).is_err());
        }
    }
}
