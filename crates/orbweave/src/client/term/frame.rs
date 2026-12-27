#[cfg(unix)]
use std::io::Read;

use orbweave_sys::compress::{self, Algorithm};

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const COLOR_CHUNKS: &[&[u8; 4]] = &[b"cHRM", b"cICP", b"gAMA", b"iCCP", b"sRGB"];
const ZLIB_HEADER: [u8; 2] = [0x78, 0x9c];
const TRUECOLOR: u8 = 2;
const ADLER_MODULUS: u32 = 65_521;
const ADLER_BLOCK: usize = 5552;
const MAX_PIXELS: usize = 64_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
    pub color_chunks: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Same,
    Areas(Vec<Area>),
    Full,
}

impl Change {
    pub fn cells(&self, cols: u16, rows: u16) -> usize {
        match self {
            Change::Same => 0,
            Change::Areas(areas) => areas.iter().map(Area::cells).sum(),
            Change::Full => usize::from(cols) * usize::from(rows),
        }
    }
}

impl Area {
    pub fn cells(&self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }

    pub fn contains(&self, other: &Area) -> bool {
        self.col <= other.col
            && self.row <= other.row
            && self.col + self.cols >= other.col + other.cols
            && self.row + self.rows >= other.row + other.rows
    }

    pub fn joined(&self, other: &Area) -> Area {
        let col = self.col.min(other.col);
        let row = self.row.min(other.row);
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Area {
            col,
            row,
            cols: (self.col + self.cols).max(other.col + other.cols) - col,
            rows: (self.row + self.rows).max(other.row + other.rows) - row,
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }

    pub fn split(&self, limit: usize) -> Vec<Area> {
        let cell_width = self.width / usize::from(self.cols);
        let cell_height = self.height / usize::from(self.rows);
        let step_cols = (limit / cell_width.max(1)).clamp(1, usize::from(self.cols));
        let step_rows = (limit / cell_height.max(1)).clamp(1, usize::from(self.rows));
        let mut areas = Vec::new();
        for row in (0..usize::from(self.rows)).step_by(step_rows) {
            for col in (0..usize::from(self.cols)).step_by(step_cols) {
                let cols = step_cols.min(usize::from(self.cols) - col);
                let rows = step_rows.min(usize::from(self.rows) - row);
                areas.push(Area {
                    col: self.col + col as u16,
                    row: self.row + row as u16,
                    cols: cols as u16,
                    rows: rows as u16,
                    x: self.x + col * cell_width,
                    y: self.y + row * cell_height,
                    width: cols * cell_width,
                    height: rows * cell_height,
                });
            }
        }
        areas
    }
}

impl Frame {
    pub fn whole(&self, cols: u16, rows: u16) -> Area {
        Area { col: 0, row: 0, cols, rows, x: 0, y: 0, width: self.width, height: self.height }
    }

    pub fn line(&self, area: &Area, offset: usize) -> &[u8] {
        let start = ((area.y + offset) * self.width + area.x) * 3;
        &self.rgb[start..start + area.width * 3]
    }

    pub fn scaled(&self, area: &Area, width: usize, height: usize) -> Frame {
        let mut rgb = Vec::with_capacity(width * height * 3);
        let columns: Vec<usize> = (0..width).map(|x| x * area.width / width.max(1) * 3).collect();
        for y in 0..height {
            let line = self.line(area, y * area.height / height);
            if width == area.width {
                rgb.extend_from_slice(line);
            } else {
                rgb.extend(columns.iter().flat_map(|&at| [line[at], line[at + 1], line[at + 2]]));
            }
        }
        Frame { width, height, rgb, color_chunks: Vec::new() }
    }

    pub fn paste(&mut self, part: &Frame, area: &Area) {
        for (offset, line) in part.rgb.chunks_exact(area.width * 3).enumerate() {
            let start = ((area.y + offset) * self.width + area.x) * 3;
            self.rgb[start..start + line.len()].copy_from_slice(line);
        }
    }

    pub fn cells(&self, col: u16, row: u16, cols: u16, rows: u16, screen: (u16, u16)) -> Option<Area> {
        let (all_cols, all_rows) = (usize::from(screen.0), usize::from(screen.1));
        if !self.width.is_multiple_of(all_cols) || !self.height.is_multiple_of(all_rows) {
            return None;
        }
        let (width, height) = (self.width / all_cols, self.height / all_rows);
        let [x, y, w, h] = [col, row, cols, rows].map(usize::from);
        Some(Area { col, row, cols, rows, x: x * width, y: y * height, width: w * width, height: h * height })
    }

    pub fn decode_png(bytes: &[u8]) -> Option<Frame> {
        let mut rest = bytes.strip_prefix(SIGNATURE)?;
        let mut header = None;
        let mut data = Vec::new();
        let mut color_chunks = Vec::new();
        while rest.len() >= 12 {
            let length = u32::from_be_bytes(rest[..4].try_into().ok()?) as usize;
            let chunk = rest.get(..length.checked_add(12)?)?;
            let kind: &[u8; 4] = chunk[4..8].try_into().ok()?;
            let body = &chunk[8..8 + length];
            match kind {
                b"IHDR" => header = Some(<[u8; 13]>::try_from(body).ok()?),
                b"IDAT" => data.extend_from_slice(body),
                b"IEND" => break,
                _ if COLOR_CHUNKS.contains(&kind) => color_chunks.extend_from_slice(chunk),
                _ => {}
            }
            rest = &rest[chunk.len()..];
        }
        let header = header?;
        let width = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let height = u32::from_be_bytes(header[4..8].try_into().ok()?) as usize;
        let sample = match header[8] {
            8 => 1,
            16 => 2,
            _ => return None,
        };
        let channels = match header[9] {
            0 => 1,
            2 => 3,
            4 => 2,
            6 => 4,
            _ => return None,
        };
        if header[12] != 0 || width == 0 || height == 0 || width.checked_mul(height)? > MAX_PIXELS {
            return None;
        }
        let (samples, channels, sample) = decode_samples(bytes, &data, (width, height), (channels, sample))?;
        let rgb = match (channels, sample) {
            (3, 1) => samples,
            (4, 1) => flattened(&samples),
            _ => flattened(&eight_bit_rgba(&samples, channels, sample)),
        };
        Some(Frame { width, height, rgb, color_chunks })
    }

    pub fn encodes() -> bool {
        Algorithm::Deflate.is_available()
    }

    pub fn encode_png(&self, area: &Area) -> Option<Vec<u8>> {
        let mut raw = Vec::with_capacity((area.width * 3 + 1) * area.height);
        for offset in 0..area.height {
            raw.push(0);
            raw.extend_from_slice(self.line(area, offset));
        }
        let mut header = Vec::with_capacity(13);
        header.extend_from_slice(&u32::try_from(area.width).ok()?.to_be_bytes());
        header.extend_from_slice(&u32::try_from(area.height).ok()?.to_be_bytes());
        header.extend_from_slice(&[8, TRUECOLOR, 0, 0, 0]);
        let mut png = SIGNATURE.to_vec();
        push_chunk(&mut png, b"IHDR", &header);
        png.extend_from_slice(&self.color_chunks);
        push_chunk(&mut png, b"IDAT", &deflate(&raw)?);
        push_chunk(&mut png, b"IEND", &[]);
        Some(png)
    }

    pub fn scroll_to(&self, next: &Frame, rows: u16) -> Option<i32> {
        let rows = usize::from(rows.max(1));
        if (self.width, self.height) != (next.width, next.height) || !self.height.is_multiple_of(rows) {
            return None;
        }
        let step = self.height / rows;
        let lines = |frame: &Frame| frame.rgb.chunks_exact(frame.width * 3).map(fingerprint).collect::<Vec<u64>>();
        let (old, new) = (lines(self), lines(next));
        let matching = |shift: i32| {
            let distance = shift.unsigned_abs() as usize * step;
            let (from, to) = if shift > 0 { (&old[distance..], &new[..]) } else { (&old[..], &new[distance..]) };
            from.iter().zip(to).filter(|(a, b)| a == b).count()
        };
        let still = matching(0);
        let farthest = rows as i32 - 1;
        (-farthest..=farthest)
            .filter(|&shift| shift != 0)
            .map(|shift| (matching(shift), shift))
            .max()
            .filter(|&(lines, _)| lines > still && lines * 3 > self.height)
            .map(|(_, shift)| shift)
    }

    pub fn scrolled(&self, shift: i32, rows: u16, next: &Frame) -> Frame {
        let distance = shift.unsigned_abs() as usize * (self.height / usize::from(rows.max(1))) * self.width * 3;
        let kept = self.rgb.len() - distance;
        let mut rgb: Vec<u8> = next.rgb.iter().map(|value| !value).collect();
        if shift > 0 {
            rgb[..kept].copy_from_slice(&self.rgb[distance..]);
        } else {
            rgb[distance..].copy_from_slice(&self.rgb[..kept]);
        }
        Frame { rgb, color_chunks: self.color_chunks.clone(), ..*self }
    }

    pub fn change(&self, next: &Frame, cols: u16, rows: u16) -> Change {
        if (self.width, self.height) != (next.width, next.height) || self.color_chunks != next.color_chunks {
            return Change::Full;
        }
        let col_stops = stops(cols, self.width);
        let row_stops = stops(rows, self.height);
        let whole = self.whole(cols, rows);
        let mut areas: Vec<Area> = Vec::new();
        for band in row_stops.windows(2) {
            let ((row, y), (row_end, y_end)) = (band[0], band[1]);
            let mut span: Option<(usize, usize)> = None;
            for offset in y..y_end {
                let (old, new) = (self.line(&whole, offset), next.line(&whole, offset));
                if old == new {
                    continue;
                }
                let first = old.iter().zip(new).position(|(a, b)| a != b).unwrap_or(0) / 3;
                let last = old.iter().zip(new).rposition(|(a, b)| a != b).unwrap_or(0) / 3;
                span = Some(span.map_or((first, last), |(start, end)| (start.min(first), end.max(last))));
            }
            let Some((first, last)) = span else { continue };
            let (col, x) = col_stops[col_stops.partition_point(|&(_, at)| at <= first) - 1];
            let (col_end, x_end) = col_stops[col_stops.partition_point(|&(_, at)| at <= last)];
            let area = Area { col, row, cols: col_end - col, rows: row_end - row, x, y, width: x_end - x, height: y_end - y };
            if let Some(above) = areas.last_mut().filter(|above| above.row + above.rows == row) {
                let joined = above.joined(&area);
                if joined.cells() * 2 <= (above.cells() + area.cells()) * 3 {
                    *above = joined;
                    continue;
                }
            }
            areas.push(area);
        }
        if areas.is_empty() {
            Change::Same
        } else if areas.iter().map(Area::cells).sum::<usize>() * 2 > whole.cells() {
            Change::Full
        } else {
            Change::Areas(areas)
        }
    }
}

fn flattened(rgba: &[u8]) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0;
    let mut rgb = vec![0; pixels.len() * 3];
    for (&[r, g, b, alpha], out) in pixels.iter().zip(rgb.as_chunks_mut::<3>().0) {
        let over_white = |c: u8| ((u32::from(c) * u32::from(alpha) + 255 * (255 - u32::from(alpha)) + 127) / 255) as u8;
        *out = if alpha == 255 { [r, g, b] } else { [r, g, b].map(over_white) };
    }
    rgb
}

fn eight_bit_rgba(samples: &[u8], channels: usize, sample: usize) -> Vec<u8> {
    let pixel = channels * sample;
    let rgba = samples.chunks_exact(pixel).flat_map(|value| {
        let [r, g, b] = if channels < 3 { [value[0]; 3] } else { [value[0], value[sample], value[2 * sample]] };
        [r, g, b, if channels.is_multiple_of(2) { value[pixel - sample] } else { 255 }]
    });
    rgba.collect()
}

fn fingerprint(line: &[u8]) -> u64 {
    let (words, rest) = line.as_chunks::<8>();
    let tail = rest.iter().fold(0, |tail, &byte| tail << 8 | u64::from(byte));
    words.iter().map(|word| u64::from_le_bytes(*word)).chain([tail]).fold(0, |hash: u64, word| {
        let mixed = (hash ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        mixed ^ mixed >> 32
    })
}

fn stops(cells: u16, pixels: usize) -> Vec<(u16, usize)> {
    let total = usize::from(cells.max(1));
    (0..=cells.max(1))
        .map(|cell| (cell, usize::from(cell) * pixels))
        .filter(|(_, at)| at % total == 0)
        .map(|(cell, at)| (cell, at / total))
        .collect()
}

type Samples = (Vec<u8>, usize, usize);

#[cfg(windows)]
fn decode_samples(png: &[u8], _data: &[u8], size: (usize, usize), _format: (usize, usize)) -> Option<Samples> {
    let rgba = super::imaging::decode_rgba(png, size.0, size.1).ok()?;
    Some((rgba, super::imaging::CHANNELS, 1))
}

#[cfg(unix)]
fn decode_samples(_png: &[u8], data: &[u8], size: (usize, usize), format: (usize, usize)) -> Option<Samples> {
    let (width, height) = size;
    let (channels, sample) = format;
    let pixel = channels * sample;
    let stride = width * pixel;
    let mut raw = inflate(data, (stride + 1) * height)?;
    let mut samples = vec![0; stride * height];
    let mut above = vec![0; stride];
    for (line, out) in raw.chunks_exact_mut(stride + 1).zip(samples.chunks_exact_mut(stride)) {
        let (filter, line) = line.split_first_mut()?;
        match pixel {
            3 => unfilter::<3>(*filter, line, &above),
            4 => unfilter::<4>(*filter, line, &above),
            6 => unfilter::<6>(*filter, line, &above),
            8 => unfilter::<8>(*filter, line, &above),
            1 => unfilter::<1>(*filter, line, &above),
            2 => unfilter::<2>(*filter, line, &above),
            _ => None,
        }?;
        above.copy_from_slice(line);
        out.copy_from_slice(line);
    }
    Some((samples, channels, sample))
}

#[cfg(unix)]
fn unfilter<const PIXEL: usize>(filter: u8, line: &mut [u8], above: &[u8]) -> Option<()> {
    match filter {
        0 => {}
        1 => predicted::<PIXEL>(line, above, |left, _, _| left),
        2 => line.iter_mut().zip(above).for_each(|(value, up)| *value = value.wrapping_add(*up)),
        3 => predicted::<PIXEL>(line, above, |left, up, _| ((u16::from(left) + u16::from(up)) / 2) as u8),
        4 => predicted::<PIXEL>(line, above, paeth),
        _ => return None,
    }
    Some(())
}

#[cfg(unix)]
fn predicted<const PIXEL: usize>(line: &mut [u8], above: &[u8], guess: impl Fn(u8, u8, u8) -> u8) {
    let (mut left, mut corner) = ([0; PIXEL], [0; PIXEL]);
    for (value, up) in line.as_chunks_mut::<PIXEL>().0.iter_mut().zip(above.as_chunks::<PIXEL>().0) {
        for at in 0..PIXEL {
            value[at] = value[at].wrapping_add(guess(left[at], up[at], corner[at]));
        }
        (left, corner) = (*value, *up);
    }
}

#[cfg(unix)]
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i32::from(left), i32::from(up), i32::from(corner));
    let (to_left, to_up, to_corner) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
    if to_left <= to_up && to_left <= to_corner {
        left
    } else if to_up <= to_corner {
        up
    } else {
        corner
    }
}

#[cfg(unix)]
fn inflate(zlib: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut packed = compress::header(Algorithm::Deflate).to_vec();
    packed.extend_from_slice(zlib.get(2..zlib.len().checked_sub(4)?)?);
    let mut raw = Vec::new();
    compress::Decoder::new(packed.as_slice()).ok()?.take(size as u64 + 1).read_to_end(&mut raw).ok()?;
    (raw.len() == size).then_some(raw)
}

fn deflate(raw: &[u8]) -> Option<Vec<u8>> {
    if !Frame::encodes() {
        return None;
    }
    let packed = compress::compress(raw).ok()?;
    let mut zlib = ZLIB_HEADER.to_vec();
    zlib.extend_from_slice(&packed[compress::HEADER_LEN..]);
    zlib.extend_from_slice(&adler32(raw).to_be_bytes());
    Some(zlib)
}

fn push_chunk(png: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    png.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(body);
    let sum = crc32(&png[start..]);
    png.extend_from_slice(&sum.to_be_bytes());
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 { 0xedb8_8320 ^ (value >> 1) } else { value >> 1 };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
};

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| CRC_TABLE[usize::from(sum as u8 ^ byte)] ^ (sum >> 8))
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut low, mut high) = (1u32, 0u32);
    for block in bytes.chunks(ADLER_BLOCK) {
        for byte in block {
            low += u32::from(*byte);
            high += low;
        }
        low %= ADLER_MODULUS;
        high %= ADLER_MODULUS;
    }
    high << 16 | low
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(width: usize, height: usize) -> Frame {
        Frame { width, height, rgb: vec![255; width * height * 3], color_chunks: Vec::new() }
    }

    fn painted(frame: &Frame, x: usize, y: usize, width: usize, height: usize) -> Frame {
        let mut next = frame.clone();
        for line in y..y + height {
            let start = (line * frame.width + x) * 3;
            next.rgb[start..start + width * 3].fill(0);
        }
        next
    }

    #[cfg(unix)]
    #[test]
    fn a_picture_unpacks_no_more_than_its_size() {
        let Some(packed) = deflate(&vec![0; 32 << 20]) else { return };
        assert_eq!(inflate(&packed, 1000).map(|raw| raw.len()), None);
        assert_eq!(inflate(&packed, 32 << 20).map(|raw| raw.len()), Some(32 << 20));
    }

    #[test]
    fn damaged_pictures_are_refused_without_a_crash() {
        let frame = painted(&blank(24, 20), 3, 4, 9, 5);
        let Some(png) = frame.encode_png(&frame.whole(3, 2)) else { return };
        let words: [&[u8]; 10] =
            [b"IHDR", b"IDAT", b"IEND", b"iCCP", b"\xff\xff\xff\xff", b"\0\0\0\0", b"\0\0\0\x0d", b"\x08\x06", b"\x10\x02", SIGNATURE];
        let mut rng = crate::mutate::Rng::new(62);
        for _ in 0..crate::mutate::rounds(5000) {
            if let Some(read) = Frame::decode_png(&crate::mutate::mutate(&mut rng, &png, &words)) {
                assert_eq!(read.rgb.len(), read.width * read.height * 3);
                let _ = (read.change(&frame, 3, 2), read.scroll_to(&frame, 2), read.scaled(&read.whole(3, 2), 5, 4));
            }
        }
    }

    #[test]
    fn checksums_match_their_published_check_values() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn an_unchanged_frame_has_no_damage() {
        let frame = blank(80, 100);
        assert_eq!(frame.change(&frame.clone(), 10, 5), Change::Same);
    }

    #[test]
    fn damage_covers_only_the_cells_that_changed() {
        let frame = blank(80, 100);
        let caret = painted(&frame, 17, 25, 1, 10);
        assert_eq!(
            frame.change(&caret, 10, 5),
            Change::Areas(vec![Area { col: 2, row: 1, cols: 1, rows: 1, x: 16, y: 20, width: 8, height: 20 }])
        );
        let edge = painted(&frame, 79, 99, 1, 1);
        assert_eq!(
            frame.change(&edge, 10, 5),
            Change::Areas(vec![Area { col: 9, row: 4, cols: 1, rows: 1, x: 72, y: 80, width: 8, height: 20 }])
        );
    }

    #[test]
    fn neighbouring_rows_join_and_distant_ones_stay_apart() {
        let frame = blank(80, 100);
        let block = painted(&frame, 8, 20, 16, 40);
        assert_eq!(
            frame.change(&block, 10, 5),
            Change::Areas(vec![Area { col: 1, row: 1, cols: 2, rows: 2, x: 8, y: 20, width: 16, height: 40 }])
        );
        let apart = painted(&painted(&frame, 0, 0, 8, 20), 72, 20, 8, 20);
        let Change::Areas(areas) = frame.change(&apart, 10, 5) else { panic!("two areas") };
        assert_eq!(areas.iter().map(|area| (area.col, area.row, area.cols)).collect::<Vec<_>>(), vec![(0, 0, 1), (9, 1, 1)]);
    }

    #[test]
    fn a_scroll_by_whole_rows_is_found_and_leaves_only_the_new_rows() {
        let mut frame = blank(8, 100);
        for (line, pixels) in frame.rgb.as_chunks_mut::<24>().0.iter_mut().enumerate() {
            pixels.fill((line * 2) as u8);
        }
        let mut next = blank(8, 100);
        next.rgb[..60 * 24].copy_from_slice(&frame.rgb[40 * 24..]);
        next.rgb[60 * 24..].fill(201);
        assert_eq!(frame.scroll_to(&next, 5), Some(2));
        let below = Area { col: 0, row: 3, cols: 2, rows: 2, x: 0, y: 60, width: 8, height: 40 };
        assert_eq!(frame.scrolled(2, 5, &next).change(&next, 2, 5), Change::Areas(vec![below]));
        assert_eq!(next.scroll_to(&frame, 5), Some(-2));
        let above = Area { row: 0, y: 0, ..below };
        assert_eq!(next.scrolled(-2, 5, &frame).change(&frame, 2, 5), Change::Areas(vec![above]));
        assert_eq!(frame.scroll_to(&frame.clone(), 5), None);
        assert_eq!(frame.scroll_to(&next, 7), None);
        assert_eq!(blank(8, 100).scroll_to(&painted(&blank(8, 100), 0, 0, 8, 100), 5), None);
    }

    #[test]
    fn large_changes_and_resizes_repaint_everything() {
        let frame = blank(80, 100);
        assert_eq!(frame.change(&painted(&frame, 0, 0, 80, 60), 10, 5), Change::Full);
        assert!(matches!(frame.change(&painted(&frame, 0, 0, 80, 40), 10, 5), Change::Areas(_)));
        assert_eq!(frame.change(&blank(80, 120), 10, 5), Change::Full);
    }

    #[test]
    fn areas_grow_to_cell_edges_that_fall_on_whole_pixels() {
        assert_eq!(stops(4, 10), vec![(0, 0), (2, 5), (4, 10)]);
        let frame = blank(10, 10);
        let Change::Areas(areas) = frame.change(&painted(&frame, 1, 1, 1, 1), 4, 10) else { panic!("one area") };
        assert_eq!((areas[0].cols, areas[0].width), (2, 5));
    }

    #[test]
    fn areas_split_on_cell_edges_below_a_size_limit() {
        let area = Area { col: 1, row: 2, cols: 5, rows: 1, x: 10, y: 40, width: 50, height: 20 };
        let split = area.split(25);
        assert_eq!(
            split.iter().map(|part| (part.col, part.cols, part.x, part.width)).collect::<Vec<_>>(),
            vec![(1, 2, 10, 20), (3, 2, 30, 20), (5, 1, 50, 10)]
        );
        assert_eq!(area.split(1000), vec![area]);
    }

    #[test]
    fn scaling_repeats_the_nearest_pixel() {
        let frame = Frame { width: 2, height: 1, rgb: vec![1, 1, 1, 2, 2, 2], color_chunks: Vec::new() };
        assert_eq!(frame.scaled(&frame.whole(1, 1), 4, 2).rgb, [[1; 6], [2; 6], [1; 6], [2; 6]].concat());
        let right = Area { x: 1, width: 1, ..frame.whole(1, 1) };
        assert_eq!(frame.scaled(&right, 2, 1).rgb, [2; 6]);
    }

    #[test]
    fn a_part_is_pasted_on_whole_cells() {
        let mut frame = blank(80, 100);
        let area = frame.cells(2, 1, 3, 2, (10, 5)).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (16, 20, 24, 40));
        let before = frame.clone();
        frame.paste(&Frame { rgb: vec![0; 24 * 40 * 3], ..blank(24, 40) }, &area);
        assert_eq!(before.change(&frame, 10, 5), Change::Areas(vec![area]));
        assert_eq!(frame.cells(0, 0, 1, 1, (9, 5)), None);
    }

    #[cfg(unix)]
    #[test]
    fn png_areas_round_trip_with_their_color_chunks() {
        let mut frame = blank(6, 4);
        for (index, value) in frame.rgb.iter_mut().enumerate() {
            *value = (index * 7) as u8;
        }
        push_chunk(&mut frame.color_chunks, b"sRGB", &[0]);
        assert_eq!(Frame::decode_png(&frame.encode_png(&frame.whole(1, 1)).unwrap()).unwrap(), frame);
        let area = Area { col: 0, row: 0, cols: 1, rows: 1, x: 2, y: 1, width: 3, height: 2 };
        let part = Frame::decode_png(&frame.encode_png(&area).unwrap()).unwrap();
        assert_eq!((part.width, part.height), (3, 2));
        assert_eq!(part.line(&part.whole(1, 1), 1), frame.line(&area, 1));
        assert_eq!(Frame::decode_png(b"not a png"), None);
        let png = frame.encode_png(&area).unwrap();
        assert_eq!(Frame::decode_png(&png[..png.len() - 20]), None);
    }

    fn stored(raw: &[u8]) -> Vec<u8> {
        let length = u16::try_from(raw.len()).unwrap();
        let mut zlib = vec![0x78, 0x01, 1];
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(raw);
        zlib.extend_from_slice(&adler32(raw).to_be_bytes());
        zlib
    }

    #[test]
    fn every_png_filter_and_transparency_is_decoded() {
        let raw = [
            [1, 10, 20, 30, 255, 1, 1, 1, 0],
            [2, 1, 1, 1, 0, 1, 1, 1, 0],
            [3, 5, 5, 5, 128, 5, 5, 5, 0],
            [4, 1, 1, 1, 0, 1, 1, 1, 0],
            [0, 0, 0, 0, 0, 9, 9, 9, 128],
        ]
        .concat();
        let mut png = SIGNATURE.to_vec();
        push_chunk(&mut png, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 5, 8, 6, 0, 0, 0]);
        push_chunk(&mut png, b"IDAT", &stored(&raw));
        push_chunk(&mut png, b"IEND", &[]);
        let frame = Frame::decode_png(&png).unwrap();
        let pixels: Vec<&[u8]> = frame.rgb.chunks(3).collect();
        assert_eq!(pixels[..4], [[10, 20, 30], [11, 21, 31], [11, 21, 31], [12, 22, 32]]);
        assert_eq!(pixels[4..], [[10, 15, 20], [16, 23, 31], [11, 16, 21], [17, 24, 32], [255, 255, 255], [132, 132, 132]]);
    }
}
