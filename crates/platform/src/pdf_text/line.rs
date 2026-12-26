use std::ops::Range;

pub(super) const WORD_GAP: f64 = 0.15;
const PARALLEL: f64 = 0.9;
const LINE_TOP: f64 = 0.7;
const SHARED_ROW: f64 = 0.4;
pub(super) const REPEATED: usize = 64;
const LETTER_GAP: f64 = 0.05;
const LETTER_GAPS_VARY: f64 = 0.2;
const SPACED_LETTERS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Point {
    pub(super) x: f64,
    pub(super) y: f64,
}

impl Point {
    pub(super) fn to(self, other: Self) -> Self {
        Self { x: other.x - self.x, y: other.y - self.y }
    }

    pub(super) fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    pub(super) fn length(self) -> f64 {
        self.x.hypot(self.y)
    }

    pub(super) fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    pub(super) start: Point,
    pub(super) end: Point,
    pub(super) direction: Point,
    pub(super) em: f64,
    pub(super) height: f64,
}

pub(super) struct Spacer {
    from: f64,
    to: f64,
    blank: bool,
}

pub(super) struct Piece {
    pub(super) text: usize,
    pub(super) from: f64,
    pub(super) to: f64,
}

#[derive(Default)]
pub(super) struct Line {
    pub(super) text: String,
    pub(super) pieces: Vec<Piece>,
    pub(super) spacers: Vec<Spacer>,
    pub(super) origin: Point,
    pub(super) direction: Point,
    pub(super) from: f64,
    pub(super) to: f64,
    pub(super) em: f64,
    pub(super) height: f64,
    pub(super) right_to_left: usize,
    pub(super) left_to_right: usize,
}

pub(super) fn right_to_left(ch: char) -> bool {
    matches!(ch, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}') && !ch.is_numeric()
}

fn left_to_right(ch: char) -> bool {
    ch.is_alphanumeric() && !right_to_left(ch)
}

fn left_to_right_letter(ch: char) -> bool {
    ch.is_alphabetic() && !right_to_left(ch)
}

fn is_mark(text: &str) -> bool {
    text.chars()
        .all(|ch| matches!(ch, '\u{591}'..='\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6ed}'))
}

impl Line {
    pub(super) fn span(&self, place: &Place) -> (f64, f64) {
        let (start, end) = (self.direction.dot(place.start), self.direction.dot(place.end));
        (start.min(end), start.max(end))
    }

    pub(super) fn push(&mut self, text: &str, place: &Place) {
        if self.pieces.is_empty() {
            (self.origin, self.direction) = (place.start, place.direction);
            (self.from, self.to) = (f64::INFINITY, f64::NEG_INFINITY);
        }
        self.em = self.em.max(place.em);
        self.height = self.height.max(place.height);
        let (from, to) = self.span(place);
        (self.from, self.to) = (self.from.min(from), self.to.max(to));
        self.pieces.push(Piece { text: self.text.len(), from, to });
        self.text.push_str(text);
        self.right_to_left += usize::from(text.chars().any(right_to_left));
        self.left_to_right += usize::from(text.chars().any(left_to_right_letter));
    }

    pub(super) fn space(&mut self, place: &Place, blank: bool) {
        if !self.pieces.is_empty() {
            let (from, to) = self.span(place);
            self.spacers.push(Spacer { from, to, blank });
        }
    }

    pub(super) fn has_blank_at(&self, from: f64, near: f64) -> bool {
        self.spacers.iter().rev().take(REPEATED).any(|spacer| spacer.blank && (spacer.from - from).abs() < near)
    }

    pub(super) fn piece_text(&self, index: usize) -> &str {
        let end = self.pieces.get(index + 1).map_or(self.text.len(), |next| next.text);
        self.pieces.get(index).and_then(|piece| self.text.get(piece.text..end)).unwrap_or_default().trim_end_matches(' ')
    }

    pub(super) fn above(&self, other: &Self) -> Option<f64> {
        (self.direction.dot(other.direction) > PARALLEL).then(|| other.direction.cross(other.origin.to(self.origin)))
    }

    pub(super) fn gap(&self, other: &Self) -> f64 {
        (self.from - other.to).max(other.from - self.to).max(0.0)
    }

    pub(super) fn shares_row(&self, other: &Self) -> bool {
        let Some(above) = self.above(other) else { return false };
        let (own, others) = (self.height * LINE_TOP, other.height * LINE_TOP);
        let shared = (above + own).min(others) - above.max(0.0);
        shared >= SHARED_ROW * own.min(others) && shared > 0.0
    }

    pub(super) fn covers(&self, other: &Self) -> bool {
        let under = |piece: &Piece| piece.from < other.to && piece.to > other.from;
        self.pieces.iter().enumerate().any(|(index, piece)| under(piece) && self.piece_text(index).contains(char::is_alphanumeric))
    }

    pub(super) fn absorb(&mut self, other: Self) {
        let mixed = self.right_to_left + other.right_to_left > 0;
        let starts_word = |piece: &Piece| self.text[..piece.text].is_empty() || self.text[..piece.text].ends_with(' ');
        let next = if mixed { None } else { self.pieces.iter().position(|piece| piece.from > other.from && starts_word(piece)) };
        let index = next.unwrap_or(self.pieces.len());
        let at = match next {
            Some(next) => {
                let at = self.pieces[next].text;
                self.text.insert_str(at, &format!("{} ", other.text));
                at
            }
            None => {
                self.text.push(' ');
                self.text.push_str(&other.text);
                self.text.len() - other.text.len()
            }
        };
        for piece in &mut self.pieces[index..] {
            piece.text += other.text.len() + 1;
        }
        self.pieces.splice(index..index, other.pieces.into_iter().map(|piece| Piece { text: at + piece.text, ..piece }));
        self.spacers.extend(other.spacers);
        (self.from, self.to) = (self.from.min(other.from), self.to.max(other.to));
        (self.em, self.height) = (self.em.max(other.em), self.height.max(other.height));
        self.right_to_left += other.right_to_left;
        self.left_to_right += other.left_to_right;
    }

    fn placed(&self) -> Vec<(f64, f64, &str)> {
        let texts = self.pieces.iter().enumerate().map(|(index, piece)| (piece.from, piece.to, self.piece_text(index)));
        let spacers = self.spacers.iter().map(|spacer| match spacer.blank {
            true => (spacer.from, spacer.from, " "),
            false => (spacer.from, spacer.to, ""),
        });
        let mut placed: Vec<(f64, f64, &str)> = texts.chain(spacers).collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        placed
    }

    fn visual(&self) -> Vec<String> {
        let mut pieces: Vec<String> = Vec::new();
        let mut end = f64::INFINITY;
        for (from, to, text) in self.placed() {
            let blank = from - end > WORD_GAP * self.em || text == " ";
            if blank && pieces.last().is_some_and(|last| last != " ") {
                pieces.push(" ".into());
            }
            end = if end.is_finite() { end.max(to) } else { to };
            match pieces.last_mut() {
                _ if text == " " => {}
                Some(base) if is_mark(text) => base.push_str(text),
                _ => pieces.push(text.into()),
            }
        }
        pieces
    }

    fn reads_right_to_left(&self, pieces: &[String]) -> bool {
        let ends = |piece: Option<&String>| piece.is_some_and(|piece| matches!(piece.as_str(), "." | "!" | "?" | "\u{61f}"));
        match (ends(pieces.first()), ends(pieces.last())) {
            (true, false) => true,
            (false, true) => false,
            _ => self.right_to_left >= self.left_to_right,
        }
    }

    pub(super) fn finish(mut self, out: &mut String) {
        if self.right_to_left == 0 {
            self.close_letters();
            out.push_str(&self.text);
            return;
        }
        let mut pieces = self.visual();
        if self.reads_right_to_left(&pieces) {
            pieces.reverse();
            turn_numbers_and_words(&mut pieces);
        } else {
            for run in runs(&pieces, right_to_left, left_to_right_letter) {
                pieces[run.clone()].reverse();
                turn_numbers_and_words(&mut pieces[run]);
            }
        }
        pieces.iter().for_each(|piece| out.push_str(piece));
    }

    fn close_letters(&mut self) {
        let gaps = self.letter_gaps();
        let closed = |gap: &f64| (LETTER_GAP..=1.0).contains(gap);
        let mut found = None;
        let mut start = 0;
        while start + SPACED_LETTERS <= gaps.len() + 1 {
            let (mut low, mut high) = (f64::INFINITY, 0f64);
            let fits = |gap: &&f64| {
                (low, high) = (low.min(**gap), high.max(**gap));
                closed(gap) && high - low <= LETTER_GAPS_VARY
            };
            let length = gaps[start..].iter().take_while(fits).count();
            if length + 1 >= SPACED_LETTERS && gaps[start..start + length].iter().any(|gap| *gap > WORD_GAP) {
                found = Some(gaps[start]);
                break;
            }
            start += length.max(1);
        }
        let Some(usual) = found else { return };
        let mut kept = String::with_capacity(self.text.len());
        for (index, gap) in std::iter::once(&f64::INFINITY).chain(&gaps).enumerate() {
            let end = self.pieces.get(index + 1).map_or(self.text.len(), |next| next.text);
            if closed(gap) && (gap - usual).abs() <= LETTER_GAPS_VARY && kept.ends_with(' ') {
                kept.pop();
            }
            kept.push_str(self.text.get(self.pieces[index].text..end).unwrap_or_default());
        }
        self.text = kept;
    }

    fn letter_gaps(&self) -> Vec<f64> {
        let letter = |index: usize| {
            let mut chars = self.piece_text(index).chars();
            chars.next().is_some_and(char::is_alphabetic) && chars.next().is_none()
        };
        let mut blanks = self.spacers.iter().filter(|spacer| spacer.blank).map(|spacer| spacer.from).peekable();
        let pairs = self.pieces.windows(2).enumerate();
        let gaps = pairs.map(|(index, pair)| {
            let mut blank = false;
            while blanks.next_if(|from| *from <= pair[1].from).is_some_and(|from| from >= pair[0].from) {
                blank = true;
            }
            if blank || !letter(index) || !letter(index + 1) { f64::INFINITY } else { (pair[1].from - pair[0].to) / self.em }
        });
        gaps.collect()
    }

    pub(super) fn cut(mut self, index: usize) -> (Self, Self) {
        let at = self.pieces.get(index).map_or(self.text.len(), |piece| piece.text);
        let mut pieces = self.pieces.split_off(index);
        let text = self.text.split_off(at);
        pieces.iter_mut().for_each(|piece| piece.text -= at);
        let from = pieces.first().map_or(self.to, |piece| piece.from);
        let (spacers, own) = std::mem::take(&mut self.spacers).into_iter().partition(|spacer| spacer.from >= from);
        let along = from - self.direction.dot(self.origin);
        let origin = Point { x: self.origin.x + self.direction.x * along, y: self.origin.y + self.direction.y * along };
        let to = pieces.iter().fold(from, |to, piece| to.max(piece.to));
        let letters = pieces.len();
        let right = Self { text, pieces, spacers, origin, from, to, left_to_right: letters, right_to_left: 0, ..self };
        let to = self.pieces.iter().fold(self.from, |to, piece| to.max(piece.to));
        self.text.truncate(self.text.trim_end_matches(' ').len());
        let left = Self { spacers: own, to, ..self };
        (left, right)
    }
}

fn joins_a_number(piece: &str) -> bool {
    matches!(piece, "%" | "\u{2030}" | "\u{66a}" | "$" | "€" | "£" | "¥" | "°" | "#")
}

fn turn_numbers_and_words(pieces: &mut [String]) {
    for run in runs(pieces, left_to_right, right_to_left) {
        let number = |index: Option<&String>| index.is_some_and(|piece| piece.chars().all(char::is_numeric));
        let (mut start, mut end) = (run.start, run.end);
        if start > 0 && number(pieces.get(start)) && joins_a_number(&pieces[start - 1]) {
            start -= 1;
        }
        if number(pieces.get(end - 1)) && pieces.get(end).is_some_and(|piece| joins_a_number(piece)) {
            end += 1;
        }
        pieces[start..end].reverse();
    }
}

fn runs(pieces: &[String], inside: fn(char) -> bool, outside: fn(char) -> bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < pieces.len() {
        if !pieces[at].chars().any(inside) {
            at += 1;
            continue;
        }
        let rest = &pieces[at..];
        let limit = rest.iter().position(|piece| piece.chars().any(outside)).unwrap_or(rest.len());
        let length = rest[..limit].iter().rposition(|piece| piece.chars().any(inside)).map_or(1, |last| last + 1);
        found.push(at..at + length);
        at += length;
    }
    found
}
