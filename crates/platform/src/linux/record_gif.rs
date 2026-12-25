use std::collections::BinaryHeap;
use std::io::{self, Write};

const COLORS: usize = 256;
const CHANNEL_BITS: u32 = 6;
const CLEAR: u16 = 256;
const END: u16 = 257;
const FIRST_FREE: u16 = 258;
const MAX_CODES: u16 = 4096;
const LAST_FRAME_MS: u64 = 100;
const MIN_DELAY: u64 = 2;

pub(crate) struct Gif<W: Write> {
    out: W,
    width: u16,
    height: u16,
    waiting: Option<(u64, Vec<u8>)>,
}

impl<W: Write> Gif<W> {
    pub(crate) fn new(mut out: W, width: u16, height: u16) -> io::Result<Self> {
        out.write_all(b"GIF89a")?;
        out.write_all(&width.to_le_bytes())?;
        out.write_all(&height.to_le_bytes())?;
        out.write_all(&[0x70, 0, 0])?;
        out.write_all(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00")?;
        Ok(Self { out, width, height, waiting: None })
    }

    pub(crate) fn push(&mut self, pixels: &[u32], pts_ms: u64) -> io::Result<()> {
        self.flush_frame(pts_ms)?;
        self.waiting = Some((pts_ms, self.encode(pixels)));
        Ok(())
    }

    pub(crate) fn finish(mut self) -> io::Result<()> {
        if let Some((pts, _)) = self.waiting {
            self.flush_frame(pts + LAST_FRAME_MS)?;
        }
        self.out.write_all(&[0x3b])?;
        self.out.flush()
    }

    fn flush_frame(&mut self, until_ms: u64) -> io::Result<()> {
        let Some((pts, image)) = self.waiting.take() else {
            return Ok(());
        };
        let delay = (until_ms / 10).saturating_sub(pts / 10).max(MIN_DELAY);
        let delay = u16::try_from(delay).unwrap_or(u16::MAX).to_le_bytes();
        self.out.write_all(&[0x21, 0xf9, 4, 0x04, delay[0], delay[1], 0, 0])?;
        self.out.write_all(&image)
    }

    fn encode(&self, pixels: &[u32]) -> Vec<u8> {
        let (palette, indexes) = quantize(pixels);
        let mut image = vec![0x2c, 0, 0, 0, 0];
        image.extend(self.width.to_le_bytes());
        image.extend(self.height.to_le_bytes());
        image.push(0x87);
        image.extend(palette);
        image.push(8);
        for block in compress(&indexes).chunks(255) {
            image.push(u8::try_from(block.len()).unwrap_or(u8::MAX));
            image.extend(block);
        }
        image.push(0);
        image
    }
}

#[derive(Clone, Copy, Default)]
struct Bin {
    count: u64,
    sums: [u64; 3],
}

fn channels(pixel: u32) -> [u8; 3] {
    let [_, red, green, blue] = pixel.to_be_bytes();
    [red, green, blue]
}

fn bin_of(pixel: u32) -> usize {
    channels(pixel).iter().fold(0, |bin, channel| (bin << CHANNEL_BITS) | usize::from(channel >> (8 - CHANNEL_BITS)))
}

fn side(bin: usize, axis: usize) -> usize {
    (bin >> (CHANNEL_BITS as usize * (2 - axis))) & ((1 << CHANNEL_BITS) - 1)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ColorBox {
    score: u64,
    axis: usize,
    bins: Vec<usize>,
}

impl ColorBox {
    fn new(bins: Vec<usize>, table: &[Bin]) -> Self {
        let spread = |axis: usize| {
            let sides = || bins.iter().map(|bin| side(*bin, axis));
            sides().max().unwrap_or(0) - sides().min().unwrap_or(0)
        };
        let axis = (0..3).max_by_key(|axis| spread(*axis)).unwrap_or(0);
        let count: u64 = bins.iter().map(|bin| table[*bin].count).sum();
        Self { score: count * spread(axis) as u64, axis, bins }
    }

    fn split(mut self, table: &[Bin]) -> [Self; 2] {
        self.bins.sort_unstable_by_key(|bin| side(*bin, self.axis));
        let half = self.bins.iter().map(|bin| table[*bin].count).sum::<u64>() / 2;
        let mut seen = 0;
        let middle = self.bins.iter().position(|bin| {
            seen += table[*bin].count;
            seen > half
        });
        let upper = self.bins.split_off(middle.unwrap_or(0).clamp(1, self.bins.len() - 1));
        [Self::new(self.bins, table), Self::new(upper, table)]
    }

    fn color(&self, table: &[Bin]) -> [u8; 3] {
        let count = self.bins.iter().map(|bin| table[*bin].count).sum::<u64>().max(1);
        [0, 1, 2].map(|axis| u8::try_from(self.bins.iter().map(|bin| table[*bin].sums[axis]).sum::<u64>() / count).unwrap_or(u8::MAX))
    }
}

fn quantize(pixels: &[u32]) -> (Vec<u8>, Vec<u8>) {
    let mut table = vec![Bin::default(); 1 << (CHANNEL_BITS * 3)];
    for pixel in pixels {
        let bin = &mut table[bin_of(*pixel)];
        bin.count += 1;
        for (sum, channel) in bin.sums.iter_mut().zip(channels(*pixel)) {
            *sum += u64::from(channel);
        }
    }
    let used = (0..table.len()).filter(|bin| table[*bin].count > 0).collect();
    let mut boxes = BinaryHeap::from([ColorBox::new(used, &table)]);
    while boxes.len() < COLORS && boxes.peek().is_some_and(|largest| largest.score > 0) {
        if let Some(largest) = boxes.pop() {
            boxes.extend(largest.split(&table));
        }
    }
    let mut palette = Vec::with_capacity(COLORS * 3);
    let mut index_of = vec![0u8; table.len()];
    for (index, color_box) in boxes.iter().enumerate() {
        palette.extend(color_box.color(&table));
        for bin in &color_box.bins {
            index_of[*bin] = u8::try_from(index).unwrap_or(u8::MAX);
        }
    }
    palette.resize(COLORS * 3, 0);
    (palette, pixels.iter().map(|pixel| index_of[bin_of(*pixel)]).collect())
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    pending: u32,
    count: u32,
}

impl Bits {
    fn put(&mut self, code: u16, size: u32) {
        self.pending |= u32::from(code) << self.count;
        self.count += size;
        while self.count >= 8 {
            self.bytes.push(self.pending.to_le_bytes()[0]);
            self.pending >>= 8;
            self.count -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.pending.to_le_bytes()[0]);
        }
        self.bytes
    }
}

fn compress(indexes: &[u8]) -> Vec<u8> {
    let mut table = vec![0u16; usize::from(MAX_CODES) * COLORS];
    let (mut next, mut size) = (FIRST_FREE, 9);
    let mut bits = Bits::default();
    bits.put(CLEAR, size);
    let mut rest = indexes.iter();
    let Some(first) = rest.next() else {
        bits.put(END, size);
        return bits.finish();
    };
    let mut prefix = u16::from(*first);
    for index in rest {
        let slot = usize::from(prefix) * COLORS + usize::from(*index);
        if table[slot] != 0 {
            prefix = table[slot];
            continue;
        }
        bits.put(prefix, size);
        if next < MAX_CODES {
            table[slot] = next;
            if next == 1 << size {
                size += 1;
            }
            next += 1;
        } else {
            bits.put(CLEAR, size);
            table.fill(0);
            (next, size) = (FIRST_FREE, 9);
        }
        prefix = u16::from(*index);
    }
    bits.put(prefix, size);
    if next == 1 << size && size < 12 {
        size += 1;
    }
    bits.put(END, size);
    bits.finish()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct Frame {
        pub delay_ms: u64,
        pub pixels: Vec<u32>,
    }

    fn expand(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut table: Vec<Vec<u8>> = Vec::new();
        let (mut size, mut position) = (9, 0);
        let mut previous: Option<Vec<u8>> = None;
        loop {
            let code: usize = (0..size).map(|bit| usize::from(data[(position + bit) / 8] >> ((position + bit) % 8) & 1) << bit).sum();
            position += size;
            if code == usize::from(CLEAR) {
                table = (0..=255u8).map(|value| vec![value]).chain([Vec::new(), Vec::new()]).collect();
                size = 9;
                previous = None;
                continue;
            }
            if code == usize::from(END) {
                assert_eq!(position.div_ceil(8), data.len());
                return out;
            }
            let entry = match (table.get(code), &previous) {
                (Some(entry), _) => entry.clone(),
                (None, Some(previous)) => {
                    assert_eq!(code, table.len());
                    [previous.as_slice(), &previous[..1]].concat()
                }
                (None, None) => panic!("code {code} came first"),
            };
            if let Some(mut grown) = previous.take()
                && table.len() < usize::from(MAX_CODES)
            {
                grown.push(entry[0]);
                table.push(grown);
                if table.len() == 1 << size && size < 12 {
                    size += 1;
                }
            }
            out.extend(&entry);
            previous = Some(entry);
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> (usize, usize, Vec<Frame>) {
        let word = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        assert!(bytes.starts_with(b"GIF89a"));
        let (width, height) = (word(6), word(8));
        let mut at = 13 + 19;
        let mut frames = Vec::new();
        while bytes[at] != 0x3b {
            assert_eq!(bytes[at..at + 3], [0x21, 0xf9, 4]);
            let delay_ms = word(at + 4) as u64 * 10;
            at += 8;
            assert_eq!(bytes[at], 0x2c);
            assert_eq!((word(at + 5), word(at + 7)), (width, height));
            let palette = &bytes[at + 10..at + 10 + COLORS * 3];
            at += 10 + COLORS * 3 + 1;
            let mut data = Vec::new();
            while bytes[at] != 0 {
                let length = usize::from(bytes[at]);
                data.extend(&bytes[at + 1..at + 1 + length]);
                at += 1 + length;
            }
            at += 1;
            let color = |index: &u8| {
                let at = usize::from(*index) * 3;
                u32::from_be_bytes([0xff, palette[at], palette[at + 1], palette[at + 2]])
            };
            let pixels: Vec<u32> = expand(&data).iter().map(color).collect();
            assert_eq!(pixels.len(), width * height);
            frames.push(Frame { delay_ms, pixels });
        }
        assert_eq!(at + 1, bytes.len());
        (width, height, frames)
    }

    #[test]
    fn frames_keep_their_colors_and_times() {
        let flat = vec![0xff20_8040; 60 * 40];
        let stripes: Vec<u32> = (0..60 * 40).map(|at| if at % 60 < 30 { 0xffff_ffff } else { 0xff00_0000 }).collect();
        let mut bytes = Vec::new();
        let mut gif = Gif::new(&mut bytes, 60, 40).unwrap();
        gif.push(&flat, 0).unwrap();
        gif.push(&stripes, 255).unwrap();
        gif.push(&flat, 1000).unwrap();
        gif.finish().unwrap();
        let (width, height, frames) = decode(&bytes);
        assert_eq!((width, height), (60, 40));
        assert_eq!(frames.iter().map(|frame| frame.delay_ms).collect::<Vec<_>>(), [250, 750, 100]);
        assert!(frames[0].pixels == flat && frames[1].pixels == stripes && frames[2].pixels == flat);
    }

    #[test]
    fn noise_round_trips_through_every_code_size() {
        let mut state = 7u32;
        let noise: Vec<u8> = (0..200_000)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                state.to_be_bytes()[0]
            })
            .collect();
        for length in [0, 1, 2, 253, 254, 255, 256, 765, 1789, 3836, 3837, 3838, 3839, 3840, 5000, noise.len()] {
            assert_eq!(expand(&compress(&noise[..length])), noise[..length], "{length} pixels");
        }
    }

    #[test]
    fn many_colors_are_reduced_to_near_ones() {
        let gradient: Vec<u32> = (0..256 * 64).map(|at| 0xff00_0000 | (at % 256) << 16 | (at / 256) << 10 | (255 - at % 256)).collect();
        let (palette, indexes) = quantize(&gradient);
        for (pixel, index) in gradient.iter().zip(indexes) {
            let color = &palette[usize::from(index) * 3..][..3];
            for (channel, wanted) in color.iter().zip(channels(*pixel)) {
                assert!(channel.abs_diff(wanted) <= 24, "{pixel:x} became {color:?}");
            }
        }
    }
}
