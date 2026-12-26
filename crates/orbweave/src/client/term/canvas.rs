use orbweave_sys::base64;

use super::Mode;
use super::frame::{Area, Change, Frame};
use super::sixel;

const CHUNK: usize = 4096;
const BASE_LAYER: u32 = 1;
const MAX_LAYERS: usize = 64;
const SIXEL_LIMIT: usize = 1000;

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

pub struct Canvas {
    mode: Mode,
    digest: Option<[u8; 32]>,
    shown: Option<Frame>,
    layers: Vec<(Area, u32)>,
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

fn iterm_image(png: &str, area: &Area) -> String {
    let (cols, rows) = (area.cols, area.rows);
    format!("{}\x1b]1337;File=inline=1;width={cols};height={rows};preserveAspectRatio=0:{png}\x07", cursor(area))
}

fn sixel_images(frame: &Frame, areas: &[Area]) -> String {
    areas.iter().flat_map(|area| area.split(SIXEL_LIMIT)).map(|area| cursor(&area) + &sixel::encode(frame, &area)).collect()
}

impl Canvas {
    pub fn new(mode: Mode) -> Canvas {
        Canvas { mode, digest: None, shown: None, layers: Vec::new(), next_layer: BASE_LAYER + 1 }
    }

    pub fn draw(&mut self, png: &str, surface: &Surface) -> Result<Option<Drawing>, String> {
        let digest = orbweave_sys::sha256(png.as_bytes());
        if self.digest == Some(digest) {
            return Ok(None);
        }
        self.digest = Some(digest);
        let frame = base64::decode(png).ok().and_then(|bytes| Frame::decode_png(&bytes));
        if self.mode == Mode::Sixel {
            let frame = frame.ok_or("the screenshot is not a readable PNG")?.scaled(surface.width, surface.height);
            return Ok(self.draw_sixel(frame, surface));
        }
        let change = match (&self.shown, &frame) {
            (Some(shown), Some(next)) => shown.change(next, surface.cols, surface.rows),
            _ => Change::Full,
        };
        let parts = match (&change, &frame) {
            (Change::Same, _) => return Ok(None),
            (Change::Areas(areas), Some(next)) => {
                areas.iter().map(|area| Some((*area, base64::encode(&next.encode_png(area)?)))).collect::<Option<Vec<_>>>()
            }
            _ => None,
        };
        self.shown = frame;
        let cells = change.cells(surface.cols, surface.rows);
        let parts = parts.filter(|parts| parts.iter().map(|(_, part)| part.len()).sum::<usize>() < png.len());
        let whole = Area { col: 0, row: 0, cols: surface.cols, rows: surface.rows, x: 0, y: 0, width: 0, height: 0 };
        let out = match (self.mode, parts) {
            (Mode::Kitty, Some(parts)) if self.layers.len() + parts.len() <= MAX_LAYERS => self.kitty_layers(&parts),
            (Mode::Kitty, _) => self.kitty_base(png, &whole),
            (_, Some(parts)) => parts.iter().map(|(area, part)| iterm_image(part, area)).collect(),
            (_, None) => iterm_image(png, &whole),
        };
        Ok(Some(Drawing { out, cells }))
    }

    fn draw_sixel(&mut self, frame: Frame, surface: &Surface) -> Option<Drawing> {
        let whole = frame.whole(surface.cols, surface.rows);
        let change = self.shown.as_ref().map_or(Change::Full, |shown| shown.change(&frame, surface.cols, surface.rows));
        let cells = change.cells(surface.cols, surface.rows);
        let out = match change {
            Change::Same => None,
            _ if !surface.measured => Some(cursor(&whole) + &sixel::encode(&frame, &whole)),
            Change::Areas(areas) => Some(sixel_images(&frame, &areas)),
            Change::Full => Some(sixel_images(&frame, &[whole])),
        };
        self.shown = Some(frame);
        out.map(|out| Drawing { out, cells })
    }

    fn kitty_base(&mut self, png: &str, whole: &Area) -> String {
        let mut out = kitty_image(png, whole, BASE_LAYER);
        out.extend(self.layers.drain(..).map(|(_, layer)| kitty_delete(layer)));
        self.next_layer = BASE_LAYER + 1;
        out
    }

    fn kitty_layers(&mut self, parts: &[(Area, String)]) -> String {
        let mut out = String::new();
        for (area, png) in parts {
            out.push_str(&kitty_image(png, area, self.next_layer));
            self.layers.retain(|(covered, layer)| {
                let keep = !area.contains(covered);
                if !keep {
                    out.push_str(&kitty_delete(*layer));
                }
                keep
            });
            self.layers.push((*area, self.next_layer));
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
                let mut canvas = Canvas::new(mode);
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
            let mut canvas = Canvas::new(Mode::Kitty);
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
            assert_eq!(canvas.layers.len(), 1);
            let repaint = canvas.draw(&shot(&page(230, 20)), &SURFACE).unwrap().unwrap().out;
            assert!(repaint.contains("i=1,p=1,z=1,") && repaint.ends_with("\x1b_Ga=d,d=I,i=3,q=2\x1b\\"));
            assert!(canvas.layers.is_empty());
        }

        #[test]
        fn wide_sixel_frames_are_split_and_unmeasured_ones_are_sent_whole() {
            let base = page(20, 250);
            let caret = shot(&with_caret(&base));
            let mut canvas = Canvas::new(Mode::Sixel);
            let first = canvas.draw(&shot(&base), &SURFACE).unwrap().unwrap().out;
            assert!(first.starts_with("\x1b[H\x1bP0;1;0q\"1;1;1000;800#"));
            assert!(first.contains("\x1b[1;126H\x1bP0;1;0q\"1;1;280;800#"));
            assert!(canvas.draw(&caret, &SURFACE).unwrap().unwrap().out.starts_with("\x1b[21;42H\x1bP0;1;0q\"1;1;8;16#"));
            let unmeasured = Surface { measured: false, ..SURFACE };
            let mut canvas = Canvas::new(Mode::Sixel);
            for png in [&shot(&base), &caret] {
                let out = canvas.draw(png, &unmeasured).unwrap().unwrap().out;
                assert!(out.starts_with("\x1b[H\x1bP0;1;0q\"1;1;1280;800#"));
                assert_eq!(out.matches("\x1bP").count(), 1);
            }
            assert!(canvas.draw("AAAA", &SURFACE).is_err());
        }
    }
}
