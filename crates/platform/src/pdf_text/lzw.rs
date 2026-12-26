use super::budget::Budget;

const CLEAR: usize = 256;
const END: usize = 257;
const TABLE: usize = 4096;
const CODE_WORK: usize = 4;

pub(super) fn lzw(data: &[u8], early: bool, limit: usize, budget: &Budget) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(TABLE);
    let mut previous: Option<(usize, usize)> = None;
    let (mut held, mut count, mut width) = (0u32, 0u32, 9u32);
    for byte in data {
        held = held << 8 | u32::from(*byte);
        count += 8;
        if count < width {
            continue;
        }
        count -= width;
        let code = (held >> count) as usize & ((1 << width) - 1);
        held &= (1 << count) - 1;
        if code == END {
            break;
        }
        if code == CLEAR {
            spans.clear();
            previous = None;
            width = 9;
            continue;
        }
        let start = out.len();
        if code < CLEAR {
            out.push(code as u8);
        } else if let Some((from, length)) = spans.get(code - END - 1).copied() {
            out.extend_from_within(from..from + length);
        } else if let Some((from, length)) = previous.filter(|_| code - END - 1 == spans.len()) {
            out.extend_from_within(from..from + length);
            let first = out[from];
            out.push(first);
        } else {
            break;
        }
        if out.len() > limit || !budget.spend(out.len() - start + CODE_WORK) {
            budget.exhaust();
            return None;
        }
        if let Some((from, length)) = previous
            && spans.len() + END + 1 < TABLE
        {
            spans.push((from, length + 1));
        }
        previous = Some((start, out.len() - start));
        let next = spans.len() + END + 1 + usize::from(early);
        width = match next {
            0..512 => 9,
            512..1024 => 10,
            1024..2048 => 11,
            _ => 12,
        };
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::{lzw_encode, random};
    use super::*;

    fn run(data: &[u8], early: bool, limit: usize) -> Option<Vec<u8>> {
        lzw(data, early, limit, &Budget::new(Duration::from_secs(60)))
    }

    #[test]
    fn the_example_of_the_specification_is_read() {
        let data = [0x80, 0x0b, 0x60, 0x50, 0x22, 0x0c, 0x0c, 0x85, 0x01];
        assert_eq!(run(&data, true, 100), Some(vec![45, 45, 45, 45, 45, 65, 45, 45, 45, 66]));
    }

    #[test]
    fn long_data_round_trips_with_both_code_changes() {
        let mut next = random(3);
        let plain: Vec<u8> = (0..60_000).map(|_| b'a' + (next() % 7) as u8).collect();
        for early in [true, false] {
            assert!(run(&lzw_encode(&plain, early), early, 1 << 20) == Some(plain.clone()), "{early}");
        }
    }

    #[test]
    fn output_over_the_limit_is_refused() {
        assert_eq!(run(&lzw_encode(&[b'a'; 50_000], true), true, 10_000), None);
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut next = random(2);
        for _ in 0..3000 {
            let data: Vec<u8> = (0..next() % 300).map(|_| next() as u8).collect();
            let _ = run(&data, next().is_multiple_of(2), 1 << 16);
        }
    }
}
