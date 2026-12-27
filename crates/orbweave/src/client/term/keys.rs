use std::time::Duration;

const ESCAPE_WAIT: Duration = Duration::from_millis(50);
const PASTE_WAIT: Duration = Duration::from_secs(2);
const LONGEST_SEQUENCE: usize = 64;
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
const STRING_END: &[u8] = b"\x1b\\";

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Click { col: u16, row: u16, button: &'static str },
    Wheel { col: u16, row: u16, turns: i32 },
    Key(&'static str),
    Text(String),
    Paste(String),
    Focus(bool),
    Ready,
    Quit,
    Address,
    Reload,
    Back,
    Forward,
}

#[derive(Default)]
pub struct Decoder {
    waiting: Vec<u8>,
    searched: usize,
}

enum Token {
    Partial,
    Read(usize, Option<Input>),
}

fn find(bytes: &[u8], needle: &[u8], searched: usize) -> Option<usize> {
    bytes[searched..].windows(needle.len()).position(|window| window == needle).map(|at| searched + at)
}

fn sgr_mouse(body: &str, pressed: bool) -> Option<Input> {
    let mut parts = body.split(';').map(|part| part.parse::<u16>().ok());
    let (code, col, row) = (parts.next()??, parts.next()??, parts.next()??);
    if code & 32 != 0 {
        return None;
    }
    let base = code & !(4 | 8 | 16);
    match base {
        64 => Some(Input::Wheel { col, row, turns: -1 }),
        65 => Some(Input::Wheel { col, row, turns: 1 }),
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
        (b'I', _) if body.is_empty() => Input::Focus(true),
        (b'O', _) if body.is_empty() => Input::Focus(false),
        (b'n', _) if body == "0" => Input::Ready,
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

fn pasted(bytes: &[u8]) -> Input {
    Input::Paste(String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n"))
}

fn escape(bytes: &[u8], searched: usize) -> Token {
    match bytes.get(1) {
        None => Token::Partial,
        Some(b'[') if bytes.starts_with(PASTE_START) => match find(bytes, PASTE_END, searched) {
            Some(end) => Token::Read(end + PASTE_END.len(), Some(pasted(&bytes[PASTE_START.len()..end]))),
            None => Token::Partial,
        },
        Some(b'[') => {
            let Some(end) = (2..bytes.len()).find(|&at| (0x40..=0x7e).contains(&bytes[at])) else {
                return if bytes.len() > LONGEST_SEQUENCE { Token::Read(bytes.len(), None) } else { Token::Partial };
            };
            let body = String::from_utf8_lossy(&bytes[2..end]);
            let input = match body.strip_prefix('<') {
                Some(mouse) => sgr_mouse(mouse, bytes[end] == b'M'),
                None => csi_key(&body, bytes[end]),
            };
            Token::Read(end + 1, input)
        }
        Some(b'O') => bytes.get(2).map_or(Token::Partial, |&last| Token::Read(3, csi_key("", last))),
        Some(b'_' | b'P' | b']') => {
            find(bytes, STRING_END, searched).map_or(Token::Partial, |end| Token::Read(end + STRING_END.len(), None))
        }
        Some(b'b') => Token::Read(2, Some(Input::Back)),
        Some(b'f') => Token::Read(2, Some(Input::Forward)),
        Some(_) => Token::Read(1, Some(Input::Key("Escape"))),
    }
}

fn token(bytes: &[u8], searched: usize) -> Token {
    let input = match bytes[0] {
        0x1b => return escape(bytes, searched),
        0x11 | 0x03 => Some(Input::Quit),
        0x0c => Some(Input::Address),
        0x12 => Some(Input::Reload),
        b'\r' | b'\n' => Some(Input::Key("Enter")),
        b'\t' => Some(Input::Key("Tab")),
        0x7f | 0x08 => Some(Input::Key("Backspace")),
        0x00..=0x1f => None,
        lead => {
            let width = match lead {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => 1,
            };
            let end = (1..width).find(|&at| bytes.get(at).is_some_and(|byte| byte & 0xc0 != 0x80)).unwrap_or(width);
            if end > bytes.len() {
                return Token::Partial;
            }
            return Token::Read(end, Some(Input::Text(String::from_utf8_lossy(&bytes[..end]).into_owned())));
        }
    };
    Token::Read(1, input)
}

fn push(inputs: &mut Vec<Input>, input: Input) {
    match (inputs.last_mut(), input) {
        (Some(Input::Text(text)), Input::Text(more)) => text.push_str(&more),
        (_, input) => inputs.push(input),
    }
}

impl Decoder {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Input> {
        self.waiting.extend_from_slice(bytes);
        let mut inputs = Vec::new();
        let mut start = 0;
        while start < self.waiting.len() {
            let Token::Read(length, input) = token(&self.waiting[start..], std::mem::take(&mut self.searched)) else {
                self.searched = (self.waiting.len() - start).saturating_sub(PASTE_END.len());
                break;
            };
            start += length;
            if let Some(input) = input {
                push(&mut inputs, input);
            }
        }
        self.waiting.drain(..start);
        inputs
    }

    pub fn patience(&self) -> Option<Duration> {
        match self.waiting.is_empty() {
            true => None,
            false if self.waiting.starts_with(PASTE_START) => Some(PASTE_WAIT),
            false => Some(ESCAPE_WAIT),
        }
    }

    pub fn give_up(&mut self) -> Vec<Input> {
        let Decoder { waiting, .. } = std::mem::take(self);
        if let Some(paste) = waiting.strip_prefix(PASTE_START) {
            return vec![pasted(paste)];
        }
        match waiting.split_first() {
            None => Vec::new(),
            Some((0x1b, rest)) if rest.starts_with(b"[") => Vec::new(),
            Some((0x1b, rest)) => {
                let mut inputs = vec![Input::Key("Escape")];
                inputs.extend(self.feed(rest));
                inputs
            }
            Some(_) => vec![Input::Text(String::from_utf8_lossy(&waiting).into_owned())],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Vec<Input> {
        let mut decoder = Decoder::default();
        let mut inputs = decoder.feed(bytes);
        inputs.extend(decoder.give_up());
        inputs
    }

    #[test]
    fn a_large_paste_in_small_pieces_is_read_in_a_moment() {
        let start = std::time::Instant::now();
        let words = "words ".repeat(400_000);
        for (opening, ending) in [("\x1b[200~", "\x1b[201~"), ("\x1b]0;", "\x1b\\")] {
            let mut decoder = Decoder::default();
            let whole = format!("{opening}{words}{ending}x");
            let inputs: Vec<Input> = whole.as_bytes().chunks(4096).flat_map(|piece| decoder.feed(piece)).collect();
            let text = Input::Text("x".into());
            assert!(inputs == [text.clone()] || inputs == [Input::Paste(words.clone()), text]);
        }
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    }

    #[test]
    fn the_end_of_a_paste_is_found_wherever_the_pieces_are_cut() {
        let whole = b"\x1b[200~a\x1b[201b\x1b[201~\x1bPx\x1b\\\x1b[200~\x1b[201~z";
        let expected = vec![Input::Paste("a\x1b[201b".into()), Input::Paste(String::new()), Input::Text("z".into())];
        for cut in 0..=whole.len() {
            for second in cut..=whole.len() {
                let mut decoder = Decoder::default();
                let pieces = [&whole[..cut], &whole[cut..second], &whole[second..]];
                let inputs: Vec<Input> = pieces.into_iter().flat_map(|piece| decoder.feed(piece)).collect();
                assert_eq!(inputs, expected, "cut at {cut} and {second}");
            }
        }
    }

    #[test]
    fn damaged_terminal_input_is_read_without_a_crash() {
        let words: [&[u8]; 14] = [
            b"\x1b",
            b"\x1b[",
            PASTE_START,
            PASTE_END,
            b"\x1b]",
            b"\x1bP",
            b"\x1b\\",
            b"<65535;65536;1M",
            b"<0;0;0M",
            b"\xf0\x9f",
            b"\xff",
            b"\0",
            b"\r\n",
            b";;;;",
        ];
        let mut rng = crate::mutate::Rng::new(61);
        for _ in 0..crate::mutate::rounds(20_000) {
            let damaged = crate::mutate::mutate(&mut rng, b"hi\x1b[<0;10;5M\x1b[200~a\r\nb\x1b[201~\xc3\xa9\x1b[1;3D\x1bOB", &words);
            let mut decoder = Decoder::default();
            let cut = rng.below(damaged.len() + 1);
            for piece in [&damaged[..cut], &damaged[cut..]] {
                decoder.feed(piece);
            }
            decoder.give_up();
            let _ = super::super::probe::parse(&damaged);
        }
    }

    #[test]
    fn mouse_keys_and_text_are_parsed() {
        assert_eq!(read(b"\x1b[<0;10;5M\x1b[<0;10;5m"), vec![Input::Click { col: 10, row: 5, button: "left" }]);
        assert_eq!(read(b"\x1b[<2;1;1M"), vec![Input::Click { col: 1, row: 1, button: "right" }]);
        assert_eq!(read(b"\x1b[<65;3;4M"), vec![Input::Wheel { col: 3, row: 4, turns: 1 }]);
        assert_eq!(read(b"\x1b[<35;3;4M"), Vec::<Input>::new());
        assert_eq!(read(b"hi\r"), vec![Input::Text("hi".into()), Input::Key("Enter")]);
        assert_eq!(read("é".as_bytes()), vec![Input::Text("é".into())]);
        assert_eq!(read(b"\x1b[A\x1b[5~\x1b[1;3D"), vec![Input::Key("ArrowUp"), Input::Key("PageUp"), Input::Back]);
        assert_eq!(read(b"\x1bOB\x1bb\x1bf"), vec![Input::Key("ArrowDown"), Input::Back, Input::Forward]);
        assert_eq!(read(b"\x11"), vec![Input::Quit]);
        assert_eq!(read(b"\x0c\x12\x7f"), vec![Input::Address, Input::Reload, Input::Key("Backspace")]);
        assert_eq!(read(b"\x1b"), vec![Input::Key("Escape")]);
        assert_eq!(read(b"\x1bPx"), vec![Input::Key("Escape"), Input::Text("Px".into())]);
    }

    #[test]
    fn input_split_at_any_byte_reads_the_same() {
        let bytes = "a\x1b[<65;30;4Mé漢😀\x1b[5~\x1b_Gi=1;OK\x1b\\\x1b[0n\x1b[200~one\rtwo\x1b[201~\x1bOAz".as_bytes();
        let whole = Decoder::default().feed(bytes);
        let joined = |pieces: Vec<Input>| {
            pieces.into_iter().fold(Vec::new(), |mut inputs, input| {
                push(&mut inputs, input);
                inputs
            })
        };
        for at in 1..bytes.len() {
            let mut decoder = Decoder::default();
            let mut inputs = decoder.feed(&bytes[..at]);
            inputs.extend(decoder.feed(&bytes[at..]));
            assert_eq!(joined(inputs), whole, "split at {at}");
            assert_eq!(decoder.patience(), None);
        }
        assert!(whole.contains(&Input::Text("é漢😀".into())) && whole.contains(&Input::Ready));
    }

    #[test]
    fn a_paste_is_one_input_and_never_a_shortcut() {
        assert_eq!(read(b"\x1b[200~a\x11\r\nb\x1b[A\x1b[201~c"), vec![Input::Paste("a\x11\nb\x1b[A".into()), Input::Text("c".into())]);
        let mut decoder = Decoder::default();
        assert_eq!(decoder.feed(b"\x1b[200~cut"), vec![]);
        assert_eq!(decoder.patience(), Some(PASTE_WAIT));
        assert_eq!(decoder.give_up(), vec![Input::Paste("cut".into())]);
        assert_eq!(decoder.feed(b"x"), vec![Input::Text("x".into())]);
    }

    #[test]
    fn focus_changes_and_malformed_bytes_are_told_apart() {
        assert_eq!(read(b"\x1b[I\x1b[O"), vec![Input::Focus(true), Input::Focus(false)]);
        assert_eq!(read(b"\xffa\xc3("), vec![Input::Text("\u{fffd}a\u{fffd}(".into())]);
        assert_eq!(read(&[b"\x1b[".as_slice(), &[b'1'; 80]].concat()), vec![]);
    }
}
