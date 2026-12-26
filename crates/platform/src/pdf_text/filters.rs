use super::budget::Budget;
use super::inflate::inflate;
use super::lzw::lzw;

const MAX_STAGES: usize = 8;
const MAX_ROW: usize = 1 << 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Flate,
    Lzw,
    Ascii85,
    AsciiHex,
    RunLength,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stage {
    pub(super) kind: Kind,
    pub(super) predictor: usize,
    pub(super) colors: usize,
    pub(super) bits: usize,
    pub(super) columns: usize,
    pub(super) early: bool,
}

impl Stage {
    pub(super) fn new(kind: Kind) -> Self {
        Self { kind, predictor: 1, colors: 1, bits: 8, columns: 1, early: true }
    }

    fn row(&self) -> Option<(usize, usize)> {
        if !(1..=32).contains(&self.colors) || ![1, 2, 4, 8, 16].contains(&self.bits) || self.columns == 0 {
            return None;
        }
        let pixel = self.colors * self.bits;
        let row = self.columns.checked_mul(pixel)?.div_ceil(8);
        (row <= MAX_ROW).then_some((row, pixel.div_ceil(8)))
    }
}

pub(super) fn kind_of(name: &[u8]) -> Option<Kind> {
    Some(match name {
        b"FlateDecode" | b"Fl" => Kind::Flate,
        b"LZWDecode" | b"LZW" => Kind::Lzw,
        b"ASCII85Decode" | b"A85" => Kind::Ascii85,
        b"ASCIIHexDecode" | b"AHx" => Kind::AsciiHex,
        b"RunLengthDecode" | b"RL" => Kind::RunLength,
        b"Crypt" => Kind::Plain,
        _ => return None,
    })
}

pub(super) fn decode(data: &[u8], stages: &[Stage], budget: &Budget) -> Option<Vec<u8>> {
    if stages.len() > MAX_STAGES {
        return None;
    }
    let mut current: Option<Vec<u8>> = None;
    for stage in stages {
        let next = apply(current.as_deref().unwrap_or(data), stage, budget)?;
        budget.decoded(next.len());
        current = Some(next);
    }
    match current {
        Some(out) => Some(out),
        None if data.len() <= budget.stream_limit() => {
            budget.decoded(data.len());
            Some(data.to_vec())
        }
        None => {
            budget.exhaust();
            None
        }
    }
}

fn apply(data: &[u8], stage: &Stage, budget: &Budget) -> Option<Vec<u8>> {
    let limit = budget.stream_limit();
    if data.len() > limit {
        budget.exhaust();
        return None;
    }
    let out = match stage.kind {
        Kind::Flate => predicted(inflate(data, limit, budget)?, stage)?,
        Kind::Lzw => predicted(lzw(data, stage.early, limit, budget)?, stage)?,
        Kind::Ascii85 => ascii85(data),
        Kind::AsciiHex => ascii_hex(data),
        Kind::RunLength => run_length(data, limit),
        Kind::Plain => data.to_vec(),
    };
    if out.len() > limit || !budget.spend(data.len()) {
        budget.exhaust();
        return None;
    }
    Some(out)
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let digits = data.iter().take_while(|byte| **byte != b'>').filter_map(|byte| (*byte as char).to_digit(16));
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high = None;
    for digit in digits {
        match high.take() {
            None => high = Some(digit as u8),
            Some(first) => out.push(first << 4 | digit as u8),
        }
    }
    out.extend(high.map(|first| first << 4));
    out
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let data = data.strip_prefix(b"<~").unwrap_or(data);
    let mut out = Vec::with_capacity(data.len() / 5 * 4);
    let (mut group, mut count) = (0u32, 0usize);
    for byte in data {
        match byte {
            b'~' => break,
            b'z' if count == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group = group.wrapping_mul(85).wrapping_add(u32::from(byte - b'!'));
                count += 1;
                if count == 5 {
                    out.extend(group.to_be_bytes());
                    (group, count) = (0, 0);
                }
            }
            _ => {}
        }
    }
    if count > 1 {
        let filled = (count..5).fold(group, |group, _| group.wrapping_mul(85).wrapping_add(84));
        out.extend(&filled.to_be_bytes()[..count - 1]);
    }
    out
}

fn run_length(data: &[u8], limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = data;
    while let Some((length, tail)) = rest.split_first()
        && out.len() <= limit
    {
        match length {
            0..128 => {
                let taken = (usize::from(*length) + 1).min(tail.len());
                out.extend_from_slice(&tail[..taken]);
                rest = &tail[taken..];
            }
            128 => break,
            _ => {
                let Some((value, tail)) = tail.split_first() else { break };
                out.resize(out.len() + 257 - usize::from(*length), *value);
                rest = tail;
            }
        }
    }
    out
}

fn predicted(data: Vec<u8>, stage: &Stage) -> Option<Vec<u8>> {
    match stage.predictor {
        2 => {
            let (row, _) = stage.row()?;
            Some(tiff(data, row, stage))
        }
        10.. => {
            let (row, pixel) = stage.row()?;
            Some(png(&data, row, pixel))
        }
        _ => Some(data),
    }
}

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

fn png(data: &[u8], row: usize, pixel: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    for line in data.chunks(row + 1) {
        let Some((filter, line)) = line.split_first() else { break };
        let start = out.len();
        out.extend_from_slice(line);
        let (before, current) = out.split_at_mut(start);
        let above = &before[start.saturating_sub(row)..];
        let up = |at: usize| above.get(at).copied().unwrap_or(0);
        for at in 0..current.len() {
            let left = if at >= pixel { current[at - pixel] } else { 0 };
            let guess = match filter {
                1 => left,
                2 => up(at),
                3 => ((u16::from(left) + u16::from(up(at))) / 2) as u8,
                4 => paeth(left, up(at), if at >= pixel { up(at - pixel) } else { 0 }),
                _ => 0,
            };
            current[at] = current[at].wrapping_add(guess);
        }
    }
    out
}

fn tiff(mut data: Vec<u8>, row: usize, stage: &Stage) -> Vec<u8> {
    let colors = stage.colors;
    for line in data.chunks_mut(row) {
        match stage.bits {
            8 => {
                for at in colors..line.len() {
                    line[at] = line[at].wrapping_add(line[at - colors]);
                }
            }
            16 => {
                for at in (colors * 2..line.len().saturating_sub(1)).step_by(2) {
                    let left = u16::from_be_bytes([line[at - colors * 2], line[at - colors * 2 + 1]]);
                    let sum = u16::from_be_bytes([line[at], line[at + 1]]).wrapping_add(left);
                    line[at..at + 2].copy_from_slice(&sum.to_be_bytes());
                }
            }
            bits => {
                let mask = (1u8 << bits) - 1;
                let shift = |sample: usize| 8 - bits - sample * bits % 8;
                for sample in colors..line.len() * 8 / bits {
                    let left = line[(sample - colors) * bits / 8] >> shift(sample - colors);
                    let at = sample * bits / 8;
                    let sum = (line[at] >> shift(sample)).wrapping_add(left) & mask;
                    line[at] = line[at] & !(mask << shift(sample)) | sum << shift(sample);
                }
            }
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::{lzw_encode, random, zlib_fixed};
    use super::*;

    fn run(data: &[u8], stages: &[Stage]) -> Option<Vec<u8>> {
        decode(data, stages, &Budget::new(Duration::from_secs(60)))
    }

    fn one(data: &[u8], kind: Kind) -> Vec<u8> {
        run(data, &[Stage::new(kind)]).expect("decoded data")
    }

    #[test]
    fn names_and_their_short_forms_are_known() {
        assert_eq!(kind_of(b"FlateDecode"), kind_of(b"Fl"));
        assert_eq!(kind_of(b"LZW"), Some(Kind::Lzw));
        assert_eq!(kind_of(b"DCTDecode"), None);
    }

    #[test]
    fn ascii_filters_skip_spaces_and_accept_short_ends() {
        assert_eq!(one(b"48 65 6C\n6c 6F 7>zz", Kind::AsciiHex), b"Hellop");
        assert_eq!(one(b"<~87cUR\nD]i,\"Ebo7~>", Kind::Ascii85), b"Hello World"[..].to_vec());
        assert_eq!(one(b"z!!~>", Kind::Ascii85), [0, 0, 0, 0, 0]);
        assert_eq!(one(b"uuuuuuuuu", Kind::Ascii85).len(), 7);
    }

    #[test]
    fn run_lengths_are_expanded() {
        assert_eq!(one(&[2, b'a', b'b', b'c', 254, b'x', 128, 9], Kind::RunLength), b"abcxxx");
        assert_eq!(one(&[5, b'a'], Kind::RunLength), b"a");
        assert_eq!(one(&[200], Kind::RunLength), b"");
    }

    #[test]
    fn chains_run_in_order() {
        let packed = zlib_fixed(&lzw_encode(b"chained text", true));
        let hex: String = packed.iter().map(|byte| format!("{byte:02x}")).collect();
        let stages = [Stage::new(Kind::AsciiHex), Stage::new(Kind::Flate), Stage::new(Kind::Lzw)];
        assert_eq!(run(hex.as_bytes(), &stages).as_deref(), Some(&b"chained text"[..]));
        assert_eq!(run(b"", &[Stage::new(Kind::Plain); 9]), None);
        assert_eq!(run(b"plain", &[]).as_deref(), Some(&b"plain"[..]));
    }

    #[test]
    fn png_predictors_are_undone() {
        let plain =
            [[10u8, 20, 30, 40, 50, 60], [11, 22, 33, 44, 55, 66], [1, 2, 3, 4, 5, 6], [9, 8, 7, 6, 5, 4], [200, 1, 200, 1, 200, 1]];
        let pixel = 2;
        let mut coded = Vec::new();
        for (index, row) in plain.iter().enumerate() {
            coded.push(index as u8);
            for at in 0..row.len() {
                let left = if at >= pixel { row[at - pixel] } else { 0 };
                let up = if index > 0 { plain[index - 1][at] } else { 0 };
                let corner = if index > 0 && at >= pixel { plain[index - 1][at - pixel] } else { 0 };
                let guess = [0, left, up, ((u16::from(left) + u16::from(up)) / 2) as u8, paeth(left, up, corner)][index];
                coded.push(row[at].wrapping_sub(guess));
            }
        }
        let stage = Stage { predictor: 15, colors: 2, columns: 3, ..Stage::new(Kind::Flate) };
        assert_eq!(run(&zlib_fixed(&coded), &[stage]), Some(plain.concat()));
    }

    #[test]
    fn tiff_predictors_are_undone() {
        let stage = |colors, bits, columns| Stage { predictor: 2, colors, bits, columns, ..Stage::new(Kind::Flate) };
        assert_eq!(run(&zlib_fixed(&[1, 2, 3, 4, 5, 6]), &[stage(1, 8, 3)]), Some(vec![1, 3, 6, 4, 9, 15]));
        assert_eq!(run(&zlib_fixed(&[1, 2, 3, 4]), &[stage(2, 8, 2)]), Some(vec![1, 2, 4, 6]));
        assert_eq!(run(&zlib_fixed(&[0, 255, 0, 1]), &[stage(1, 16, 2)]), Some(vec![0, 255, 1, 0]));
        assert_eq!(run(&zlib_fixed(&[0b1111_0000]), &[stage(1, 1, 8)]), Some(vec![0b1010_0000]));
        assert_eq!(run(&zlib_fixed(&[0x12, 0xf0]), &[stage(1, 4, 4)]), Some(vec![0x13, 0x22]));
    }

    #[test]
    fn impossible_predictor_sizes_are_refused() {
        for (colors, bits, columns) in [(0, 8, 1), (1, 7, 1), (1, 8, 0), (32, 16, usize::MAX), (33, 8, 1)] {
            let stage = Stage { predictor: 12, colors, bits, columns, ..Stage::new(Kind::Flate) };
            assert_eq!(run(&zlib_fixed(b"abc"), &[stage]), None);
        }
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut next = random(4);
        let kinds = [Kind::Ascii85, Kind::AsciiHex, Kind::RunLength, Kind::Lzw, Kind::Flate, Kind::Plain];
        for _ in 0..3000 {
            let data: Vec<u8> = (0..next() % 200).map(|_| next() as u8).collect();
            let stages: Vec<Stage> = (0..1 + next() % 3)
                .map(|_| Stage {
                    predictor: next() as usize % 16,
                    colors: next() as usize % 5,
                    bits: [1, 2, 4, 8, 16][next() as usize % 5],
                    columns: next() as usize % 9,
                    early: next().is_multiple_of(2),
                    ..Stage::new(kinds[next() as usize % 6])
                })
                .collect();
            let _ = run(&data, &stages);
        }
    }
}
