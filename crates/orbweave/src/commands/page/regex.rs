const MAX_PATTERN: usize = 512;
const MAX_PROGRAM: usize = 4096;
const MAX_REPEAT: u32 = 100;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Char(char),
    Any,
    Class(Vec<(char, char)>, bool),
    Start,
    End,
    Group(Vec<Vec<Node>>),
    Repeat(Box<Node>, u32, Option<u32>),
}

#[derive(Debug, Clone, PartialEq)]
enum Op {
    Char(char),
    Any,
    Class(Vec<(char, char)>, bool),
    Start,
    End,
    Split(usize, usize),
    Jump(usize),
    Match,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Regex {
    program: Vec<Op>,
    fold: bool,
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

fn class_escape(c: char) -> Option<(Vec<(char, char)>, bool)> {
    let digits = vec![('0', '9')];
    let word = vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];
    let space = vec![(' ', ' '), ('\t', '\t'), ('\n', '\n'), ('\r', '\r'), ('\u{0b}', '\u{0c}')];
    match c {
        'd' => Some((digits, false)),
        'D' => Some((digits, true)),
        'w' => Some((word, false)),
        'W' => Some((word, true)),
        's' => Some((space, false)),
        'S' => Some((space, true)),
        _ => None,
    }
}

fn literal_escape(c: char) -> char {
    match c {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        other => other,
    }
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn alternation(&mut self, depth: usize) -> Result<Vec<Vec<Node>>, String> {
        if depth > 32 {
            return Err("the pattern nests too deeply".into());
        }
        let mut branches = vec![self.sequence(depth)?];
        while self.peek() == Some('|') {
            self.at += 1;
            branches.push(self.sequence(depth)?);
        }
        Ok(branches)
    }

    fn sequence(&mut self, depth: usize) -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom(depth)?;
            nodes.push(self.repeat(atom)?);
        }
        Ok(nodes)
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect::<String>().parse().ok()
    }

    fn repeat(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => {
                let save = self.at;
                self.at += 1;
                let Some(min) = self.number() else {
                    self.at = save;
                    return Ok(atom);
                };
                let max = if self.peek() == Some(',') {
                    self.at += 1;
                    if self.peek() == Some('}') { None } else { Some(self.number().ok_or("bad repeat count")?) }
                } else {
                    Some(min)
                };
                if self.peek() != Some('}') {
                    return Err("unclosed repeat count".into());
                }
                if min > MAX_REPEAT || max.is_some_and(|max| max > MAX_REPEAT || max < min) {
                    return Err("repeat count out of range".into());
                }
                (min, max)
            }
            _ => return Ok(atom),
        };
        if matches!(atom, Node::Start | Node::End) {
            return Err("nothing to repeat".into());
        }
        self.at += 1;
        if self.peek() == Some('?') {
            self.at += 1;
        }
        Ok(Node::Repeat(Box::new(atom), min, max))
    }

    fn atom(&mut self, depth: usize) -> Result<Node, String> {
        match self.next().ok_or("unexpected end")? {
            '.' => Ok(Node::Any),
            '^' => Ok(Node::Start),
            '$' => Ok(Node::End),
            '(' => {
                if self.chars.get(self.at..self.at + 2) == Some(&['?', ':'][..]) {
                    self.at += 2;
                }
                let branches = self.alternation(depth + 1)?;
                if self.next() != Some(')') {
                    return Err("unclosed group".into());
                }
                Ok(Node::Group(branches))
            }
            '[' => self.class(),
            '\\' => {
                let c = self.next().ok_or("trailing backslash")?;
                Ok(match class_escape(c) {
                    Some((ranges, negated)) => Node::Class(ranges, negated),
                    None => Node::Char(literal_escape(c)),
                })
            }
            '*' | '+' | '?' => Err("nothing to repeat".into()),
            c => Ok(Node::Char(c)),
        }
    }

    fn class(&mut self) -> Result<Node, String> {
        let negated = self.peek() == Some('^');
        if negated {
            self.at += 1;
        }
        let mut ranges = Vec::new();
        let mut first = true;
        loop {
            let c = self.next().ok_or("unclosed character class")?;
            if c == ']' && !first {
                break;
            }
            first = false;
            let low = if c == '\\' {
                let escaped = self.next().ok_or("trailing backslash")?;
                if let Some((more, false)) = class_escape(escaped) {
                    ranges.extend(more);
                    continue;
                }
                literal_escape(escaped)
            } else {
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.at + 1).is_some_and(|next| *next != ']') {
                self.at += 1;
                let high = match self.next().ok_or("unclosed character class")? {
                    '\\' => literal_escape(self.next().ok_or("trailing backslash")?),
                    other => other,
                };
                if high < low {
                    return Err("character range out of order".into());
                }
                ranges.push((low, high));
            } else {
                ranges.push((low, low));
            }
        }
        Ok(Node::Class(ranges, negated))
    }
}

fn emit(node: &Node, program: &mut Vec<Op>) -> Result<(), String> {
    if program.len() > MAX_PROGRAM {
        return Err("the pattern is too large".into());
    }
    match node {
        Node::Char(c) => program.push(Op::Char(*c)),
        Node::Any => program.push(Op::Any),
        Node::Class(ranges, negated) => program.push(Op::Class(ranges.clone(), *negated)),
        Node::Start => program.push(Op::Start),
        Node::End => program.push(Op::End),
        Node::Group(branches) => emit_branches(branches, program)?,
        Node::Repeat(inner, min, max) => {
            for _ in 0..*min {
                let before = program.len();
                emit(inner, program)?;
                if program.len() == before {
                    break;
                }
            }
            match max {
                None => {
                    let split = program.len();
                    program.push(Op::Split(0, 0));
                    emit(inner, program)?;
                    program.push(Op::Jump(split));
                    program[split] = Op::Split(split + 1, program.len());
                }
                Some(max) => {
                    let mut holes = Vec::new();
                    for _ in *min..*max {
                        holes.push(program.len());
                        program.push(Op::Split(0, 0));
                        emit(inner, program)?;
                    }
                    let end = program.len();
                    for hole in holes {
                        program[hole] = Op::Split(hole + 1, end);
                    }
                }
            }
        }
    }
    Ok(())
}

fn emit_branches(branches: &[Vec<Node>], program: &mut Vec<Op>) -> Result<(), String> {
    let mut jumps = Vec::new();
    for (index, branch) in branches.iter().enumerate() {
        let last = index + 1 == branches.len();
        let split = program.len();
        if !last {
            program.push(Op::Split(0, 0));
        }
        for node in branch {
            emit(node, program)?;
        }
        if !last {
            jumps.push(program.len());
            program.push(Op::Jump(0));
            program[split] = Op::Split(split + 1, program.len());
        }
    }
    let end = program.len();
    for jump in jumps {
        program[jump] = Op::Jump(end);
    }
    Ok(())
}

fn fold(c: char, on: bool) -> char {
    if on { c.to_lowercase().next().unwrap_or(c) } else { c }
}

impl Regex {
    pub fn new(pattern: &str, ignore_case: bool) -> Result<Regex, String> {
        if pattern.chars().count() > MAX_PATTERN {
            return Err("the pattern is too long".into());
        }
        let mut parser = Parser { chars: pattern.chars().collect(), at: 0 };
        let branches = parser.alternation(0)?;
        if parser.at != parser.chars.len() {
            return Err("unmatched )".into());
        }
        let mut program = Vec::new();
        emit_branches(&branches, &mut program)?;
        program.push(Op::Match);
        if program.len() > MAX_PROGRAM {
            return Err("the pattern is too large".into());
        }
        Ok(Regex { program, fold: ignore_case })
    }

    fn add(&self, list: &mut Vec<usize>, seen: &mut [bool], pc: usize, at: usize, len: usize) {
        if seen[pc] {
            return;
        }
        seen[pc] = true;
        match &self.program[pc] {
            Op::Jump(to) => self.add(list, seen, *to, at, len),
            Op::Split(a, b) => {
                self.add(list, seen, *a, at, len);
                self.add(list, seen, *b, at, len);
            }
            Op::Start if at == 0 => self.add(list, seen, pc + 1, at, len),
            Op::End if at == len => self.add(list, seen, pc + 1, at, len),
            Op::Start | Op::End => {}
            _ => list.push(pc),
        }
    }

    fn accepts(&self, op: &Op, c: char) -> bool {
        let c = fold(c, self.fold);
        match op {
            Op::Char(want) => fold(*want, self.fold) == c,
            Op::Any => c != '\n',
            Op::Class(ranges, negated) => {
                let hit = ranges.iter().any(|(low, high)| {
                    (*low..=*high).contains(&c) || (self.fold && c.to_uppercase().any(|upper| (*low..=*high).contains(&upper)))
                });
                hit != *negated
            }
            _ => false,
        }
    }

    pub fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let mut current = Vec::new();
        let mut seen = vec![false; self.program.len()];
        for at in 0..=len {
            seen.iter_mut().for_each(|flag| *flag = false);
            for pc in &current {
                seen[*pc] = true;
            }
            let mut threads = std::mem::take(&mut current);
            let mut fresh = Vec::new();
            self.add(&mut fresh, &mut seen, 0, at, len);
            threads.extend(fresh);
            if threads.iter().any(|pc| self.program[*pc] == Op::Match) {
                return true;
            }
            let Some(c) = chars.get(at).copied() else {
                break;
            };
            seen.iter_mut().for_each(|flag| *flag = false);
            let mut next = Vec::new();
            for pc in threads {
                if self.accepts(&self.program[pc], c) {
                    self.add(&mut next, &mut seen, pc + 1, at + 1, len);
                }
            }
            current = next;
        }
        current.iter().any(|pc| self.program[*pc] == Op::Match)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        Regex::new(pattern, false).unwrap().is_match(text)
    }

    #[test]
    fn literals_classes_and_anchors() {
        assert!(matches("box", "Inbox (3) - mail"));
        assert!(!matches("^inbox", "Mail inbox"));
        assert!(matches("^Mail", "Mail inbox"));
        assert!(matches("box$", "Mail inbox"));
        assert!(!matches("box$", "boxes"));
        assert!(matches("\\(\\d+\\)", "Inbox (12)"));
        assert!(!matches("\\(\\d+\\)", "Inbox ()"));
        assert!(matches("[A-Z][a-z]+ \\w+", "Pull requests"));
        assert!(matches("[^0-9]", "12a"));
        assert!(!matches("^[^0-9]+$", "12a"));
    }

    #[test]
    fn alternation_groups_and_repeats() {
        assert!(matches("^(Pull|Merge) requests?$", "Pull requests"));
        assert!(matches("^(Pull|Merge) requests?$", "Merge request"));
        assert!(!matches("^(Pull|Merge) requests?$", "Push requests"));
        assert!(matches("^a{2,3}$", "aaa"));
        assert!(!matches("^a{2,3}$", "aaaa"));
        assert!(matches("^a{2,}$", "aaaaaa"));
        assert!(matches("x.*y", "x then y"));
        assert!(matches("(?:ab)+c", "ababc"));
        assert!(matches("", "anything"));
    }

    #[test]
    fn case_folding_is_optional() {
        assert!(!matches("inbox", "INBOX"));
        assert!(Regex::new("inbox", true).unwrap().is_match("INBOX"));
        assert!(Regex::new("[a-c]x", true).unwrap().is_match("BX"));
        assert!(Regex::new("\\D", true).unwrap().is_match("A"));
    }

    #[test]
    fn bad_patterns_are_errors() {
        for bad in ["(", "a)", "[a", "*a", "a{3,1}", "a{500}", "\\", "^*"] {
            assert!(Regex::new(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn hostile_patterns_run_in_linear_time() {
        let started = std::time::Instant::now();
        let text = "a".repeat(2000);
        assert!(!matches("(a+)+b", &text));
        assert!(!matches("(a|aa)*c", &text));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
