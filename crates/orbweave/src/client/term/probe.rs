use std::io;
use std::time::{Duration, Instant};

use orbweave_sys::tty;

const QUERY: &str = "\x1b[16t\x1b[c";
const PATIENCE: Duration = Duration::from_secs(1);
const SIXEL_ATTRIBUTE: &str = "4";

#[derive(Debug, Default, PartialEq)]
pub struct Replies {
    pub answered: bool,
    pub sixel: bool,
    pub cell: Option<(u16, u16)>,
    pub typed: Vec<u8>,
}

fn cell_size(body: &str) -> Option<(u16, u16)> {
    let (height, width) = body.strip_prefix("6;")?.split_once(';')?;
    Some((width.parse().ok()?, height.parse().ok()?)).filter(|&(width, height)| width > 0 && height > 0)
}

pub fn parse(bytes: &[u8]) -> Replies {
    let mut replies = Replies::default();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"\x1b[")
            && let Some(length) = bytes[index + 2..].iter().position(|byte| (0x40..=0x7e).contains(byte))
        {
            let end = index + 2 + length;
            let body = String::from_utf8_lossy(&bytes[index + 2..end]);
            match (body.strip_prefix('?'), bytes[end]) {
                (Some(attributes), b'c') => {
                    replies.answered = true;
                    replies.sixel = attributes.split(';').skip(1).any(|attribute| attribute == SIXEL_ATTRIBUTE);
                }
                (None, b't') => replies.cell = cell_size(&body),
                _ => replies.typed.extend_from_slice(&bytes[index..=end]),
            }
            index = end + 1;
        } else {
            replies.typed.push(bytes[index]);
            index += 1;
        }
    }
    replies
}

pub fn ask() -> io::Result<Replies> {
    super::write(QUERY)?;
    let started = Instant::now();
    let mut received = Vec::new();
    let mut buffer = [0u8; 256];
    loop {
        let replies = parse(&received);
        let left = PATIENCE.saturating_sub(started.elapsed());
        if replies.answered || left.is_zero() {
            return Ok(replies);
        }
        let count = tty::read_input(left, &mut buffer)?;
        received.extend_from_slice(&buffer[..count]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_four_means_sixel() {
        assert!(parse(b"\x1b[?62;4;22;28;29c").sixel);
        assert!(parse(b"\x1b[?61;4;6;7;14;21c").sixel);
        for without in [&b"\x1b[?64;1;2;6;9;15c"[..], b"\x1b[?1;2c", b"\x1b[?4;6c", b"\x1b[?62;14;24;44c"] {
            let replies = parse(without);
            assert!(replies.answered && !replies.sixel, "{without:?}");
        }
    }

    #[test]
    fn the_cell_size_and_early_typing_are_kept() {
        let replies = parse(b"a\x1b[6;20;10t\x1b[A\x1b[?62;4c\x11");
        assert_eq!(replies, Replies { answered: true, sixel: true, cell: Some((10, 20)), typed: b"a\x1b[A\x11".to_vec() });
        assert_eq!(parse(b"\x1b[6;0;0t").cell, None);
        assert!(!parse(b"\x1b[?62;4").answered);
    }
}
