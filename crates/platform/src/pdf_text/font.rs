use super::cmap::CMap;
use super::document::Document;
use super::encoding::{Encoding, numbered_glyph};
use super::glyphs::{push_clean, text_of};
use super::metrics::standard_width;
use super::object::{Dict, Object};
use super::parser::{Item, Parser};

const MAX_BASES: usize = 4;
const MAX_BUILT_IN: usize = 1 << 16;
const DEFAULT_CID_WIDTH: f64 = 1000.0;
const DEFAULT_CID_HEIGHT: f64 = -1000.0;
const GLYPH_UNIT: f64 = 0.001;

struct Simple {
    texts: Vec<String>,
    widths: Vec<f64>,
}

struct Composite {
    encoding: CMap,
    unicode: Option<CMap>,
    widths: Vec<(u32, u32, f64)>,
    default: f64,
    height: f64,
}

enum Kind {
    Simple(Simple),
    Composite(Composite),
}

pub(super) struct Font {
    kind: Kind,
}

pub(super) struct Glyph<'g> {
    pub(super) text: &'g str,
    pub(super) advance: f64,
    pub(super) space: bool,
}

impl Font {
    pub(super) fn load(document: &Document<'_>, dict: &Dict) -> Self {
        let unicode = cmap(document, dict.get(b"ToUnicode"), 0);
        let kind = match document.get(dict, b"Subtype").name() {
            Some(b"Type0") => Kind::Composite(Composite::load(document, dict, unicode)),
            _ => Kind::Simple(Simple::load(document, dict, unicode.as_ref())),
        };
        Self { kind }
    }

    pub(super) fn weight(&self) -> usize {
        match &self.kind {
            Kind::Simple(font) => font.texts.len(),
            Kind::Composite(font) => font.widths.len() + font.encoding.weight() + font.unicode.as_ref().map_or(0, CMap::weight),
        }
    }

    pub(super) fn vertical(&self) -> bool {
        matches!(&self.kind, Kind::Composite(font) if font.encoding.vertical)
    }

    pub(super) fn glyphs(&self, bytes: &[u8]) -> usize {
        match &self.kind {
            Kind::Simple(_) => bytes.len(),
            Kind::Composite(_) => bytes.len() / 2,
        }
    }

    pub(super) fn show(&self, bytes: &[u8], mut each: impl FnMut(Glyph<'_>)) {
        match &self.kind {
            Kind::Simple(font) => {
                for byte in bytes {
                    let code = usize::from(*byte);
                    each(Glyph { text: &font.texts[code], advance: font.widths[code], space: *byte == b' ' });
                }
            }
            Kind::Composite(font) => {
                let mut rest = bytes;
                let mut text = String::new();
                while !rest.is_empty() {
                    let (code, length) = font.encoding.next_code(rest);
                    let (own, after) = rest.split_at(length.min(rest.len()));
                    text.clear();
                    if !font.unicode.as_ref().is_some_and(|unicode| unicode.text(code, &mut text)) {
                        font.encoding.own_text(own, &mut text);
                    }
                    let advance = if font.encoding.vertical { font.height } else { font.width(font.encoding.cid(code)) };
                    each(Glyph { text: &text, advance: advance * GLYPH_UNIT, space: own == b" " });
                    rest = after;
                }
            }
        }
    }
}

fn cmap(document: &Document<'_>, source: &Object, depth: usize) -> Option<CMap> {
    let object = document.resolve(source);
    if let Some(name) = object.name() {
        return Some(CMap::named(name));
    }
    let stream = object.stream()?;
    let base = if depth < MAX_BASES { cmap(document, stream.dict.get(b"UseCMap"), depth + 1) } else { None };
    let mut map = CMap::parse(&document.decoded(stream)?, base, document.budget);
    if let Some(mode) = document.get(&stream.dict, b"WMode").int() {
        map.vertical = mode == 1;
    }
    Some(map)
}

impl Composite {
    fn load(document: &Document<'_>, dict: &Dict, unicode: Option<CMap>) -> Self {
        let descendants = document.get(dict, b"DescendantFonts");
        let first = descendants.array().and_then(|fonts| fonts.first()).unwrap_or(&Object::Null);
        let descendant = document.resolve(first);
        let empty = Dict::default();
        let descendant = descendant.dict().unwrap_or(&empty);
        let vertical = document.get(descendant, b"DW2");
        let mut encoding = cmap(document, dict.get(b"Encoding"), 0).unwrap_or_else(CMap::identity);
        if let Some(unicode) = &unicode {
            encoding.borrow_spaces(unicode);
        }
        Self {
            encoding,
            unicode,
            widths: cid_widths(document, descendant),
            default: document.get(descendant, b"DW").number().unwrap_or(DEFAULT_CID_WIDTH),
            height: vertical.array().and_then(|pair| pair.get(1)?.number()).unwrap_or(DEFAULT_CID_HEIGHT),
        }
    }

    fn width(&self, cid: u32) -> f64 {
        let after = self.widths.partition_point(|(low, _, _)| *low <= cid);
        let found = after.checked_sub(1).and_then(|index| self.widths.get(index)).filter(|(_, high, _)| cid <= *high);
        found.map_or(self.default, |(_, _, width)| *width)
    }
}

fn cid_widths(document: &Document<'_>, descendant: &Dict) -> Vec<(u32, u32, f64)> {
    let source = document.get(descendant, b"W");
    let mut rest = source.array().unwrap_or_default();
    let mut widths = Vec::new();
    let cid = |object: &Object| object.int().and_then(|value| u32::try_from(value).ok());
    while let [first, second, tail @ ..] = rest {
        let second = document.resolve(second);
        let Some(first) = cid(&document.resolve(first)) else {
            rest = &rest[1..];
            continue;
        };
        rest = tail;
        if let Some(items) = second.array() {
            for (index, item) in items.iter().enumerate() {
                let cid = first.saturating_add(index as u32);
                widths.extend(document.resolve(item).number().map(|width| (cid, cid, width)));
            }
        } else if let [width, tail @ ..] = tail {
            rest = tail;
            if let (Some(last), Some(width)) = (cid(&second), document.resolve(width).number()) {
                widths.push((first, last, width));
            }
        }
    }
    widths.sort_by_key(|(low, _, _)| *low);
    widths
}

impl Simple {
    fn load(document: &Document<'_>, dict: &Dict, unicode: Option<&CMap>) -> Self {
        let name = document.get(dict, b"BaseFont");
        let name = name.name().unwrap_or_default();
        let kind = document.get(dict, b"Subtype");
        let descriptor = document.get(dict, b"FontDescriptor");
        let mut chars = base_texts(document, dict, name, kind.name(), descriptor.dict());
        let widths = simple_widths(document, dict, name, kind.name() == Some(b"Type3"), descriptor.dict(), &chars);
        if let Some(unicode) = unicode {
            for (code, text) in (0u32..).zip(chars.iter_mut()) {
                let mut mapped = String::new();
                if unicode.text(code, &mut mapped) {
                    *text = mapped;
                }
            }
        }
        Self { texts: chars, widths }
    }
}

fn table_texts(encoding: Encoding) -> Vec<String> {
    let text = |code: u8| {
        let mut out = String::new();
        encoding.char(code).into_iter().for_each(|ch| push_clean(&mut out, ch));
        out
    };
    (0..=255).map(text).collect()
}

fn base_texts(document: &Document<'_>, dict: &Dict, name: &[u8], kind: Option<&[u8]>, descriptor: Option<&Dict>) -> Vec<String> {
    let encoding = document.get(dict, b"Encoding");
    let holds = |part: &[u8]| name.windows(part.len()).any(|window| window == part);
    let named = match encoding.as_ref() {
        Object::Name(name) => Encoding::named(name),
        other => other.dict().and_then(|dict| Encoding::named(document.get(dict, b"BaseEncoding").name()?)),
    };
    let fallback = if holds(b"Dingbats") {
        Encoding::Dingbats
    } else if holds(b"Symbol") {
        Encoding::Symbol
    } else if kind == Some(b"TrueType") {
        Encoding::WinAnsi
    } else {
        Encoding::Standard
    };
    let mut texts = table_texts(named.unwrap_or(fallback));
    if named.is_none()
        && let Some(program) = descriptor.and_then(|descriptor| built_in(document, descriptor))
    {
        texts = program;
    }
    let differences = encoding.dict().map(|dict| document.get(dict, b"Differences"));
    let mut code = 0usize;
    for item in differences.as_ref().and_then(|items| items.array()).unwrap_or_default() {
        match document.resolve(item).as_ref() {
            Object::Int(start) => code = usize::try_from(*start).unwrap_or(usize::MAX),
            Object::Name(name) => {
                if let Some(text) = texts.get_mut(code) {
                    *text = text_of(name).or_else(|| numbered(name, code)).unwrap_or_default();
                }
                code = code.saturating_add(1);
            }
            _ => {}
        }
    }
    texts
}

fn numbered(name: &[u8], code: usize) -> Option<String> {
    let digits = name.iter().rev().take_while(|byte| byte.is_ascii_digit()).count();
    let number: usize = std::str::from_utf8(&name[name.len() - digits..]).ok()?.parse().ok()?;
    if number != code || name.len() - digits > 2 {
        return None;
    }
    numbered_glyph(u8::try_from(number).ok()?)
}

fn built_in(document: &Document<'_>, descriptor: &Dict) -> Option<Vec<String>> {
    let file = document.get(descriptor, b"FontFile");
    let data = document.decoded(file.stream()?)?;
    let start = super::document::find(&data[..data.len().min(MAX_BUILT_IN)], b"/Encoding", 0)?;
    let mut parser = Parser::operators(&data[..data.len().min(start + MAX_BUILT_IN)], document.budget);
    parser.at = start;
    let mut texts = vec![String::new(); 256];
    let mut operands: Vec<Object> = Vec::new();
    while let Some(item) = parser.item() {
        match item {
            Item::Value(value) => operands.push(value),
            Item::Keyword(b"StandardEncoding") => return None,
            Item::Keyword(b"def" | b"readonly" | b"eexec") => break,
            Item::Keyword(b"put") => {
                if let [.., Object::Int(code), Object::Name(name)] = operands.as_slice()
                    && let Some(text) = usize::try_from(*code).ok().and_then(|code| texts.get_mut(code))
                {
                    *text = text_of(name).unwrap_or_default();
                }
                operands.clear();
            }
            Item::Keyword(_) => {}
        }
    }
    Some(texts)
}

fn simple_widths(document: &Document<'_>, dict: &Dict, name: &[u8], drawn: bool, descriptor: Option<&Dict>, texts: &[String]) -> Vec<f64> {
    let matrix = document.get(dict, b"FontMatrix");
    let scale = matrix.array().and_then(|matrix| matrix.first()?.number()).filter(|_| drawn).unwrap_or(GLYPH_UNIT);
    let first = document.get(dict, b"FirstChar").index().unwrap_or(0);
    let source = document.get(dict, b"Widths");
    let given = source.array();
    let missing = descriptor.and_then(|descriptor| document.get(descriptor, b"MissingWidth").number());
    (0..256usize)
        .zip(texts)
        .map(|(code, text)| {
            let width = given.and_then(|widths| document.resolve(widths.get(code.checked_sub(first)?)?).number());
            let width = width.or(missing.filter(|_| given.is_some()));
            width.unwrap_or_else(|| if given.is_some() { 0.0 } else { standard_width(name, text.chars().next()) }) * scale
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::budget::Budget;
    use super::super::testing::{Builder, stream};
    use super::*;

    fn shown(objects: &[Vec<u8>], bytes: &[u8]) -> (String, Vec<i64>) {
        let mut builder = Builder::default();
        let root = builder.object("<< /Type /Catalog /Pages 1 0 R >>".into());
        for object in objects {
            builder.object(object.clone());
        }
        let data = builder.classic(root, "");
        let budget = Budget::new(Duration::from_secs(60));
        let document = Document::open(&data, &budget).expect("a document");
        let font = Font::load(&document, document.load(2).dict().expect("a font"));
        let (mut text, mut advances) = (String::new(), Vec::new());
        font.show(bytes, |glyph| {
            text.push_str(glyph.text);
            advances.push((glyph.advance * 1000.0).round() as i64);
        });
        (text, advances)
    }

    #[test]
    fn simple_fonts_use_differences_and_widths() {
        let font = "<< /Subtype /Type1 /BaseFont /Any /FirstChar 65 /Widths [500 3 0 R] /FontDescriptor << /MissingWidth 250 >>
            /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [66 /eacute /fi 200 /a200 /nothing 30 /a30] >> >>";
        let read = shown(&[font.into(), b"600".to_vec()], b"ABC\xc8\xc9\x80\x1e");
        assert_eq!(read, ("AéfiÈ€ffi".into(), vec![500, 600, 250, 250, 250, 250, 250]));
    }

    #[test]
    fn standard_fonts_have_default_encodings_and_widths() {
        assert_eq!(shown(&["<< /Subtype /Type1 /BaseFont /Helvetica >>".into()], b"W'"), ("W’".into(), vec![944, 556]));
        assert_eq!(shown(&["<< /Subtype /Type1 /BaseFont /Symbol >>".into()], b"a").0, "α");
        assert_eq!(shown(&["<< /Subtype /Type1 /BaseFont /ZapfDingbats >>".into()], b"4").0, "✔");
        assert_eq!(shown(&["<< /Subtype /TrueType /BaseFont /Any >>".into()], b"'\xe9").0, "'é");
        assert_eq!(shown(&["<< >>".into()], b"ok").0, "ok");
    }

    #[test]
    fn unicode_maps_win_over_encodings() {
        let font = "<< /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 3 0 R >>";
        let map = stream("", b"1 beginbfchar <41> <0058> endbfchar");
        assert_eq!(shown(&[font.into(), map], b"AB").0, "XB");
    }

    #[test]
    fn drawn_fonts_scale_widths_by_their_matrix() {
        let font = "<< /Subtype /Type3 /FontMatrix [0.01 0 0 0.01 0 0] /FirstChar 97 /Widths [50] /Encoding << /Differences [97 /b] >> >>";
        assert_eq!(shown(&[font.into()], b"a"), ("b".into(), vec![500]));
    }

    #[test]
    fn built_in_encodings_are_read_from_the_font_program() {
        let font = "<< /Subtype /Type1 /BaseFont /Any /FontDescriptor << /FontFile 3 0 R >> >>";
        let program = "%!PS-AdobeFont-1.0\n/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\ndup 1 /alpha put\ndup 65 /B put\nreadonly def\ndup 66 /C put";
        assert_eq!(shown(&[font.into(), stream("", program.as_bytes())], b"\x01AB").0, "αB");
    }

    #[test]
    fn composite_fonts_read_two_byte_codes() {
        let font = "<< /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [3 0 R] /ToUnicode 4 0 R >>";
        let descendant = "<< /Subtype /CIDFontType2 /DW 900 /W [1 [400 410] 5 7 300] >>";
        let map = stream("", b"1 beginbfrange <0001> <0009> <0061> endbfrange");
        let read = shown(&[font.into(), descendant.into(), map], &[0, 1, 0, 2, 0, 6, 0, 9, 1]);
        assert_eq!(read, ("abfia".into(), vec![400, 410, 300, 900, 400]));
    }

    #[test]
    fn composite_fonts_use_embedded_code_maps() {
        let font = "<< /Subtype /Type0 /Encoding 4 0 R /DescendantFonts [3 0 R] /ToUnicode 5 0 R >>";
        let encoding = stream("/WMode 1", b"1 begincodespacerange <20> <7e> endcodespacerange 1 begincidrange <20> <7e> 1 endcidrange");
        let map = stream("", b"1 beginbfchar <41> <65E5> endbfchar");
        let read = shown(&[font.into(), "<< /DW2 [880 -950] >>".into(), encoding, map], b"A");
        assert_eq!(read, ("日".into(), vec![-950]));
        let font = "<< /Subtype /Type0 /Encoding /UniGB-UCS2-H /DescendantFonts [] >>";
        assert_eq!(shown(&[font.into()], &[0x65, 0xe5]), ("日".into(), vec![1000]));
    }

    #[test]
    fn a_map_that_uses_itself_ends() {
        let font = "<< /Subtype /Type0 /Encoding 3 0 R /DescendantFonts 2 0 R /ToUnicode 3 0 R >>";
        let map = stream("/UseCMap 3 0 R", b"1 beginbfchar <0041> <0058> endbfchar");
        assert_eq!(shown(&[font.into(), map], &[0, 0x41]).0, "X");
    }
}
