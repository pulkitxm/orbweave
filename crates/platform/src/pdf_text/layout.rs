use super::budget::Budget;
use super::columns::split_columns;
use super::line::{Line, REPEATED, WORD_GAP, right_to_left};
pub(super) use super::line::{Place, Point};

const SAME_DIRECTION: f64 = 0.7;
const LINE_SHIFT: f64 = 0.5;
const MAX_LINE: usize = 1 << 16;
const STEP_BACK: f64 = -1.0;
const MAX_KEPT: usize = 1 << 20;
const LEVEL: f64 = 0.35;
const NEAR_LABEL: f64 = 4.0;
const SAME_PLACE: f64 = 0.1;
const SAME_LEVEL: f64 = 0.2;

pub(super) const OUTPUT_LIMIT: usize = if cfg!(test) { 1 << 20 } else { 16 << 20 };

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Break {
    #[default]
    None,
    Space,
    Line,
}

#[derive(Default)]
pub(super) struct Layout {
    out: String,
    lines: Vec<Line>,
    kept: usize,
    length: usize,
    line: Line,
    last: Option<Place>,
    pending: Break,
}

pub(super) struct Note {
    lines: Vec<Line>,
    length: usize,
}

impl Note {
    pub(super) fn len(&self) -> usize {
        self.length
    }

    fn from(&self) -> f64 {
        self.lines.first().map_or(0.0, |line| line.from)
    }
}

fn row_of(lines: &[Line], first: &Line) -> Option<usize> {
    let beside = |line: &Line| {
        let gap = line.gap(first);
        let leads = if line.right_to_left > line.left_to_right { line.to >= first.to } else { line.from <= first.from };
        line.shares_row(first) && (leads || gap <= NEAR_LABEL * first.em) && !line.covers(first)
    };
    let rows = lines.iter().enumerate().filter(|(_, line)| beside(line));
    rows.min_by(|(_, a), (_, b)| a.gap(first).total_cmp(&b.gap(first))).map(|(index, _)| index)
}

fn index_below(lines: &[Line], first: &Line) -> usize {
    let distance = |line: &Line, side: f64| {
        let above = (line.above(first)? + LEVEL * line.height) * side;
        (above >= 0.0).then(|| above + 2.0 * line.gap(first))
    };
    let nearest = |side: f64| {
        let found = lines.iter().enumerate().filter_map(|(index, line)| Some((index, distance(line, side)?)));
        found.min_by(|(_, a), (_, b)| a.total_cmp(b)).map(|(index, _)| index)
    };
    nearest(1.0).map(|index| index + 1).or_else(|| nearest(-1.0)).unwrap_or(lines.len())
}

fn insert(lines: &mut Vec<Line>, note: Note) {
    let mut rest = note.lines.into_iter();
    let Some(first) = rest.next() else { return };
    let after = match row_of(lines, &first) {
        Some(row) => {
            lines[row].absorb(first);
            row + 1
        }
        None => {
            let index = index_below(lines, &first);
            lines.insert(index, first);
            index + 1
        }
    };
    lines.splice(after..after, rest);
}

impl Layout {
    pub(super) fn full(&self) -> bool {
        self.length + self.line.text.len() > OUTPUT_LIMIT
    }

    pub(super) fn is_empty(&self) -> bool {
        self.length == 0 && self.line.text.is_empty()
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

    fn drawn_again(&self, text: &str, place: &Place) -> bool {
        let Some(last) = &self.last else { return false };
        if last.direction.dot(last.end.to(place.start)) >= 0.0 {
            return false;
        }
        let near = SAME_PLACE * place.em;
        let from = self.line.span(place).0;
        if self.line.direction.cross(last.start.to(place.start)).abs() > SAME_LEVEL * place.em {
            return false;
        }
        if text.trim_matches(' ').is_empty() {
            return self.line.has_blank_at(from, near);
        }
        let count = self.line.pieces.len();
        (count.saturating_sub(REPEATED)..count)
            .any(|index| (self.line.pieces[index].from - from).abs() < near && self.line.piece_text(index) == text)
    }

    pub(super) fn glyph(&mut self, text: &str, place: Place) {
        if self.drawn_again(text, &place) {
            return;
        }
        if let Some(last) = self.last.replace(place) {
            self.pending = self.pending.max(self.gap(&last, &place, text.chars().any(right_to_left)));
        }
        if self.line.pieces.len() + self.line.spacers.len() >= MAX_LINE {
            self.pending = Break::Line;
        }
        if text.trim_matches(' ').is_empty() {
            if !text.is_empty() {
                if self.pending != Break::Line {
                    self.line.space(&place, true);
                }
                self.pending = self.pending.max(Break::Space);
            } else if self.pending != Break::Line {
                self.line.space(&place, false);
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
        let again = |last: &Line| last.text == line.text && last.origin.to(line.origin).length() < SAME_PLACE * line.em;
        if self.lines.last().is_some_and(again) {
            return;
        }
        self.length += line.text.len() + 1;
        self.kept += line.pieces.len() + line.spacers.len();
        self.lines.push(line);
        if self.kept > MAX_KEPT {
            self.write_lines();
        }
    }

    fn write_lines(&mut self) {
        self.kept = 0;
        for line in std::mem::take(&mut self.lines) {
            if !self.out.is_empty() {
                self.out.push('\n');
            }
            let start = self.out.len();
            line.finish(&mut self.out);
            let end = self.out.trim_end_matches(' ').len().max(start);
            self.out.truncate(end);
        }
    }

    pub(super) fn into_note(mut self) -> Note {
        self.end_line();
        Note { lines: self.lines, length: self.length }
    }

    pub(super) fn finish(mut self, mut notes: Vec<Note>, budget: &Budget) -> String {
        self.end_line();
        self.lines = split_columns(std::mem::take(&mut self.lines), 0);
        notes.sort_by(|a, b| a.from().total_cmp(&b.from()));
        for note in notes {
            if !budget.spend(self.lines.len() + self.kept) {
                break;
            }
            insert(&mut self.lines, note);
        }
        self.write_lines();
        self.out
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn place(x: f64, y: f64, width: f64) -> Place {
        Place { start: Point { x, y }, end: Point { x: x + width, y }, direction: Point { x: 1.0, y: 0.0 }, em: 10.0, height: 10.0 }
    }

    fn read(glyphs: &[(&str, f64, f64)]) -> String {
        let mut layout = Layout::default();
        for (text, x, y) in glyphs {
            layout.glyph(text, place(*x, *y, 5.0));
        }
        layout.finish(Vec::new(), &Budget::new(Duration::from_secs(60)))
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
    fn text_drawn_twice_to_look_bold_is_read_once() {
        assert_eq!(read(&[("a", 0.0, 0.0), ("a", 0.3, 0.0), ("a", 5.0, 0.0), ("b", 10.0, 0.0), ("b", 10.3, 0.0)]), "aab");
        assert_eq!(read(&[("a", 0.0, 0.0), ("b", 5.0, 0.0), ("a", 0.3, 0.0), ("b", 5.3, 0.0), ("c", 0.0, -12.0)]), "ab\nc");
        assert_eq!(read(&[("a", 0.0, 0.0), ("a", 0.0, -12.0)]), "a\na");
    }

    #[test]
    fn letters_set_far_apart_are_one_word() {
        let spaced = |text: &str, step: f64| {
            let glyphs: Vec<(String, f64)> = text.chars().enumerate().map(|(index, ch)| (ch.to_string(), index as f64 * step)).collect();
            read(&glyphs.iter().map(|(text, x)| (text.as_str(), *x, 0.0)).collect::<Vec<_>>())
        };
        assert_eq!(spaced("wide words here", 7.5), "wide words here");
        assert_eq!(spaced("a b c d e", 7.5), "a b c d e");
        assert_eq!(spaced("abcd", 7.5), "a b c d");
        assert_eq!(spaced("12345", 7.5), "1 2 3 4 5");
        assert_eq!(spaced("abcde", 25.0), "a b c d e");
    }

    #[test]
    fn shadows_with_spaces_are_read_once() {
        let once = [("a", 0.0), ("b", 5.0), (" ", 10.0), ("c", 15.0)];
        let twice: Vec<(&str, f64, f64)> =
            once.iter().map(|(text, x)| (*text, *x, 0.0)).chain(once.iter().map(|(text, x)| (*text, x + 0.5, 1.0))).collect();
        assert_eq!(read(&twice), "ab c");
    }

    #[test]
    fn numbers_and_signs_keep_their_order_in_right_to_left_text() {
        let line = |text: &str| {
            let glyphs: Vec<(String, f64)> = text.chars().enumerate().map(|(index, ch)| (ch.to_string(), index as f64 * 5.0)).collect();
            read(&glyphs.iter().map(|(text, x)| (text.as_str(), *x, 0.0)).collect::<Vec<_>>())
        };
        assert_eq!(line("בא 12.5% דג"), "גד 12.5% אב");
        assert_eq!(line("abcde בא 25 דג"), "abcde גד 25 אב");
        assert_eq!(line("בא abcdef דג."), "אב abcdef גד.");
        assert_eq!(line(".בא abcdef דג"), "גד abcdef אב.");
    }

    #[test]
    fn glyphs_without_text_leave_no_gap_in_right_to_left_text() {
        assert_eq!(read(&[("ב", 0.0, 0.0), ("", 5.0, 0.0), ("א", 10.0, 0.0)]), "אב");
        assert_eq!(read(&[("ב", 0.0, 0.0), ("א", 10.0, 0.0)]), "א ב");
    }

    #[test]
    fn turned_text_reads_along_its_own_direction() {
        let mut layout = Layout::default();
        for (text, x, y) in [("a", 0.0, 0.0), ("b", 0.0, 5.0), ("c", 0.0, 15.0), ("d", 12.0, 0.0)] {
            let place = Place { end: Point { x, y: y + 5.0 }, direction: Point { x: 0.0, y: 1.0 }, ..place(x, y, 0.0) };
            layout.glyph(text, place);
        }
        layout.glyph("e", place(0.0, 0.0, 5.0));
        assert_eq!(layout.finish(Vec::new(), &Budget::new(Duration::from_secs(60))), "ab c\nd\ne");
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
