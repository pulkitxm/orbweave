use std::collections::HashMap;
use std::rc::Rc;

use super::annotations::Form;
use super::document::Document;
use super::encoding::document_char;
use super::font::{Font, Glyph};
use super::glyphs::push_clean;
use super::layout::{Layout, Note, OUTPUT_LIMIT, Place, Point};
use super::object::{Dict, Object, Stream};
use super::pages::Page;
use super::parser::{Item, Parser};

const MAX_FORMS: usize = 12;
const MAX_STATES: usize = 256;
const MAX_OPERANDS: usize = 1 << 10;
const MAX_ACTUAL: usize = 1 << 16;
const MAX_FONT_WEIGHT: usize = 1 << 20;
const MAX_FONTS: usize = 1 << 12;
const GLYPH_WORK: usize = 16;
const MAX_GAPPED: usize = 2;
const CLOSED_SPACE: f64 = 0.05;
const THOUSANDTH: f64 = 0.001;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Matrix(pub(super) [f64; 6]);

impl Matrix {
    pub(super) const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn moved(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub(super) fn read(operands: &[Object]) -> Option<Self> {
        let mut values = [0.0; 6];
        let start = operands.len().checked_sub(6)?;
        for (value, operand) in values.iter_mut().zip(&operands[start..]) {
            *value = operand.number()?;
        }
        Some(Self(values))
    }

    fn then(self, next: Self) -> Self {
        let ([a, b, c, d, e, f], [na, nb, nc, nd, ne, nf]) = (self.0, next.0);
        Self([a * na + b * nc, a * nb + b * nd, c * na + d * nc, c * nb + d * nd, e * na + f * nc + ne, e * nb + f * nd + nf])
    }

    pub(super) fn apply(self, x: f64, y: f64) -> Point {
        let [a, b, c, d, e, f] = self.0;
        Point { x: a * x + c * y + e, y: b * x + d * y + f }
    }
}

#[derive(Clone)]
struct State {
    transform: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    letter: f64,
    word: f64,
    stretch: f64,
    leading: f64,
    rise: f64,
}

#[derive(PartialEq, Eq, Hash)]
enum FontKey {
    Shared(u32),
    Own(usize, Vec<u8>),
}

#[derive(Default)]
pub(super) struct Fonts {
    held: HashMap<FontKey, Rc<Font>>,
    weight: usize,
    runs: usize,
}

struct Actual {
    level: usize,
    text: String,
}

pub(super) struct Reader<'d> {
    document: &'d Document<'d>,
    fonts: &'d mut Fonts,
    layout: Layout,
    level: usize,
    actual: Option<Actual>,
    open: Vec<u32>,
}

struct Text {
    matrix: Matrix,
    line: Matrix,
}

impl Text {
    fn next_line(&mut self, x: f64, y: f64) {
        self.line = Matrix::moved(x, y).then(self.line);
        self.matrix = self.line;
    }
}

fn unit(point: Point) -> (Point, f64) {
    let length = point.x.hypot(point.y);
    if length > 0.0 { (Point { x: point.x / length, y: point.y / length }, length) } else { (Point { x: 1.0, y: 0.0 }, 0.0) }
}

pub(super) fn decoded_text(bytes: &[u8]) -> String {
    let bytes = &bytes[..bytes.len().min(MAX_ACTUAL)];
    match bytes {
        [0xfe, 0xff, rest @ ..] => char::decode_utf16(rest.as_chunks().0.iter().copied().map(u16::from_be_bytes)).flatten().collect(),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|byte| document_char(*byte)).collect(),
    }
}

fn text_string(bytes: &[u8]) -> String {
    let mut clean = String::new();
    decoded_text(bytes).chars().for_each(|ch| push_clean(&mut clean, ch));
    clean
}

pub(super) fn page_text(document: &Document<'_>, fonts: &mut Fonts, page: &Page) -> String {
    let mut data = Vec::new();
    let contents = document.get(&page.dict, b"Contents");
    for part in contents.array().unwrap_or(std::slice::from_ref(contents.as_ref())) {
        let decoded = document.resolve(part).stream().and_then(|stream| document.decoded(stream));
        if data.len() + decoded.as_ref().map_or(0, Vec::len) > document.budget.stream_limit() {
            document.budget.exhaust();
            break;
        }
        data.extend(decoded.unwrap_or_default());
        data.push(b'\n');
    }
    let mut reader = Reader { document, fonts, layout: Layout::default(), level: 0, actual: None, open: Vec::new() };
    reader.run(&data, &page.resources, State::new(Matrix::IDENTITY));
    let page_layout = std::mem::take(&mut reader.layout);
    let notes = reader.notes(&page.dict);
    page_layout.finish(notes, document.budget)
}

impl State {
    fn new(transform: Matrix) -> Self {
        Self { transform, font: None, size: 0.0, letter: 0.0, word: 0.0, stretch: 1.0, leading: 0.0, rise: 0.0 }
    }
}

impl Reader<'_> {
    fn notes(&mut self, page: &Dict) -> Vec<Note> {
        let mut notes = Vec::new();
        let list = self.document.get(page, b"Annots");
        let Some(list) = list.array().filter(|list| !list.is_empty()) else { return notes };
        let form = Form::load(self.document);
        let mut length = 0;
        for source in list {
            if self.document.budget.exhausted() || length > OUTPUT_LIMIT {
                break;
            }
            let Some(annotation) = form.annotation(self.document, source) else { continue };
            (self.level, self.actual) = (0, None);
            if let Some((stream, matrix)) = &annotation.drawn {
                self.draw_form(stream, &form.resources, &State::new(*matrix));
            }
            if self.layout.is_empty() {
                annotation.written.iter().for_each(|written| self.layout.glyph(&written.text, written.place));
            }
            let note = std::mem::take(&mut self.layout).into_note();
            length += note.len();
            if note.len() > 0 {
                notes.push(note);
            }
        }
        notes
    }

    fn run(&mut self, data: &[u8], resources: &Dict, mut state: State) {
        self.fonts.runs += 1;
        let run = self.fonts.runs;
        let mut parser = Parser::operators(data, self.document.budget);
        let mut operands: Vec<Object> = Vec::new();
        let mut states: Vec<State> = Vec::new();
        let mut unsaved = 0usize;
        let mut text = Text { matrix: Matrix::IDENTITY, line: Matrix::IDENTITY };
        while let Some(item) = parser.item() {
            let operator = match item {
                Item::Value(value) => {
                    if operands.len() >= MAX_OPERANDS {
                        operands.clear();
                    }
                    operands.push(value);
                    continue;
                }
                Item::Keyword(operator) => operator,
            };
            let number = |back: usize| operands.len().checked_sub(back).and_then(|at| operands.get(at)?.number());
            let last = operands.last();
            match operator {
                b"q" if states.len() < MAX_STATES => states.push(state.clone()),
                b"q" => unsaved += 1,
                b"Q" if unsaved > 0 => unsaved -= 1,
                b"Q" => state = states.pop().unwrap_or(state),
                b"cm" => {
                    if let Some(matrix) = Matrix::read(&operands) {
                        state.transform = matrix.then(state.transform);
                    }
                }
                b"BT" => text = Text { matrix: Matrix::IDENTITY, line: Matrix::IDENTITY },
                b"Tf" => {
                    if let [.., Object::Name(name), size] = operands.as_slice() {
                        state.font = self.font(resources, name, run);
                        state.size = size.number().unwrap_or(0.0);
                    }
                }
                b"Tc" => state.letter = number(1).unwrap_or(0.0),
                b"Tw" => state.word = number(1).unwrap_or(0.0),
                b"Tz" => state.stretch = number(1).unwrap_or(100.0) / 100.0,
                b"TL" => state.leading = number(1).unwrap_or(0.0),
                b"Ts" => state.rise = number(1).unwrap_or(0.0),
                b"Td" | b"TD" => {
                    if let (Some(x), Some(y)) = (number(2), number(1)) {
                        if operator == b"TD" {
                            state.leading = -y;
                        }
                        text.next_line(x, y);
                    }
                }
                b"Tm" => {
                    if let Some(matrix) = Matrix::read(&operands) {
                        text = Text { matrix, line: matrix };
                    }
                }
                b"T*" => text.next_line(0.0, -state.leading),
                b"Tj" => self.show(last, &state, &mut text),
                b"TJ" => self.show(last, &state, &mut text),
                b"'" => {
                    text.next_line(0.0, -state.leading);
                    self.show(last, &state, &mut text);
                }
                b"\"" => {
                    state.word = number(3).unwrap_or(state.word);
                    state.letter = number(2).unwrap_or(state.letter);
                    text.next_line(0.0, -state.leading);
                    self.show(last, &state, &mut text);
                }
                b"Do" => {
                    if let Some(name) = last.and_then(Object::name) {
                        self.draw(resources, name, &state);
                    }
                }
                b"BMC" => self.level += 1,
                b"BDC" => {
                    self.level += 1;
                    if self.actual.is_none() {
                        self.actual = last.and_then(|properties| self.actual_text(resources, properties));
                    }
                }
                b"EMC" => {
                    self.level = self.level.saturating_sub(1);
                    if self.actual.as_ref().is_some_and(|actual| self.level < actual.level) {
                        self.actual = None;
                    }
                }
                b"ID" => parser.skip_image(),
                _ => {}
            }
            operands.clear();
            if self.layout.full() {
                break;
            }
        }
    }

    fn actual_text(&self, resources: &Dict, properties: &Object) -> Option<Actual> {
        let listed;
        let properties = match properties {
            Object::Name(name) => {
                let all = self.document.get(resources, b"Properties");
                listed = self.document.get(all.dict()?, name).into_owned();
                &listed
            }
            own => own,
        };
        let text = self.document.get(properties.dict()?, b"ActualText");
        Some(Actual { level: self.level, text: text_string(text.text()?) })
    }

    fn font(&mut self, resources: &Dict, name: &[u8], run: usize) -> Option<Rc<Font>> {
        let own = FontKey::Own(run, name.to_vec());
        if let Some(font) = self.fonts.held.get(&own) {
            return Some(font.clone());
        }
        let all = self.document.get(resources, b"Font");
        let source = self.document.find(all.dict()?, name);
        let shared = match source {
            Object::Reference(number) => self.fonts.held.get(&FontKey::Shared(*number)).cloned(),
            _ => None,
        };
        let font = match shared {
            Some(font) => font,
            None => {
                let font = Rc::new(Font::load(self.document, self.document.resolve(source).dict()?));
                self.fonts.weight += font.weight();
                if let Object::Reference(number) = source {
                    self.fonts.held.insert(FontKey::Shared(*number), font.clone());
                }
                font
            }
        };
        if self.fonts.weight > MAX_FONT_WEIGHT || self.fonts.held.len() > MAX_FONTS {
            self.fonts.held.clear();
            self.fonts.weight = font.weight();
        }
        self.fonts.held.insert(own, font.clone());
        Some(font)
    }

    fn draw(&mut self, resources: &Dict, name: &[u8], state: &State) {
        let all = self.document.get(resources, b"XObject");
        let Some(source) = all.dict().map(|all| self.document.find(all, name)) else { return };
        let number = match source {
            Object::Reference(number) => *number,
            _ => return,
        };
        if self.open.len() >= MAX_FORMS || self.open.contains(&number) {
            return;
        }
        let object = self.document.resolve(source);
        let Some(form) = object.stream() else { return };
        if self.document.get(&form.dict, b"Subtype").name() != Some(b"Form") {
            return;
        }
        self.open.push(number);
        self.draw_form(form, resources, state);
        self.open.pop();
    }

    fn draw_form(&mut self, form: &Stream, resources: &Dict, state: &State) {
        let Some(data) = self.document.decoded(form) else { return };
        let mut state = state.clone();
        if let Some(matrix) = self.document.get(&form.dict, b"Matrix").array().and_then(Matrix::read) {
            state.transform = matrix.then(state.transform);
        }
        let own = self.document.get(&form.dict, b"Resources");
        self.run(&data, own.dict().filter(|own| !own.0.is_empty()).unwrap_or(resources), state);
    }

    fn show(&mut self, operand: Option<&Object>, state: &State, text: &mut Text) {
        let items = match operand {
            Some(Object::Array(items)) => items.as_slice(),
            Some(item) => std::slice::from_ref(item),
            None => return,
        };
        let Some(font) = &state.font else { return };
        for item in items {
            if let Some(bytes) = item.text() {
                if !self.document.budget.spend(bytes.len() * GLYPH_WORK) || self.layout.full() {
                    return;
                }
                let spread = font.glyphs(bytes) > MAX_GAPPED;
                font.show(bytes, |glyph| self.place(&glyph, font.vertical(), spread, state, text));
            } else if let Some(adjustment) = item.number() {
                let shift = -adjustment * THOUSANDTH * state.size;
                let (x, y) = if font.vertical() { (0.0, shift) } else { (shift * state.stretch, 0.0) };
                text.matrix = Matrix::moved(x, y).then(text.matrix);
            }
        }
    }

    fn place(&mut self, glyph: &Glyph<'_>, vertical: bool, spread: bool, state: &State, text: &mut Text) {
        let advance = glyph.advance * state.size + state.letter + if glyph.space { state.word } else { 0.0 };
        let (x, y) = if vertical { (0.0, advance) } else { (advance * state.stretch, 0.0) };
        let full = text.matrix.then(state.transform);
        let [a, b, c, d, ..] = full.0;
        let wide = state.size * state.stretch;
        let (across, em) = unit(Point { x: a * wide, y: b * wide });
        let (down, height) = unit(Point { x: -c * state.size, y: -d * state.size });
        let (direction, em, height) = if vertical { (down, height, em) } else { (across, em, height) };
        let reach = if spread { 1.0 } else { 1.0 - state.letter / advance };
        let reach = if reach.is_finite() { reach } else { 1.0 };
        let end = full.apply(x * reach, y * reach + state.rise);
        let place = Place { start: full.apply(0.0, state.rise), end, direction, em, height };
        text.matrix = Matrix::moved(x, y).then(text.matrix);
        match &mut self.actual {
            Some(actual) => {
                let own = std::mem::take(&mut actual.text);
                self.layout.glyph(&own, place);
            }
            None => {
                let closed = glyph.space && glyph.advance > 0.0 && advance / state.size < CLOSED_SPACE;
                self.layout.glyph(if closed { "" } else { glyph.text }, place);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Builder, FONT, stream};
    use super::super::tests::read;

    fn page(content: &str) -> String {
        let mut builder = Builder::default();
        let root = builder.pages(FONT, &[content.to_owned()]);
        read(&builder.classic(root, "")).unwrap_or_default()
    }

    #[test]
    fn every_way_to_move_and_show_text_is_read() {
        for (content, text) in [
            ("BT /F1 10 Tf 72 700 Td (one) Tj 0 -12 Td (two) Tj ET", "one\ntwo"),
            ("BT /F1 10 Tf 0 -12 TD (one) Tj T* (two) Tj ET", "one\ntwo"),
            ("BT /F1 10 Tf 12 TL (one) Tj (two) ' 0 0 (three) \" ET", "one\ntwo\nthree"),
            ("BT /F1 10 Tf 1 0 0 1 72 700 Tm (one) Tj 1 0 0 1 100 700 Tm (two) Tj ET", "one two"),
            ("BT /F1 10 Tf [(Wo) 40 (rd) -300 (gap) -20 (s)] TJ ET", "Word gaps"),
            ("BT /F1 10 Tf 5 Tc (wide) Tj ET", "wide"),
            ("BT /F1 10 Tf (flo) Tj 2.5 Tc (wf) Tj 0 Tc 23.06 0 Td (ox) Tj ET", "flow fox"),
            ("BT /F1 10 Tf -2.7 Tw (n o) Tj 0 Tw ( w) Tj ET", "no w"),
            ("BT /F1 1 Tf 10 0 0 10 72 700 Tm (big) Tj 1.7 0 Td (ger) Tj ET", "big ger"),
            ("BT /F1 10 Tf 50 Tz (ab) Tj 5.6 0 Td (cd) Tj 8 0 Td (ef) Tj ET", "abcd ef"),
            ("BT /F1 10 Tf (x) Tj 4 Ts (2) Tj 0 Ts (y) Tj ET", "x2y"),
            ("q 2 0 0 2 0 0 cm BT /F1 10 Tf (a) Tj ET Q BT /F1 10 Tf 0 -40 Td (b) Tj ET", "a\nb"),
            ("BT /F1 10 Tf 0 1 -1 0 300 300 Tm (up) Tj 0 -12 Td (side) Tj ET", "up\nside"),
        ] {
            assert_eq!(page(content), text, "{content}");
        }
    }

    #[test]
    fn inline_images_are_skipped() {
        let content = "BT /F1 10 Tf (a) Tj ET BI /W 2 /H 1 ID \u{1}(EI\u{2} EI \u{3}xx( EI BT /F1 10 Tf 0 -20 Td (b) Tj ET";
        assert_eq!(page(content), "a\nb");
    }

    #[test]
    fn actual_text_replaces_the_shown_glyphs() {
        let content = "BT /F1 10 Tf (a) Tj /Span << /ActualText (real) >> BDC (xx) Tj /P BMC (y) Tj EMC EMC (b) Tj ET";
        assert_eq!(page(content), "arealb");
        let content = "BT /F1 10 Tf /Span << /ActualText <FEFF00E900660069> >> BDC (xx) Tj EMC ET";
        assert_eq!(page(content), "éfi");
    }

    fn with_forms(content: &str, forms: &[(&str, &str)]) -> Option<String> {
        let mut builder = Builder::default();
        let root = builder.pages(FONT, &[content.to_owned()]);
        let names: String = (0..forms.len()).map(|index| format!("/X{index} {} 0 R ", 6 + index)).collect();
        let resources = format!("<< /Font << /F1 3 0 R >> /XObject << {names} >> >>");
        builder.set(4, format!("<< /Type /Page /Resources {resources} /Contents 5 0 R >>").into());
        for (dict, form) in forms {
            builder.object(stream(&format!("/Subtype /Form {dict}"), form.as_bytes()));
        }
        read(&builder.classic(root, ""))
    }

    #[test]
    fn forms_are_drawn_in_place() {
        let forms = [
            ("/Matrix [1 0 0 1 0 -50]", "BT /F1 10 Tf (inner) Tj ET /X1 Do"),
            ("/Resources << /Font << /G 3 0 R >> >>", "BT /G 10 Tf 0 -20 Td (deep) Tj ET"),
        ];
        let read = with_forms("BT /F1 10 Tf (first) Tj ET /X0 Do BT 0 -90 Td /F1 10 Tf (last) Tj ET", &forms);
        assert_eq!(read.as_deref(), Some("first\ninner\ndeep\nlast"));
    }

    #[test]
    fn forms_that_draw_themselves_end() {
        let forms = [("", "BT /F1 10 Tf (x) Tj ET /X0 Do /X1 Do"), ("", "/X0 Do")];
        assert_eq!(with_forms("/X0 Do", &forms).as_deref(), Some("x"));
    }
}
