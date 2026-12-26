use super::budget::Budget;
use super::object::{Dict, Object};

const MAX_DEPTH: usize = 64;
const IMAGE_LOOK_AHEAD: usize = 12;
const MAX_NODES: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token<'a> {
    Int(i64),
    Real(f64),
    Text(Vec<u8>),
    Name(Vec<u8>),
    ArrayOpen,
    ArrayClose,
    DictOpen,
    DictClose,
    Keyword(&'a [u8]),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Item<'a> {
    Value(Object),
    Keyword(&'a [u8]),
}

pub(super) struct Parser<'a> {
    pub(super) data: &'a [u8],
    pub(super) at: usize,
    budget: &'a Budget,
    references: bool,
    nodes: usize,
}

pub(super) fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_regular(byte: u8) -> bool {
    !is_space(byte) && !matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn number<'a>(digits: &[u8]) -> Token<'a> {
    let negative = digits.first() == Some(&b'-');
    let body = digits.iter().position(|byte| !matches!(byte, b'+' | b'-')).map_or(&[][..], |start| &digits[start..]);
    let whole = body.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let sign = if negative { -1 } else { 1 };
    if body.get(whole) != Some(&b'.') {
        let value = body[..whole].iter().fold(0i64, |value, digit| value.saturating_mul(10).saturating_add(i64::from(digit - b'0')));
        return Token::Int(value * sign);
    }
    let mut value = body[..whole].iter().fold(0f64, |value, digit| value * 10.0 + f64::from(digit - b'0'));
    let mut place = 0.1;
    for digit in body[whole + 1..].iter().take_while(|byte| byte.is_ascii_digit()) {
        value += f64::from(digit - b'0') * place;
        place /= 10.0;
    }
    Token::Real(value * sign as f64)
}

impl<'a> Parser<'a> {
    pub(super) fn new(data: &'a [u8], at: usize, budget: &'a Budget) -> Self {
        Self { data, at, budget, references: true, nodes: 0 }
    }

    pub(super) fn operators(data: &'a [u8], budget: &'a Budget) -> Self {
        Self { references: false, ..Self::new(data, 0, budget) }
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.data.get(self.at.checked_add(ahead)?).copied()
    }

    fn run(&mut self, wanted: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.data.get(self.at..).unwrap_or_default();
        let length = rest.iter().position(|byte| !wanted(*byte)).unwrap_or(rest.len());
        self.at += length;
        &rest[..length]
    }

    pub(super) fn skip_space(&mut self) {
        loop {
            self.run(is_space);
            if self.peek(0) != Some(b'%') {
                return;
            }
            self.run(|byte| byte != b'\n' && byte != b'\r');
        }
    }

    pub(super) fn token(&mut self) -> Option<Token<'a>> {
        if self.budget.exhausted() {
            return None;
        }
        let start = self.at;
        let token = self.scan();
        if self.budget.spend(self.at.saturating_sub(start) + 1) { token } else { None }
    }

    fn scan(&mut self) -> Option<Token<'a>> {
        loop {
            self.skip_space();
            let byte = self.peek(0)?;
            match byte {
                b'0'..=b'9' | b'+' | b'-' | b'.' => {
                    return Some(number(self.run(|byte| matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.'))));
                }
                _ if is_regular(byte) => return Some(Token::Keyword(self.run(is_regular))),
                _ => {}
            }
            self.at += 1;
            match byte {
                b'/' => return Some(Token::Name(self.name())),
                b'(' => return Some(Token::Text(self.literal())),
                b'[' => return Some(Token::ArrayOpen),
                b']' => return Some(Token::ArrayClose),
                b'<' if self.peek(0) == Some(b'<') => {
                    self.at += 1;
                    return Some(Token::DictOpen);
                }
                b'<' => return Some(Token::Text(self.hex())),
                b'>' if self.peek(0) == Some(b'>') => {
                    self.at += 1;
                    return Some(Token::DictClose);
                }
                _ => {}
            }
        }
    }

    pub(super) fn skip_image(&mut self) {
        let start = self.at;
        let rest = self.data.get(start..).unwrap_or_default();
        let ends = |at: &usize| {
            let after = &rest[at + 3..];
            rest[at + 1..at + 3] == *b"EI"
                && is_space(rest[*at])
                && after.first().is_none_or(|byte| is_space(*byte))
                && after.iter().take(IMAGE_LOOK_AHEAD).all(|byte| is_space(*byte) || byte.is_ascii_graphic())
        };
        let end = (0..rest.len().saturating_sub(2)).find(ends).map_or(rest.len(), |at| at + 3);
        self.budget.spend(end);
        self.at = start + end;
    }

    fn name(&mut self) -> Vec<u8> {
        let raw = self.run(is_regular);
        if !raw.contains(&b'#') {
            return raw.to_vec();
        }
        let digit = |at: usize| raw.get(at).and_then(|byte| (*byte as char).to_digit(16));
        let mut out = Vec::with_capacity(raw.len());
        let mut at = 0;
        while let Some(byte) = raw.get(at) {
            match (byte, digit(at + 1), digit(at + 2)) {
                (b'#', Some(high), Some(low)) => {
                    out.push((high << 4 | low) as u8);
                    at += 3;
                }
                _ => {
                    out.push(*byte);
                    at += 1;
                }
            }
        }
        out
    }

    fn hex(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut high = None;
        for byte in self.run(|byte| byte != b'>') {
            let Some(digit) = (*byte as char).to_digit(16) else { continue };
            match high.take() {
                None => high = Some(digit as u8),
                Some(first) => out.push(first << 4 | digit as u8),
            }
        }
        self.at += usize::from(self.peek(0).is_some());
        out.extend(high.map(|first| first << 4));
        out
    }

    fn literal(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut open = 1usize;
        while let Some(byte) = self.peek(0) {
            self.at += 1;
            match byte {
                b'(' => open += 1,
                b')' => {
                    open -= 1;
                    if open == 0 {
                        break;
                    }
                }
                b'\r' => {
                    self.at += usize::from(self.peek(0) == Some(b'\n'));
                    out.push(b'\n');
                    continue;
                }
                b'\\' => {
                    self.escape(&mut out);
                    continue;
                }
                _ => {}
            }
            out.push(byte);
        }
        out
    }

    fn escape(&mut self, out: &mut Vec<u8>) {
        let Some(byte) = self.peek(0) else { return };
        self.at += 1;
        match byte {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'\n' => {}
            b'\r' => self.at += usize::from(self.peek(0) == Some(b'\n')),
            b'0'..=b'7' => {
                let mut value = u32::from(byte - b'0');
                for _ in 0..2 {
                    let Some(digit) = self.peek(0).filter(|byte| matches!(byte, b'0'..=b'7')) else { break };
                    value = value * 8 + u32::from(digit - b'0');
                    self.at += 1;
                }
                out.push(value as u8);
            }
            _ => out.push(byte),
        }
    }

    pub(super) fn item(&mut self) -> Option<Item<'a>> {
        loop {
            let token = self.token()?;
            if !matches!(token, Token::ArrayClose | Token::DictClose) {
                let item = self.build(token, 0)?;
                if matches!(item, Item::Keyword(_)) {
                    self.nodes = 0;
                }
                return Some(item);
            }
        }
    }

    pub(super) fn value(&mut self) -> Option<Object> {
        match self.item()? {
            Item::Value(value) => Some(value),
            Item::Keyword(_) => None,
        }
    }

    pub(super) fn dict(&mut self) -> Option<Dict> {
        match self.value()? {
            Object::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    fn build(&mut self, token: Token<'a>, depth: usize) -> Option<Item<'a>> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            self.budget.exhaust();
        }
        if depth > MAX_DEPTH || self.budget.exhausted() {
            return None;
        }
        Some(Item::Value(match token {
            Token::Int(value) => self.reference(value).unwrap_or(Object::Int(value)),
            Token::Real(value) => Object::Real(value),
            Token::Text(text) => Object::Text(text),
            Token::Name(name) => Object::Name(name),
            Token::ArrayOpen => self.array(depth)?,
            Token::DictOpen => self.entries(depth)?,
            Token::Keyword(b"true") => Object::Bool(true),
            Token::Keyword(b"false") => Object::Bool(false),
            Token::Keyword(b"null") | Token::ArrayClose | Token::DictClose => Object::Null,
            Token::Keyword(word) => return Some(Item::Keyword(word)),
        }))
    }

    fn reference(&mut self, number: i64) -> Option<Object> {
        if !self.references {
            return None;
        }
        let number = u32::try_from(number).ok()?;
        let start = self.at;
        if matches!(self.token(), Some(Token::Int(_))) && self.token() == Some(Token::Keyword(b"R")) {
            return Some(Object::Reference(number));
        }
        self.at = start;
        None
    }

    fn array(&mut self, depth: usize) -> Option<Object> {
        let mut items = Vec::new();
        loop {
            let start = self.at;
            match self.token()? {
                Token::ArrayClose => return Some(Object::Array(items)),
                Token::DictClose | Token::Keyword(b"endobj") => {
                    self.at = start;
                    return Some(Object::Array(items));
                }
                token => {
                    if let Item::Value(value) = self.build(token, depth + 1)? {
                        items.push(value);
                    }
                }
            }
        }
    }

    fn entries(&mut self, depth: usize) -> Option<Object> {
        let mut entries = Vec::new();
        loop {
            let start = self.at;
            let key = match self.token()? {
                Token::DictClose => return Some(Object::Dict(Dict(entries))),
                Token::Name(name) => name,
                Token::Keyword(b"endobj" | b"stream") => {
                    self.at = start;
                    return Some(Object::Dict(Dict(entries)));
                }
                _ => continue,
            };
            let start = self.at;
            match self.token()? {
                Token::DictClose => self.at = start,
                token => match self.build(token, depth + 1)? {
                    Item::Value(value) => entries.push((key, value)),
                    Item::Keyword(_) => self.at = start,
                },
            }
            if self.at == start {
                self.recover();
            }
        }
    }

    fn recover(&mut self) {
        let start = self.at;
        if let Some(Token::DictClose | Token::Keyword(b"endobj" | b"stream")) = self.token() {
            self.at = start;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::random;
    use super::*;

    fn parse(source: &str) -> Option<Object> {
        Parser::new(source.as_bytes(), 0, &Budget::new(Duration::from_secs(60))).value()
    }

    fn text(value: &str) -> Object {
        Object::Text(value.as_bytes().to_vec())
    }

    fn name(value: &str) -> Object {
        Object::Name(value.as_bytes().to_vec())
    }

    #[test]
    fn numbers_are_read_in_every_form() {
        for (source, value) in [("12", 12), ("-7", -7), ("+3", 3), ("99999999999999999999999", i64::MAX), ("--5", -5), ("-", 0)] {
            assert_eq!(parse(source), Some(Object::Int(value)), "{source}");
        }
        for (source, value) in [("1.5", 1.5), ("-.25", -0.25), ("4.", 4.0), ("1.2.3", 1.2), (".", 0.0)] {
            let read = parse(source).and_then(|value| value.number()).expect("a number");
            assert!((read - value).abs() < 1e-9, "{source}: {read}");
        }
    }

    #[test]
    fn strings_and_names_are_unescaped() {
        assert_eq!(parse(r"(a \(b\) (c) \101\7\n\q\)"), Some(text("a (b) (c) A\x07\nq)")));
        assert_eq!(parse("(one\\\r\ntwo\r\nthree)"), Some(text("onetwo\nthree")));
        assert_eq!(parse("<48 65 6c6C 6F7>"), Some(text("Hellop")));
        assert_eq!(parse("/A#20B#zz"), Some(name("A B#zz")));
        assert_eq!(parse("(open"), Some(text("open")));
    }

    #[test]
    fn collections_and_references_are_read() {
        let read = parse("% note\n<< /Kids [3 0 R 4 5 (x)] /Deep << /On true /Off null >> >>").expect("a dictionary");
        let dict = read.dict().expect("a dictionary");
        assert_eq!(dict.get(b"Kids"), &Object::Array(vec![Object::Reference(3), Object::Int(4), Object::Int(5), text("x")]));
        assert_eq!(dict.get(b"Deep").dict().map(|deep| deep.get(b"On").clone()), Some(Object::Bool(true)));
        assert!(!dict.has(b"Absent"));
    }

    #[test]
    fn operators_never_read_references() {
        let budget = Budget::new(Duration::from_secs(60));
        let mut parser = Parser::operators(b"1 0 R [(a) -20] TJ", &budget);
        let items: Vec<Item<'_>> = std::iter::from_fn(|| parser.item()).collect();
        assert_eq!(items.len(), 5);
        assert_eq!(items[2], Item::Keyword(b"R"));
        assert_eq!(items[4], Item::Keyword(b"TJ"));
    }

    #[test]
    fn unclosed_dictionaries_end_with_the_object() {
        let read = parse("<< /A 1 /B [2 3 /C endobj").expect("a dictionary");
        assert_eq!(read.dict().map(|dict| dict.0.len()), Some(2));
        assert_eq!(parse("<< /A /B /C >>").and_then(|read| read.dict().map(|dict| dict.0.len())), Some(1));
        assert_eq!(parse("<< /A junk /B 2 >>").and_then(|read| read.dict().map(|dict| dict.has(b"B"))), Some(true));
        assert_eq!(parse("<< /A 1"), None);
    }

    #[test]
    fn nesting_and_size_are_limited() {
        assert_eq!(parse(&"[".repeat(100_000)), None);
        assert_eq!(parse(&"<</A".repeat(100_000)), None);
        assert!(parse(&format!("{}{}", "[".repeat(60), "]".repeat(60))).is_some());
        let budget = Budget::new(Duration::from_secs(60));
        let wide = format!("[{}]", "0 ".repeat(MAX_NODES + 1));
        assert_eq!(Parser::new(wide.as_bytes(), 0, &budget).value(), None);
        assert!(budget.exhausted());
    }

    #[test]
    fn random_tokens_never_panic() {
        let parts = ["<<", ">>", "[", "]", "/N", "(", ")", "<", ">", "1 0 R", "%", "\n", "\\", "-.", "endobj", "stream", "true", "#4", "{"];
        let mut next = random(5);
        for _ in 0..3000 {
            let source: String = (0..next() % 40).map(|_| parts[next() as usize % parts.len()]).collect();
            let budget = Budget::new(Duration::from_secs(60));
            let mut parser = Parser::new(source.as_bytes(), 0, &budget);
            while parser.item().is_some() {}
        }
    }
}
