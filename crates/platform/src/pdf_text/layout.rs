const SAME_DIRECTION: f64 = 0.7;
const LINE_SHIFT: f64 = 0.5;
const WORD_GAP: f64 = 0.15;
const MAX_LINE: usize = 1 << 16;
const STEP_BACK: f64 = -1.0;

pub(super) const OUTPUT_LIMIT: usize = 16 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Point {
    pub(super) x: f64,
    pub(super) y: f64,
}

impl Point {
    fn to(self, other: Self) -> Self {
        Self { x: other.x - self.x, y: other.y - self.y }
    }

    fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    fn cross(self, other: Self) -> f64 {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Break {
    #[default]
    None,
    Space,
    Line,
}

struct Piece {
    text: usize,
    from: f64,
    to: f64,
}

#[derive(Default)]
struct Line {
    text: String,
    pieces: Vec<Piece>,
    blanks: Vec<f64>,
    direction: Point,
    em: f64,
    right_to_left: usize,
    left_to_right: usize,
}

#[derive(Default)]
pub(super) struct Layout {
    out: String,
    line: Line,
    last: Option<Place>,
    pending: Break,
}

fn right_to_left(ch: char) -> bool {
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
    fn span(&self, place: &Place) -> (f64, f64) {
        let (start, end) = (self.direction.dot(place.start), self.direction.dot(place.end));
        (start.min(end), start.max(end))
    }

    fn push(&mut self, text: &str, place: &Place) {
        if self.pieces.is_empty() {
            self.direction = place.direction;
        }
        self.em = self.em.max(place.em);
        let (from, to) = self.span(place);
        self.pieces.push(Piece { text: self.text.len(), from, to });
        self.text.push_str(text);
        self.right_to_left += usize::from(text.chars().any(right_to_left));
        self.left_to_right += usize::from(text.chars().any(left_to_right_letter));
    }

    fn blank(&mut self, place: &Place) {
        if !self.pieces.is_empty() {
            let (from, _) = self.span(place);
            self.blanks.push(from);
        }
    }

    fn placed(&self) -> Vec<(f64, f64, &str)> {
        let ends = self.pieces.iter().skip(1).map(|piece| piece.text).chain([self.text.len()]);
        let texts = self.pieces.iter().zip(ends).filter_map(|(piece, end)| {
            let text = self.text.get(piece.text..end)?.trim_end_matches(' ');
            Some((piece.from, piece.to, text))
        });
        let mut placed: Vec<(f64, f64, &str)> = texts.chain(self.blanks.iter().map(|from| (*from, *from, " "))).collect();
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

    fn finish(self, out: &mut String) {
        if self.right_to_left == 0 {
            out.push_str(&self.text);
            return;
        }
        let mut pieces = self.visual();
        if self.right_to_left >= self.left_to_right {
            pieces.reverse();
            turn_runs(&mut pieces, left_to_right, right_to_left);
        } else {
            turn_runs(&mut pieces, right_to_left, left_to_right_letter);
        }
        pieces.iter().for_each(|piece| out.push_str(piece));
    }
}

fn turn_runs(pieces: &mut [String], inside: fn(char) -> bool, outside: fn(char) -> bool) {
    let mut at = 0;
    while at < pieces.len() {
        if !pieces[at].chars().any(inside) {
            at += 1;
            continue;
        }
        let rest = &pieces[at..];
        let limit = rest.iter().position(|piece| piece.chars().any(outside)).unwrap_or(rest.len());
        let length = rest[..limit].iter().rposition(|piece| piece.chars().any(inside)).map_or(1, |last| last + 1);
        pieces[at..at + length].reverse();
        at += length;
    }
}

impl Layout {
    pub(super) fn full(&self) -> bool {
        self.out.len() + self.line.text.len() > OUTPUT_LIMIT
    }

    fn gap(&self, last: &Place, next: &Place, turned: bool) -> Break {
        let step = last.end.to(next.start);
        let (along, across) = (last.direction.dot(step), last.direction.cross(step));
        let em = last.em.max(next.em);
        if last.direction.dot(next.direction) < SAME_DIRECTION || across.abs() > LINE_SHIFT * last.height.max(next.height) {
            return Break::Line;
        }
        if along > WORD_GAP * em {
            Break::Space
        } else if along < STEP_BACK * em && !turned && self.line.right_to_left == 0 {
            Break::Line
        } else {
            Break::None
        }
    }

    pub(super) fn glyph(&mut self, text: &str, place: Place) {
        if let Some(last) = self.last.replace(place) {
            self.pending = self.pending.max(self.gap(&last, &place, text.chars().any(right_to_left)));
        }
        if self.line.pieces.len() + self.line.blanks.len() >= MAX_LINE {
            self.pending = Break::Line;
        }
        if text.trim_matches(' ').is_empty() {
            if !text.is_empty() {
                if self.pending != Break::Line {
                    self.line.blank(&place);
                }
                self.pending = self.pending.max(Break::Space);
            }
            return;
        }
        match std::mem::take(&mut self.pending) {
            Break::Line => self.end_line(),
            Break::Space if !self.line.text.is_empty() => self.line.text.push(' '),
            _ => {}
        }
        self.line.push(text, &place);
    }

    fn end_line(&mut self) {
        let line = std::mem::take(&mut self.line);
        if line.text.is_empty() {
            return;
        }
        if !self.out.is_empty() {
            self.out.push('\n');
        }
        let start = self.out.len();
        line.finish(&mut self.out);
        let end = self.out.trim_end_matches(' ').len().max(start);
        self.out.truncate(end);
    }

    pub(super) fn finish(mut self) -> String {
        self.end_line();
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f64, y: f64, width: f64) -> Place {
        Place { start: Point { x, y }, end: Point { x: x + width, y }, direction: Point { x: 1.0, y: 0.0 }, em: 10.0, height: 10.0 }
    }

    fn read(glyphs: &[(&str, f64, f64)]) -> String {
        let mut layout = Layout::default();
        for (text, x, y) in glyphs {
            layout.glyph(text, place(*x, *y, 5.0));
        }
        layout.finish()
    }

    #[test]
    fn gaps_become_spaces_and_shifts_become_lines() {
        assert_eq!(read(&[("a", 0.0, 0.0), ("b", 5.5, 0.0), ("c", 13.0, 0.0), ("d", 0.0, -12.0)]), "ab c\nd");
        assert_eq!(read(&[("x", 0.0, 0.0), ("2", 5.0, 4.0), ("y", 10.0, 0.0)]), "x2y");
        assert_eq!(read(&[("a", 50.0, 0.0), ("b", 0.0, 0.0)]), "a\nb");
    }

    #[test]
    fn spaces_are_never_doubled_or_left_at_the_ends() {
        assert_eq!(read(&[(" ", 0.0, 0.0), ("a", 5.0, 0.0), (" ", 10.0, 0.0), ("b", 20.0, 0.0), (" ", 25.0, 0.0)]), "a b");
        assert_eq!(read(&[("a", 0.0, 0.0), (" ", 5.0, 0.0), ("b", 0.0, -12.0)]), "a\nb");
        assert_eq!(read(&[(" ", 0.0, 0.0)]), "");
    }

    #[test]
    fn glyphs_without_text_keep_the_breaks_around_them() {
        assert_eq!(read(&[("a", 0.0, 0.0), ("", 0.0, -12.0), ("b", 5.0, -12.0)]), "a\nb");
        assert_eq!(read(&[("a", 0.0, 0.0), ("", 5.0, 0.0), ("b", 10.0, 0.0)]), "ab");
    }

    #[test]
    fn turned_text_reads_along_its_own_direction() {
        let mut layout = Layout::default();
        for (text, x, y) in [("a", 0.0, 0.0), ("b", 0.0, 5.0), ("c", 0.0, 15.0), ("d", 12.0, 0.0)] {
            let place = Place { end: Point { x, y: y + 5.0 }, direction: Point { x: 0.0, y: 1.0 }, ..place(x, y, 0.0) };
            layout.glyph(text, place);
        }
        layout.glyph("e", place(0.0, 0.0, 5.0));
        assert_eq!(layout.finish(), "ab c\nd\ne");
    }

    #[test]
    fn right_to_left_text_is_put_in_reading_order() {
        let visual = [("1", 0.0, 0.0), ("2", 5.0, 0.0), ("ג", 15.0, 0.0), ("ב", 20.0, 0.0), ("א", 25.0, 0.0)];
        assert_eq!(read(&visual), "אבג 12");
        let runs = [("ג", 5.0, 0.0), ("ד", 0.0, 0.0), ("1", 15.0, 0.0), ("2", 20.0, 0.0), ("א", 35.0, 0.0), ("ב", 30.0, 0.0)];
        assert_eq!(read(&runs), "אב 12 גד");
        let marked = [("ב", 0.0, 0.0), ("\u{5b0}", 7.0, 0.0), ("א", 5.0, 0.0)];
        assert_eq!(read(&marked), "א\u{5b0}ב");
        let logical = [("א", 25.0, 0.0), ("ב", 20.0, 0.0), ("ג", 10.0, 0.0)];
        assert_eq!(read(&logical), "אב ג");
        let mixed = [("a", 0.0, 0.0), ("b", 5.0, 0.0), ("c", 10.0, 0.0), ("ב", 20.0, 0.0), ("א", 25.0, 0.0)];
        assert_eq!(read(&mixed), "abc אב");
    }

    #[test]
    fn impossible_positions_keep_the_text() {
        assert_eq!(read(&[("a", f64::NAN, 0.0), ("b", f64::INFINITY, f64::NEG_INFINITY), ("c", 0.0, 0.0)]).replace(['\n', ' '], ""), "abc");
    }
}
