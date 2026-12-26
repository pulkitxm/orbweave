use super::budget::Budget;

const FAST_BITS: u32 = 10;
const MAX_BITS: usize = 15;
const BLOCK_WORK: usize = 1 << 10;
const LENGTH_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
const LENGTH_BASE: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385,
    24577,
];
const DISTANCE_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

enum Stop {
    Damaged,
    Limit,
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    fn fill(&mut self) {
        if let Some(word) = self.data.get(self.at..).and_then(|rest| rest.first_chunk::<8>()) {
            self.held |= u64::from_le_bytes(*word) << self.count;
            let taken = (63 - self.count) / 8;
            self.at += taken as usize;
            self.count += taken * 8;
            return;
        }
        while self.count <= 56 {
            let Some(byte) = self.data.get(self.at) else { return };
            self.held |= u64::from(*byte) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    fn drop_bits(&mut self, bits: u32) -> Result<(), Stop> {
        if bits > self.count {
            return Err(Stop::Damaged);
        }
        self.held >>= bits;
        self.count -= bits;
        Ok(())
    }

    fn take(&mut self, bits: u32) -> Result<usize, Stop> {
        if self.count < bits {
            self.fill();
        }
        let value = self.held & ((1 << bits) - 1);
        self.drop_bits(bits)?;
        Ok(value as usize)
    }

    fn align(&mut self) {
        self.at = self.at.saturating_sub(self.count as usize / 8);
        self.held = 0;
        self.count = 0;
    }
}

struct Codes {
    fast: Vec<u16>,
    counts: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl Codes {
    fn new(lengths: &[u8]) -> Result<Self, Stop> {
        let mut counts = [0u16; MAX_BITS + 1];
        for length in lengths {
            *counts.get_mut(usize::from(*length)).ok_or(Stop::Damaged)? += 1;
        }
        counts[0] = 0;
        let mut starts = [0usize; MAX_BITS + 2];
        let mut next = [0u32; MAX_BITS + 2];
        for bits in 1..=MAX_BITS {
            starts[bits + 1] = starts[bits] + usize::from(counts[bits]);
            next[bits + 1] = (next[bits] + u32::from(counts[bits])) << 1;
            if next[bits] + u32::from(counts[bits]) > 1 << bits {
                return Err(Stop::Damaged);
            }
        }
        let mut symbols = vec![0u16; starts[MAX_BITS + 1]];
        let mut fast = vec![0u16; 1 << FAST_BITS];
        for (symbol, length) in lengths.iter().enumerate().filter(|(_, length)| **length > 0) {
            let bits = usize::from(*length);
            symbols[starts[bits]] = symbol as u16;
            starts[bits] += 1;
            let code = next[bits];
            next[bits] += 1;
            if bits as u32 <= FAST_BITS {
                let first = (code.reverse_bits() >> (32 - bits)) as usize;
                for slot in fast.iter_mut().skip(first).step_by(1 << bits) {
                    *slot = (symbol as u16) << 4 | u16::from(*length);
                }
            }
        }
        Ok(Self { fast, counts, symbols })
    }

    fn read(&self, bits: &mut Bits<'_>) -> Result<usize, Stop> {
        if bits.count < MAX_BITS as u32 {
            bits.fill();
        }
        let entry = self.fast[(bits.held & ((1 << FAST_BITS) - 1)) as usize];
        if entry != 0 {
            bits.drop_bits(u32::from(entry & 15))?;
            return Ok(usize::from(entry >> 4));
        }
        let (mut code, mut first, mut index) = (0usize, 0usize, 0usize);
        for length in 1..=MAX_BITS {
            code |= (bits.held >> (length - 1) & 1) as usize;
            let count = usize::from(self.counts[length]);
            if code < first + count {
                bits.drop_bits(length as u32)?;
                return self.symbols.get(index + code - first).map(|symbol| usize::from(*symbol)).ok_or(Stop::Damaged);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Stop::Damaged)
    }
}

fn fixed_codes() -> Result<(Codes, Codes), Stop> {
    let mut lengths = [8u8; 288];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    Ok((Codes::new(&lengths)?, Codes::new(&[5; 30])?))
}

fn dynamic_codes(bits: &mut Bits<'_>) -> Result<(Codes, Codes), Stop> {
    let literals = bits.take(5)? + 257;
    let distances = bits.take(5)? + 1;
    let given = bits.take(4)? + 4;
    let mut lengths = [0u8; 19];
    for slot in LENGTH_ORDER.iter().take(given) {
        lengths[*slot] = bits.take(3)? as u8;
    }
    let codes = Codes::new(&lengths)?;
    let mut lengths: Vec<u8> = Vec::with_capacity(literals + distances);
    while lengths.len() < literals + distances {
        let (value, repeat) = match codes.read(bits)? {
            16 => (*lengths.last().ok_or(Stop::Damaged)?, 3 + bits.take(2)?),
            17 => (0, 3 + bits.take(3)?),
            18 => (0, 11 + bits.take(7)?),
            length => (length as u8, 1),
        };
        lengths.resize(lengths.len() + repeat, value);
    }
    lengths.truncate(literals + distances);
    let (literals, distances) = lengths.split_at(literals);
    Ok((Codes::new(literals)?, Codes::new(distances)?))
}

fn copy_back(out: &mut Vec<u8>, distance: usize, length: usize) -> Result<(), Stop> {
    let start = out.len().checked_sub(distance).ok_or(Stop::Damaged)?;
    let mut left = length;
    while left > 0 {
        let chunk = left.min(out.len() - start);
        out.extend_from_within(start..start + chunk);
        left -= chunk;
    }
    Ok(())
}

fn compressed(bits: &mut Bits<'_>, out: &mut Vec<u8>, codes: &(Codes, Codes), limit: usize, budget: &Budget) -> Result<(), Stop> {
    let mut checked = out.len();
    loop {
        if out.len() - checked > BLOCK_WORK {
            if out.len() > limit || !budget.spend(out.len() - checked) {
                return Err(Stop::Limit);
            }
            checked = out.len();
        }
        let symbol = codes.0.read(bits)?;
        if symbol < 256 {
            out.push(symbol as u8);
            continue;
        }
        if symbol == 256 {
            return Ok(());
        }
        let base = *LENGTH_BASE.get(symbol - 257).ok_or(Stop::Damaged)?;
        let length = usize::from(base) + bits.take(u32::from(LENGTH_EXTRA[symbol - 257]))?;
        let symbol = codes.1.read(bits)?;
        let base = *DISTANCE_BASE.get(symbol).ok_or(Stop::Damaged)?;
        let distance = usize::from(base) + bits.take(u32::from(DISTANCE_EXTRA[symbol]))?;
        copy_back(out, distance, length)?;
    }
}

fn stored(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize) -> Result<(), Stop> {
    bits.align();
    let rest = bits.data.get(bits.at..).unwrap_or_default();
    let header = rest.first_chunk::<4>().ok_or(Stop::Damaged)?;
    let length = u16::from_le_bytes([header[0], header[1]]);
    if length != !u16::from_le_bytes([header[2], header[3]]) {
        return Err(Stop::Damaged);
    }
    let body = &rest[4..];
    let taken = usize::from(length).min(body.len());
    if out.len() + taken > limit {
        return Err(Stop::Limit);
    }
    out.extend_from_slice(&body[..taken]);
    bits.at += 4 + taken;
    if taken < usize::from(length) { Err(Stop::Damaged) } else { Ok(()) }
}

fn blocks(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize, budget: &Budget) -> Result<(), Stop> {
    loop {
        if !budget.spend(BLOCK_WORK) {
            return Err(Stop::Limit);
        }
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => stored(bits, out, limit)?,
            1 => compressed(bits, out, &fixed_codes()?, limit, budget)?,
            2 => {
                let codes = dynamic_codes(bits)?;
                compressed(bits, out, &codes, limit, budget)?;
            }
            _ => return Err(Stop::Damaged),
        }
        if last {
            return Ok(());
        }
    }
}

pub(super) fn inflate(data: &[u8], limit: usize, budget: &Budget) -> Option<Vec<u8>> {
    let dictionary = data.get(1).is_some_and(|flags| flags & 0x20 != 0);
    let mut bits = Bits { data, at: if dictionary { 6 } else { 2 }, held: 0, count: 0 };
    let mut out = Vec::new();
    let result = blocks(&mut bits, &mut out, limit, budget);
    if matches!(result, Err(Stop::Limit)) || out.len() > limit {
        budget.exhaust();
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::{DYNAMIC, dynamic_plain, random, zlib_fixed, zlib_stored};
    use super::*;

    fn run(data: &[u8], limit: usize) -> Option<Vec<u8>> {
        inflate(data, limit, &Budget::new(Duration::from_secs(60)))
    }

    #[test]
    fn stored_blocks_are_copied() {
        let plain: Vec<u8> = (0..200_000u32).map(|value| (value % 251) as u8).collect();
        assert_eq!(run(&zlib_stored(&plain), 1 << 20), Some(plain));
        assert_eq!(run(&zlib_stored(b""), 1 << 20), Some(Vec::new()));
    }

    #[test]
    fn fixed_codes_and_matches_are_read() {
        for plain in [&b"abc"[..], b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", b"one two one two three one two \xff\x90\x8f", b""] {
            assert_eq!(run(&zlib_fixed(plain), 1 << 20).as_deref(), Some(plain));
        }
    }

    #[test]
    fn dynamic_codes_are_read() {
        assert_eq!(run(&DYNAMIC, 1 << 20), Some(dynamic_plain()));
    }

    #[test]
    fn a_cut_stream_keeps_what_was_read() {
        let plain = dynamic_plain();
        for length in 0..DYNAMIC.len() {
            let read = run(&DYNAMIC[..length], 1 << 20).expect("a prefix");
            assert!(plain.starts_with(&read), "{length}");
        }
    }

    #[test]
    fn output_over_the_limit_is_refused() {
        let bomb = zlib_fixed(&vec![b'a'; 500_000]);
        assert!(bomb.len() < 10_000);
        assert_eq!(run(&bomb, 100_000), None);
        assert_eq!(run(&zlib_stored(&[7; 5000]), 4999), None);
        let budget = Budget::new(Duration::ZERO);
        assert_eq!(inflate(&bomb, 1 << 20, &budget), None);
        assert!(budget.exhausted());
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut next = random(1);
        for _ in 0..3000 {
            let length = next() as usize % 200;
            let mut data: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            if let Some(byte) = data.get_mut(2) {
                *byte = *byte & !7 | [1, 3, 5, 5][next() as usize % 4];
            }
            let _ = run(&data, 1 << 16);
        }
    }
}
