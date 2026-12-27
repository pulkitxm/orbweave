pub(super) const HOST_START: &str = "^[^:]+://+([^:/]+\\.)?";
pub(super) const HOST_END: &str = "[/:]";
const SEPARATOR: &str = "[^a-zA-Z0-9_.%-]";
const MAX_VARIANTS: usize = 32;
const MAX_ATOMS: usize = 200;
const MAX_CLASS: usize = 512;
const MAX_HOST: usize = 253;
const MAX_LOOSE_RUN: usize = 12;
const SCHEME: [&str; 4] = ["h", "t", "t", "p"];

pub(super) const UNSUPPORTED_REGEX: &str = "regular expression the engine cannot run";
pub(super) const NOT_ASCII: &str = "address outside ASCII";
const EMPTY: &str = "empty address";

pub(super) fn escape(out: &mut String, c: char) {
    if ".?+*()[]{}\\$^|".contains(c) {
        out.push('\\');
    }
    out.push(c);
}

pub(super) fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    text.chars().for_each(|c| escape(&mut out, c));
    out
}

pub(super) fn is_regex(pattern: &str) -> bool {
    pattern.len() > 1 && pattern.starts_with('/') && pattern.ends_with('/')
}

pub(super) fn is_host(host: &str) -> bool {
    (1..=MAX_HOST).contains(&host.len())
        && !host.starts_with(['.', '-'])
        && !host.ends_with('.')
        && host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

pub(super) fn whole_host(pattern: &str) -> Option<&str> {
    pattern.strip_prefix("||").and_then(|rest| rest.strip_suffix(['^', '/'])).filter(|host| is_host(host))
}

pub fn address_filters(pattern: &str) -> Result<Vec<String>, &'static str> {
    if !pattern.is_ascii() {
        return Err(NOT_ASCII);
    }
    if is_regex(pattern) {
        return regex_filters(&pattern[1..pattern.len() - 1]);
    }
    if let Some(host) = whole_host(pattern) {
        return Ok(vec![format!("{HOST_START}{}{HOST_END}", escaped(host))]);
    }
    let (start, body) = if let Some(rest) = pattern.strip_prefix("||") {
        (HOST_START, rest)
    } else if let Some(rest) = pattern.strip_prefix('|') {
        ("^", rest)
    } else {
        ("", pattern)
    };
    let (body, closed) = body.strip_suffix('|').map_or((body, false), |rest| (rest, true));
    let body = if start.is_empty() { body.trim_start_matches('*') } else { body };
    let body = if closed { body } else { body.trim_end_matches('*') };
    let (body, separated) = body.strip_suffix('^').map_or((body, false), |rest| (rest, true));
    if body.is_empty() {
        return Err(EMPTY);
    }
    let mut out = String::from(start);
    for c in body.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str(SEPARATOR),
            c if c.is_ascii_control() => return Err(EMPTY),
            c => escape(&mut out, c),
        }
    }
    Ok(match (separated, closed) {
        (false, false) => vec![out],
        (false, true) => vec![format!("{out}$")],
        (true, false) => vec![format!("{out}{SEPARATOR}"), format!("{out}$")],
        (true, true) => vec![format!("{out}{SEPARATOR}$"), format!("{out}$")],
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Repeat {
    Once,
    Optional,
    Any,
    Some,
}

#[derive(Clone)]
struct Atom {
    text: String,
    repeat: Repeat,
}

type Variant = Vec<Atom>;

struct Reader<'a> {
    source: &'a [u8],
    at: usize,
}

fn regex_filters(source: &str) -> Result<Vec<String>, &'static str> {
    let mut reader = Reader { source: source.as_bytes(), at: 0 };
    let variants = reader.alternatives(0)?;
    if reader.at != reader.source.len() {
        return Err(UNSUPPORTED_REGEX);
    }
    let mut out: Vec<String> = Vec::new();
    for variant in variants {
        let filter = write(&variant)?;
        if !out.contains(&filter) {
            out.push(filter);
        }
    }
    Ok(out)
}

fn loose_run(atoms: &[Atom]) -> bool {
    let mut floating = atoms.first().is_none_or(|atom| atom.text != "^");
    let mut run = 0;
    for atom in atoms {
        let wide = atom.text == "." || atom.text.starts_with("[^");
        run = if wide && matches!(atom.repeat, Repeat::Once | Repeat::Optional) { run + 1 } else { 0 };
        if floating && run > MAX_LOOSE_RUN {
            return true;
        }
        floating |= matches!(atom.repeat, Repeat::Any | Repeat::Some);
    }
    false
}

fn write(variant: &[Atom]) -> Result<String, &'static str> {
    let any = |atom: &&Atom| atom.text == "." && atom.repeat == Repeat::Any;
    let empty = |atom: &Atom| matches!(atom.repeat, Repeat::Optional | Repeat::Any) || matches!(atom.text.as_str(), "^" | "$");
    let mut atoms = variant;
    if atoms.first().is_some_and(|atom| atom.text == "^") && atoms.get(1).as_ref().is_some_and(any) {
        atoms = &atoms[1..];
    }
    while atoms.first().as_ref().is_some_and(any) {
        atoms = &atoms[1..];
    }
    while atoms.last().as_ref().is_some_and(any) {
        atoms = &atoms[..atoms.len() - 1];
    }
    if atoms.is_empty() || atoms.len() > MAX_ATOMS || atoms.iter().all(empty) {
        return Err(UNSUPPORTED_REGEX);
    }
    let mut out = String::new();
    let started: Variant;
    if loose_run(atoms) {
        if !atoms.iter().map(|atom| atom.text.as_str()).take(SCHEME.len()).eq(SCHEME) {
            return Err(UNSUPPORTED_REGEX);
        }
        started = [&[Atom { text: "^".to_owned(), repeat: Repeat::Once }], atoms].concat();
        if loose_run(&started) {
            return Err(UNSUPPORTED_REGEX);
        }
        atoms = &started;
    }
    for (index, atom) in atoms.iter().enumerate() {
        let misplaced = (atom.text == "^" && index > 0) || (atom.text == "$" && index + 1 < atoms.len());
        if misplaced || (matches!(atom.text.as_str(), "^" | "$") && atom.repeat != Repeat::Once) {
            return Err(UNSUPPORTED_REGEX);
        }
        out.push_str(&atom.text);
        out.push_str(match atom.repeat {
            Repeat::Once => "",
            Repeat::Optional => "?",
            Repeat::Any => "*",
            Repeat::Some => "+",
        });
    }
    Ok(out)
}

fn joined(mut left: Vec<Variant>, right: &[Variant]) -> Result<Vec<Variant>, &'static str> {
    let longest = |variants: &[Variant]| variants.iter().map(Vec::len).max().unwrap_or(0);
    if left.len() * right.len() > MAX_VARIANTS || longest(&left) + longest(right) > MAX_ATOMS {
        return Err(UNSUPPORTED_REGEX);
    }
    if let [end] = right {
        left.iter_mut().for_each(|start| start.extend_from_slice(end));
        return Ok(left);
    }
    Ok(left.iter().flat_map(|start| right.iter().map(move |end| [start.as_slice(), end.as_slice()].concat())).collect())
}

fn shorthand(name: u8) -> Option<&'static str> {
    Some(match name {
        b'd' => "[0-9]",
        b'D' => "[^0-9]",
        b'w' => "[a-zA-Z0-9_]",
        b'W' => "[^a-zA-Z0-9_]",
        _ => return None,
    })
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.source.get(self.at).copied()
    }

    fn take(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.source[self.at..].starts_with(text.as_bytes());
        if found {
            self.at += text.len();
        }
        found
    }

    fn alternatives(&mut self, depth: usize) -> Result<Vec<Variant>, &'static str> {
        if depth > 8 {
            return Err(UNSUPPORTED_REGEX);
        }
        let mut all = Vec::new();
        loop {
            all.extend(self.sequence(depth)?);
            if all.len() > MAX_VARIANTS {
                return Err(UNSUPPORTED_REGEX);
            }
            if !self.eat("|") {
                return Ok(all);
            }
        }
    }

    fn sequence(&mut self, depth: usize) -> Result<Vec<Variant>, &'static str> {
        let mut variants: Vec<Variant> = vec![Vec::new()];
        while let Some(byte) = self.peek().filter(|byte| !matches!(byte, b'|' | b')')) {
            self.at += 1;
            let piece = match byte {
                b'(' => {
                    if !self.eat("?:") && self.peek() == Some(b'?') {
                        return Err(UNSUPPORTED_REGEX);
                    }
                    let inner = self.alternatives(depth + 1)?;
                    if !self.eat(")") {
                        return Err(UNSUPPORTED_REGEX);
                    }
                    inner
                }
                b'[' => vec![vec![self.class()?]],
                b'\\' => vec![vec![self.escape()?]],
                b'.' | b'^' | b'$' => vec![vec![Atom { text: (byte as char).to_string(), repeat: Repeat::Once }]],
                b'*' | b'+' | b'?' | b'{' | b'}' | b']' => return Err(UNSUPPORTED_REGEX),
                byte if byte.is_ascii_control() => return Err(UNSUPPORTED_REGEX),
                byte => vec![vec![Atom { text: escaped(&(byte as char).to_string()), repeat: Repeat::Once }]],
            };
            let piece = self.repeated(piece)?;
            variants = joined(variants, &piece)?;
        }
        Ok(variants)
    }

    fn escape(&mut self) -> Result<Atom, &'static str> {
        let name = self.take().ok_or(UNSUPPORTED_REGEX)?;
        let text = match shorthand(name) {
            Some(class) => class.to_owned(),
            None if name.is_ascii_alphanumeric() => return Err(UNSUPPORTED_REGEX),
            None => escaped(&(name as char).to_string()),
        };
        Ok(Atom { text, repeat: Repeat::Once })
    }

    fn class(&mut self) -> Result<Atom, &'static str> {
        let mut text = String::from("[");
        if self.eat("^") {
            text.push('^');
        }
        let start = self.at;
        loop {
            let byte = self.take().ok_or(UNSUPPORTED_REGEX)?;
            match byte {
                b']' if self.at > start + 1 => break,
                b']' | b'[' => {
                    text.push('\\');
                    text.push(byte as char);
                }
                b'\\' => {
                    let name = self.take().ok_or(UNSUPPORTED_REGEX)?;
                    match shorthand(name).filter(|_| name.is_ascii_lowercase()) {
                        Some(class) => text.push_str(&class[1..class.len() - 1]),
                        None if name.is_ascii_alphanumeric() => return Err(UNSUPPORTED_REGEX),
                        None => {
                            text.push('\\');
                            text.push(name as char);
                        }
                    }
                }
                byte => text.push(byte as char),
            }
            if text.len() > MAX_CLASS {
                return Err(UNSUPPORTED_REGEX);
            }
        }
        text.push(']');
        Ok(Atom { text, repeat: Repeat::Once })
    }

    fn repeated(&mut self, piece: Vec<Variant>) -> Result<Vec<Variant>, &'static str> {
        let (least, most) = match self.peek() {
            Some(b'?') => (0, Some(1)),
            Some(b'*') => (0, None),
            Some(b'+') => (1, None),
            Some(b'{') => {
                let rest = &self.source[self.at + 1..];
                let length = rest.iter().position(|byte| *byte == b'}').ok_or(UNSUPPORTED_REGEX)?;
                let text = std::str::from_utf8(&rest[..length]).map_err(|_| UNSUPPORTED_REGEX)?;
                self.at += length + 1;
                let number = |text: &str| text.parse::<usize>().ok().filter(|count| *count <= MAX_ATOMS).ok_or(UNSUPPORTED_REGEX);
                match text.split_once(',') {
                    None => (number(text)?, Some(number(text)?)),
                    Some((least, "")) => (number(least)?, None),
                    Some((least, most)) => (number(least)?, Some(number(most)?)),
                }
            }
            _ => return Ok(piece),
        };
        self.at += 1;
        self.eat("?");
        if most.is_some_and(|most| most < least) {
            return Err(UNSUPPORTED_REGEX);
        }
        if let [variant] = piece.as_slice()
            && let [atom] = variant.as_slice()
            && atom.repeat == Repeat::Once
        {
            let copies = |repeat: Repeat, count: usize| std::iter::repeat_n(Atom { text: atom.text.clone(), repeat }, count);
            let out: Variant = match (least, most) {
                (1, None) => copies(Repeat::Some, 1).collect(),
                (least, None) => copies(Repeat::Once, least).chain(copies(Repeat::Any, 1)).collect(),
                (least, Some(most)) => copies(Repeat::Once, least).chain(copies(Repeat::Optional, most - least)).collect(),
            };
            return Ok(vec![out]);
        }
        let most = most.ok_or(UNSUPPORTED_REGEX)?;
        let mut all: Vec<Variant> = Vec::new();
        let mut repeated: Vec<Variant> = vec![Vec::new()];
        for count in 0..=most {
            if count >= least {
                all.extend(repeated.iter().cloned());
            }
            if count < most {
                repeated = joined(repeated, &piece)?;
            }
            if all.len() > MAX_VARIANTS {
                return Err(UNSUPPORTED_REGEX);
            }
        }
        Ok(all)
    }
}
