use super::content::{Matrix, decoded_text};
use super::document::Document;
use super::glyphs::push_clean;
use super::layout::{Place, Point};
use super::object::{Dict, Object, Stream};

const HIDDEN: i64 = 1 << 1;
const NO_VIEW: i64 = 1 << 5;
const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const RADIO: i64 = 1 << 15;
const PUSH_BUTTON: i64 = 1 << 16;
const MAX_PARENTS: usize = 32;
const MAX_ROWS: usize = 1 << 12;
const LARGEST_SIZE: f64 = 12.0;
const SIZE_OF_BOX: f64 = 0.7;
const CAPITALS: f64 = 0.7;
const ROW: f64 = 1.2;
const INSET: f64 = 2.0;
const LETTER: f64 = 0.5;

pub(super) struct Form {
    pub(super) resources: Dict,
    rebuild: bool,
}

#[derive(Debug, Clone, Copy)]
struct Area {
    left: f64,
    bottom: f64,
    right: f64,
    top: f64,
}

pub(super) struct Written {
    pub(super) text: String,
    pub(super) place: Place,
}

pub(super) struct Annotation {
    pub(super) drawn: Option<(Stream, Matrix)>,
    pub(super) written: Vec<Written>,
}

impl Area {
    fn around(points: [Point; 4]) -> Self {
        let first = Self { left: points[0].x, bottom: points[0].y, right: points[0].x, top: points[0].y };
        points.iter().fold(first, |area, point| Self {
            left: area.left.min(point.x),
            bottom: area.bottom.min(point.y),
            right: area.right.max(point.x),
            top: area.top.max(point.y),
        })
    }

    fn read(document: &Document<'_>, source: &Object, matrix: Matrix) -> Option<Self> {
        let mut sides = [0.0; 4];
        let source = source.array()?;
        for (side, value) in sides.iter_mut().zip(source.get(..4)?) {
            *side = document.resolve(value).number()?;
        }
        let [left, bottom, right, top] = sides;
        Some(Self::around([(left, bottom), (right, bottom), (right, top), (left, top)].map(|(x, y)| matrix.apply(x, y))))
    }

    fn width(&self) -> f64 {
        self.right - self.left
    }

    fn height(&self) -> f64 {
        self.top - self.bottom
    }

    fn onto(&self, target: &Self) -> Matrix {
        let scale = |from: f64, to: f64| if from > 0.0 { to / from } else { 1.0 };
        let (across, up) = (scale(self.width(), target.width()), scale(self.height(), target.height()));
        Matrix([across, 0.0, 0.0, up, target.left - self.left * across, target.bottom - self.bottom * up])
    }
}

impl Form {
    pub(super) fn load(document: &Document<'_>) -> Self {
        let root = document.root().unwrap_or_default();
        let form = document.get(&root, b"AcroForm");
        let empty = Dict::default();
        let form = form.dict().unwrap_or(&empty);
        Self {
            resources: document.get(form, b"DR").dict().cloned().unwrap_or_default(),
            rebuild: *document.get(form, b"NeedAppearances") == Object::Bool(true),
        }
    }

    pub(super) fn annotation(&self, document: &Document<'_>, source: &Object) -> Option<Annotation> {
        let source = document.resolve(source);
        let dict = source.dict()?;
        let kind = document.get(dict, b"Subtype");
        let kind = kind.name()?;
        let flags = document.get(dict, b"F").int().unwrap_or(0);
        if flags & (HIDDEN | NO_VIEW) != 0 || kind == b"Popup" {
            return None;
        }
        let area = Area::read(document, &document.get(dict, b"Rect"), Matrix::IDENTITY)?;
        if !(area.width() > 0.0 && area.height() > 0.0) {
            return None;
        }
        let field = (kind == b"Widget").then_some(Field { document, dict });
        let value = field.as_ref().and_then(Field::value);
        if self.rebuild
            && let Some(value) = &value
        {
            return Some(Annotation { drawn: None, written: field.as_ref()?.write(&area, value) });
        }
        let state = field.as_ref().and_then(Field::state);
        let mark = field.as_ref().and_then(|field| field.mark(state.as_deref()));
        if let Some(stream) = appearance(document, dict, state.as_deref()) {
            let matrix = document.get(&stream.dict, b"Matrix").array().and_then(Matrix::read).unwrap_or(Matrix::IDENTITY);
            let bounds = Area::read(document, &document.get(&stream.dict, b"BBox"), matrix).unwrap_or(area);
            let written = field.as_ref().zip(mark).map(|(field, mark)| field.write(&area, mark)).unwrap_or_default();
            return Some(Annotation { drawn: Some((stream, bounds.onto(&area))), written });
        }
        if !self.rebuild && document.get(dict, b"AP").dict().is_some_and(|dict| dict.has(b"N")) {
            return None;
        }
        let written = match &field {
            Some(field) => field.write(&area, &value.or_else(|| mark.map(str::to_owned)).or_else(|| field.caption())?),
            None if kind == b"FreeText" => Field { document, dict }.write(&area, &decoded_text(document.get(dict, b"Contents").text()?)),
            None => return None,
        };
        Some(Annotation { drawn: None, written })
    }
}

fn appearance(document: &Document<'_>, dict: &Dict, state: Option<&[u8]>) -> Option<Stream> {
    let all = document.get(dict, b"AP");
    let normal = document.get(all.dict()?, b"N");
    match normal.as_ref() {
        Object::Stream(stream) => Some(stream.clone()),
        Object::Dict(states) => document.get(states, state?).stream().cloned(),
        _ => None,
    }
}

struct Field<'f> {
    document: &'f Document<'f>,
    dict: &'f Dict,
}

impl Field<'_> {
    fn inherited(&self, key: &[u8]) -> Object {
        let mut parent = Object::Dict(self.dict.clone());
        for _ in 0..MAX_PARENTS {
            let Some(dict) = parent.dict() else { break };
            let found = self.document.get(dict, key).into_owned();
            if found != Object::Null {
                return found;
            }
            parent = self.document.get(dict, b"Parent").into_owned();
        }
        Object::Null
    }

    fn flags(&self) -> i64 {
        self.inherited(b"Ff").int().unwrap_or(0)
    }

    fn string(&self, source: &Object) -> Option<String> {
        match self.document.resolve(source).as_ref() {
            Object::Text(text) => Some(decoded_text(text)),
            Object::Stream(stream) => Some(decoded_text(&self.document.decoded(stream)?)),
            _ => None,
        }
    }

    fn value(&self) -> Option<String> {
        match self.inherited(b"FT").name()? {
            b"Tx" if self.flags() & PASSWORD == 0 => self.string(&self.inherited(b"V")),
            b"Ch" => {
                let chosen = self.inherited(b"V");
                let options = self.inherited(b"Opt");
                let options = options.array().unwrap_or_default();
                let shown: Vec<String> = chosen
                    .array()
                    .unwrap_or(std::slice::from_ref(&chosen))
                    .iter()
                    .take(MAX_ROWS)
                    .filter_map(|value| self.string(value))
                    .map(|value| self.option(options, &value).unwrap_or(value))
                    .collect();
                (!shown.is_empty()).then(|| shown.join("\n"))
            }
            _ => None,
        }
    }

    fn option(&self, options: &[Object], value: &str) -> Option<String> {
        options.iter().take(MAX_ROWS).find_map(|option| {
            let option = self.document.resolve(option);
            let [export, shown, ..] = option.array()? else { return None };
            self.string(export).filter(|export| export == value).and_then(|_| self.string(shown))
        })
    }

    fn state(&self) -> Option<Vec<u8>> {
        let own = self.document.get(self.dict, b"AS").name().map(<[u8]>::to_vec);
        own.or_else(|| self.inherited(b"V").name().map(<[u8]>::to_vec))
    }

    fn mark(&self, state: Option<&[u8]>) -> Option<&'static str> {
        let flags = self.flags();
        let checked = state.is_some_and(|state| state != b"Off");
        if !checked || flags & PUSH_BUTTON != 0 || self.inherited(b"FT").name() != Some(b"Btn") {
            return None;
        }
        Some(if flags & RADIO != 0 { "\u{25cf}" } else { "\u{2714}" })
    }

    fn look(&self, key: &[u8]) -> Object {
        self.document.get(self.dict, b"MK").dict().map_or(Object::Null, |look| self.document.get(look, key).into_owned())
    }

    fn caption(&self) -> Option<String> {
        if self.flags() & PUSH_BUTTON == 0 { None } else { self.string(&self.look(b"CA")) }
    }

    fn write(&self, area: &Area, text: &str) -> Vec<Written> {
        let (origin, along, across, width, height) = match self.look(b"R").int().unwrap_or(0).rem_euclid(360) {
            90 => ((area.right, area.bottom), (0.0, 1.0), (-1.0, 0.0), area.height(), area.width()),
            180 => ((area.right, area.top), (-1.0, 0.0), (0.0, -1.0), area.width(), area.height()),
            270 => ((area.left, area.top), (0.0, -1.0), (1.0, 0.0), area.height(), area.width()),
            _ => ((area.left, area.bottom), (1.0, 0.0), (0.0, 1.0), area.width(), area.height()),
        };
        let text = text.replace("\r\n", "\n");
        let rows: Vec<&str> = text.split(['\r', '\n']).take(MAX_ROWS).collect();
        let size = LARGEST_SIZE.min(height * SIZE_OF_BOX / rows.len() as f64);
        let top = rows.len() > 1 || self.flags() & MULTILINE != 0;
        let mut written = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            let mut clean = String::new();
            row.chars().for_each(|ch| push_clean(&mut clean, ch));
            let up = if top { height - size * (1.0 + ROW * index as f64) } else { (height - size * CAPITALS) / 2.0 };
            let length = (size * LETTER * clean.chars().count() as f64).min(width);
            let at = |right: f64| Point { x: origin.0 + along.0 * right + across.0 * up, y: origin.1 + along.1 * right + across.1 * up };
            let direction = Point { x: along.0, y: along.1 };
            written.push(Written {
                text: clean,
                place: Place { start: at(INSET), end: at(INSET + length), direction, em: size, height: size },
            });
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Builder, FONT, stream};
    use super::super::tests::read;

    fn page(content: &str, form: &str, notes: &[&str], extra: &[Vec<u8>]) -> Option<String> {
        let mut builder = Builder::default();
        let root = builder.pages(FONT, &[content.to_owned()]);
        builder.set(1, format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /DR << /Font << /F1 3 0 R >> >> {form} >> >>").into());
        let list = notes.join(" ");
        builder.set(4, format!("<< /Type /Page /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R /Annots [{list}] >>").into());
        for object in extra {
            builder.object(object.clone());
        }
        read(&builder.classic(root, ""))
    }

    fn look(text: &str) -> Vec<u8> {
        stream("/Subtype /Form /BBox [0 0 100 20]", format!("/Tx BMC q BT /F1 12 Tf 2 5 Td ({text}) Tj ET Q EMC").as_bytes())
    }

    const LABELS: &str = "BT /F1 12 Tf 50 700 Td (Name:) Tj 200 0 Td (City:) Tj -200 -40 Td (After) Tj ET";
    const NAME: &str = "/Subtype /Widget /FT /Tx /Rect [100 695 200 715]";
    const CITY: &str = "/Subtype /Widget /FT /Tx /Rect [300 695 400 715]";

    #[test]
    fn drawn_fields_are_read_where_they_appear() {
        let city = format!("<< {CITY} /V (unused) /AP << /N 7 0 R >> >>");
        let name = format!("<< {NAME} /AP << /N 6 0 R >> >>");
        for notes in [[city.as_str(), &name], [&name, &city]] {
            let read = page(LABELS, "", &notes, &[look("Ada Example"), look("Testville")]);
            assert_eq!(read.as_deref(), Some("Name: Ada Example City: Testville\nAfter"));
        }
    }

    #[test]
    fn appearances_are_scaled_and_turned_into_their_box() {
        let form = "/Subtype /Form /BBox [0 0 1000 200] /Matrix [0 1 -1 0 0 0]";
        let turned = stream(form, b"BT /F1 120 Tf 20 50 Td (Up) Tj 0 -130 Td (Down) Tj ET");
        let note = "<< /Subtype /Stamp /Rect [400 200 420 300] /AP << /N 6 0 R >> >>";
        assert_eq!(page("", "", &[note], &[turned]).as_deref(), Some("Up\nDown"));
    }

    #[test]
    fn unseen_annotations_are_skipped() {
        for part in ["/F 2 /Subtype /FreeText", "/F 32 /Subtype /FreeText", "/F 38 /Subtype /Widget", "/Subtype /Popup"] {
            let note = format!("<< /Rect [100 695 200 715] /Contents (Secret) /AP << /N 6 0 R >> {part} >>");
            assert_eq!(page(LABELS, "", &[&note], &[look("Secret")]).as_deref(), Some("Name: City:\nAfter"), "{part}");
        }
        let flat = "<< /Rect [100 695 100 715] /Subtype /Widget /FT /Tx /V (Secret) >>";
        assert_eq!(page(LABELS, "", &[flat, "7", "<< /Subtype /Widget >>"], &[]).as_deref(), Some("Name: City:\nAfter"));
    }

    #[test]
    fn fields_without_an_appearance_show_their_value() {
        for (field, text) in [
            ("/V (Ada Example)", "Name: Ada Example City:\nAfter"),
            ("/V <FEFF00C50064006100200391>", "Name: Åda Α City:\nAfter"),
            ("/V (\\200 3\\240)", "Name: • 3€ City:\nAfter"),
            ("/V 6 0 R", "Name: Long value City:\nAfter"),
            ("/Parent << /V (Inherited) /Parent << /FT /Tx >> >>", "Name: Inherited City:\nAfter"),
            ("/Ff 8192 /V (Secret)", "Name: City:\nAfter"),
            ("/FT /Ch /V (b) /Opt [[(a) (Alpha)] [(b) (Beta)]]", "Name: Beta City:\nAfter"),
            ("/FT /Btn /V /Yes", "Name: ✔ City:\nAfter"),
            ("/FT /Btn /V /Yes /AS /Off", "Name: City:\nAfter"),
            ("/FT /Btn /Ff 32768 /AS /B", "Name: ● City:\nAfter"),
            ("/FT /Btn /Ff 65536 /MK << /CA (Send) >>", "Name: Send City:\nAfter"),
            ("/FT /Sig /V << /Name (Ada) >>", "Name: City:\nAfter"),
        ] {
            let note = format!("<< {field} {NAME} >>");
            assert_eq!(page(LABELS, "", &[&note], &[stream("", b"Long value")]).as_deref(), Some(text), "{field}");
        }
    }

    #[test]
    fn values_of_several_lines_start_on_the_row_of_their_label() {
        for value in ["/FT /Tx /V (One\\nTwo)", "/FT /Tx /V (One\\r\\nTwo)", "/FT /Ch /V [(One) (2)] /Opt [(One) [(2) (Two)]]"] {
            let note = format!("<< /Subtype /Widget /Rect [100 680 200 715] {value} >>");
            assert_eq!(page(LABELS, "", &[&note], &[]).as_deref(), Some("Name: One City:\nTwo\nAfter"), "{value}");
        }
    }

    #[test]
    fn stale_appearances_are_replaced_by_the_value() {
        let note = format!("<< {NAME} /V (New) /AP << /N 6 0 R >> >>");
        assert_eq!(page(LABELS, "", &[&note], &[look("Old")]).as_deref(), Some("Name: Old City:\nAfter"));
        assert_eq!(page(LABELS, "/NeedAppearances true", &[&note], &[look("Old")]).as_deref(), Some("Name: New City:\nAfter"));
    }

    #[test]
    fn only_the_chosen_state_of_a_box_is_shown() {
        let states = "/AP << /N << /Yes 6 0 R /Off 7 0 R >> >>";
        let boxed = |state: &str| format!("<< /Subtype /Widget /FT /Btn /Rect [230 695 245 710] {states} {state} >>");
        let ticks = [stream("/Subtype /Form /BBox [0 0 15 15]", b"BT /F1 12 Tf 3 3 Td (x) Tj ET"), stream("/Subtype /Form", b"")];
        for (state, text) in [
            ("/AS /Yes", "Name: x City:\nAfter"),
            ("/V /Yes", "Name: x City:\nAfter"),
            ("/AS /Off /V /Yes", "Name: City:\nAfter"),
            ("/AS /Other", "Name: City:\nAfter"),
            ("", "Name: City:\nAfter"),
        ] {
            assert_eq!(page(LABELS, "", &[&boxed(state)], &ticks).as_deref(), Some(text), "{state}");
        }
        let drawn = [stream("/Subtype /Form /BBox [0 0 15 15]", b"0 0 m 9 9 l S"), stream("/Subtype /Form", b"")];
        assert_eq!(page(LABELS, "", &[&boxed("/AS /Yes")], &drawn).as_deref(), Some("Name: ✔ City:\nAfter"));
    }

    #[test]
    fn notes_between_lines_are_read_between_them() {
        let note = "<< /Subtype /FreeText /Rect [50 670 200 690] /Contents (A typed note) >>";
        assert_eq!(page(LABELS, "", &[note], &[]).as_deref(), Some("Name: City:\nA typed note\nAfter"));
        let top = "<< /Subtype /FreeText /Rect [50 770 200 790] /Contents (On top) >>";
        assert_eq!(page(LABELS, "", &[top], &[]).as_deref(), Some("On top\nName: City:\nAfter"));
        let over = "<< /Subtype /FreeText /Rect [50 695 200 715] /Contents (Over) >>";
        assert_eq!(page(LABELS, "", &[over], &[]).as_deref(), Some("Name: City:\nOver\nAfter"));
        let turned = "<< /Subtype /Widget /FT /Tx /V (one\ntwo) /MK << /R 90 >> /Rect [500 100 540 200] >>";
        assert_eq!(page("", "", &[turned], &[]).as_deref(), Some("one\ntwo"));
    }

    #[test]
    fn fields_over_a_ruled_line_follow_it() {
        let ruled = "BT /F1 12 Tf 50 700 Td (Name: ____________ City: ________) Tj ET";
        let note = "<< /Subtype /Widget /FT /Tx /V (Ada) /Rect [90 695 150 715] >>";
        assert_eq!(page(ruled, "", &[note], &[]).as_deref(), Some("Name: ____________ Ada City: ________"));
    }

    #[test]
    fn fields_join_right_to_left_lines_by_position() {
        let mut builder = Builder::default();
        let font = "<< /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /DW 500 >>] /ToUnicode 6 0 R >>";
        let root = builder.pages(font, &["BT /F1 12 Tf 300 700 Td <000300020001> Tj ET".into()]);
        builder.object(stream("", "1 beginbfrange <0001> <0003> <05D0> endbfrange".as_bytes()));
        let field = "<< /Subtype /Widget /FT /Tx /V <FEFF05E805D505EA> /Rect [200 695 290 715] >>";
        builder.set(4, format!("<< /Type /Page /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R /Annots [{field}] >>").into());
        assert_eq!(read(&builder.classic(root, "")).as_deref(), Some("אבג רות"));
    }

    #[test]
    fn parents_and_appearances_that_loop_end() {
        let field = b"<< /Subtype /Widget /FT /Tx /Parent 6 0 R /Rect [100 695 200 715] >>".to_vec();
        let own = stream("/Subtype /Form /Resources << /XObject << /X 7 0 R >> >>", b"/X Do");
        let note = "<< /Subtype /Stamp /Rect [0 0 9 9] /AP << /N 7 0 R >> >>";
        assert_eq!(page(LABELS, "", &["6 0 R", note], &[field, own]).as_deref(), Some("Name: City:\nAfter"));
    }
}
