use std::time::Duration;

pub const WHEEL_STEP: f64 = 80.0;
const ESCAPE_WAIT: Duration = Duration::from_millis(50);
const PASTE_WAIT: Duration = Duration::from_secs(2);
const LONGEST_SEQUENCE: usize = 64;
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
const STRING_END: &[u8] = b"\x1b\\";

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Click { col: u16, row: u16, button: &'static str },
    Wheel { col: u16, row: u16, dy: f64 },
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
}

enum Token {
    Partial,
    Read(usize, Option<Input>),
}

fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes.windows(needle.len()).position(|window| window == needle)
}

fn sgr_mouse(body: &str, pressed: bool) -> Option<Input> {
    let mut parts = body.split(';').map(|part| part.parse::<u16>().ok());
    let (code, col, row) = (parts.next()??, parts.next()??, parts.next()??);
    if code & 32 != 0 {
        return None;
    }
    let base = code & !(4 | 8 | 16);
    match base {
        64 => Some(Input::Wheel { col, row, dy: -WHEEL_STEP }),
        65 => Some(Input::Wheel { col, row, dy: WHEEL_STEP }),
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

fn escape(bytes: &[u8]) -> Token {
    match bytes.get(1) {
        None => Token::Partial,
        Some(b'[') if bytes.starts_with(PASTE_START) => match find(bytes, PASTE_END) {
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
        Some(b'_' | b'P' | b']') => find(bytes, STRING_END).map_or(Token::Partial, |end| Token::Read(end + STRING_END.len(), None)),
        Some(b'b') => Token::Read(2, Some(Input::Back)),
        Some(b'f') => Token::Read(2, Some(Input::Forward)),
        Some(_) => Token::Read(1, Some(Input::Key("Escape"))),
    }
}

fn token(bytes: &[u8]) -> Token {
    let input = match bytes[0] {
        0x1b => return escape(bytes),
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
            let Token::Read(length, input) = token(&self.waiting[start..]) else { break };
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
        let waiting = std::mem::take(&mut self.waiting);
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
    fn mouse_keys_and_text_are_parsed() {
        assert_eq!(read(b"\x1b[<0;10;5M\x1b[<0;10;5m"), vec![Input::Click { col: 10, row: 5, button: "left" }]);
        assert_eq!(read(b"\x1b[<2;1;1M"), vec![Input::Click { col: 1, row: 1, button: "right" }]);
        assert_eq!(read(b"\x1b[<65;3;4M"), vec![Input::Wheel { col: 3, row: 4, dy: WHEEL_STEP }]);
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
