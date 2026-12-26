use super::budget::Budget;
use super::glyphs::push_clean;
use super::object::Object;
use super::parser::{Item, Parser};

const MAX_SPACES: usize = 100;
const MAX_RANGES: usize = 1 << 18;
const MAX_OPERANDS: usize = 1 << 18;
const MAX_TEXT: usize = 64;
const LOOK_BACK: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codes {
    Mapped,
    Identity,
    Utf8,
    Utf16,
    Utf32,
}

#[derive(Clone)]
struct Space {
    low: Vec<u8>,
    high: Vec<u8>,
}

struct Range<T> {
    low: u32,
    high: u32,
    value: T,
}

pub(super) struct CMap {
    codes: Codes,
    pub(super) vertical: bool,
    spaces: Vec<Space>,
    cids: Vec<Range<u32>>,
    texts: Vec<Range<Vec<u8>>>,
}

fn code_of(bytes: &[u8]) -> u32 {
    bytes.iter().take(4).fold(0, |code, byte| code << 8 | u32::from(*byte))
}

fn look_up<T>(ranges: &[Range<T>], code: u32) -> Option<&Range<T>> {
    let after = ranges.partition_point(|range| range.low <= code);
    ranges[..after].iter().rev().take(LOOK_BACK).find(|range| code <= range.high)
}

fn push_utf16(out: &mut String, bytes: &[u8], offset: u32) {
    let mut units: Vec<u16> = match bytes {
        [single] => vec![u16::from(*single)],
        _ => bytes.as_chunks().0.iter().copied().map(u16::from_be_bytes).collect(),
    };
    if let Some(last) = units.last_mut() {
        *last = last.wrapping_add(offset as u16);
    }
    char::decode_utf16(units).flatten().for_each(|ch| push_clean(out, ch));
}

impl CMap {
    fn new(codes: Codes) -> Self {
        Self { codes, vertical: false, spaces: Vec::new(), cids: Vec::new(), texts: Vec::new() }
    }

    pub(super) fn identity() -> Self {
        Self::new(Codes::Identity)
    }

    pub(super) fn weight(&self) -> usize {
        self.cids.len() + self.texts.len()
    }

    pub(super) fn borrow_spaces(&mut self, other: &Self) {
        if self.codes == Codes::Mapped && self.spaces.is_empty() {
            self.spaces = other.spaces.clone();
        }
    }

    pub(super) fn named(name: &[u8]) -> Self {
        let holds = |part: &[u8]| name.windows(part.len()).any(|window| window == part);
        let codes = match name.starts_with(b"Uni") {
            true if holds(b"UTF8") => Codes::Utf8,
            true if holds(b"UTF32") => Codes::Utf32,
            true => Codes::Utf16,
            false if name.starts_with(b"Identity") => Codes::Identity,
            false => Codes::Mapped,
        };
        Self { vertical: name.ends_with(b"-V"), ..Self::new(codes) }
    }

    pub(super) fn parse(data: &[u8], base: Option<Self>, budget: &Budget) -> Self {
        let mut map = base.unwrap_or_else(|| Self::new(Codes::Mapped));
        let mut parser = Parser::operators(data, budget);
        let mut operands: Vec<Object> = Vec::new();
        while let Some(item) = parser.item() {
            let word = match item {
                Item::Value(value) => {
                    if operands.len() >= MAX_OPERANDS {
                        operands.clear();
                    }
                    operands.push(value);
                    continue;
                }
                Item::Keyword(word) => word,
            };
            match word {
                b"endcodespacerange" => map.add_spaces(&operands),
                b"endcidrange" => map.add_cids(operands.as_chunks().0.iter().map(|[low, high, value]| (low, high, value))),
                b"endcidchar" => map.add_cids(operands.as_chunks().0.iter().map(|[code, value]| (code, code, value))),
                b"endbfrange" => map.add_texts(operands.as_chunks().0.iter().map(|[low, high, value]| (low, high, value))),
                b"endbfchar" => map.add_texts(operands.as_chunks().0.iter().map(|[code, value]| (code, code, value))),
                b"usecmap" => {
                    if let Some(name) = operands.last().and_then(Object::name) {
                        map.codes = Self::named(name).codes;
                    }
                }
                b"def" => {
                    if let [.., Object::Name(key), Object::Int(mode)] = operands.as_slice()
                        && key == b"WMode"
                    {
                        map.vertical = *mode == 1;
                    }
                }
                _ => {}
            }
            operands.clear();
        }
        map.cids.sort_by_key(|range| range.low);
        map.texts.sort_by_key(|range| range.low);
        map
    }

    fn add_spaces(&mut self, operands: &[Object]) {
        for [low, high] in operands.as_chunks().0 {
            if let (Some(low), Some(high)) = (low.text(), high.text())
                && (1..=4).contains(&low.len())
                && low.len() == high.len()
                && self.spaces.len() < MAX_SPACES
            {
                self.spaces.push(Space { low: low.to_vec(), high: high.to_vec() });
            }
        }
    }

    fn add_cids<'o>(&mut self, rows: impl Iterator<Item = (&'o Object, &'o Object, &'o Object)>) {
        for (low, high, cid) in rows {
            if let (Some(low), Some(high), Some(cid)) = (low.text(), high.text(), cid.int())
                && self.cids.len() < MAX_RANGES
            {
                self.cids.push(Range { low: code_of(low), high: code_of(high), value: cid.clamp(0, 0xffff) as u32 });
            }
        }
    }

    fn add_texts<'o>(&mut self, rows: impl Iterator<Item = (&'o Object, &'o Object, &'o Object)>) {
        for (low, high, value) in rows {
            let (Some(low), Some(high)) = (low.text().map(code_of), high.text().map(code_of)) else { continue };
            let rows: Vec<(u32, u32, &[u8])> = match value {
                Object::Text(text) => vec![(low, high, text)],
                Object::Array(items) => {
                    (low..=high).zip(items).filter_map(|(code, item)| item.text().map(|text| (code, code, text))).collect()
                }
                _ => continue,
            };
            for (low, high, text) in rows {
                if self.texts.len() >= MAX_RANGES {
                    return;
                }
                self.texts.push(Range { low, high, value: text[..text.len().min(MAX_TEXT)].to_vec() });
            }
        }
    }

    pub(super) fn next_code(&self, bytes: &[u8]) -> (u32, usize) {
        let fits = |space: &&Space| {
            bytes.len() >= space.low.len()
                && bytes.iter().zip(space.low.iter().zip(&space.high)).all(|(byte, (low, high))| (low..=high).contains(&byte))
        };
        let length = match self.codes {
            Codes::Utf32 => 4,
            Codes::Utf8 => match bytes.first() {
                Some(0xc0..=0xdf) => 2,
                Some(0xe0..=0xef) => 3,
                Some(0xf0..) => 4,
                _ => 1,
            },
            Codes::Utf16 if matches!(bytes.first(), Some(0xd8..=0xdb)) => 4,
            Codes::Mapped if !self.spaces.is_empty() => {
                let fitting = self.spaces.iter().filter(fits).map(|space| space.low.len()).min();
                fitting.or_else(|| self.spaces.iter().map(|space| space.low.len()).min()).unwrap_or(1)
            }
            _ => 2,
        };
        let length = length.clamp(1, bytes.len().max(1));
        (code_of(&bytes[..length.min(bytes.len())]), length)
    }

    pub(super) fn cid(&self, code: u32) -> u32 {
        match look_up(&self.cids, code) {
            Some(range) => range.value.saturating_add(code - range.low),
            None if self.codes == Codes::Identity => code,
            None => 0,
        }
    }

    pub(super) fn own_text(&self, bytes: &[u8], out: &mut String) {
        match self.codes {
            Codes::Utf8 => String::from_utf8_lossy(bytes).chars().for_each(|ch| push_clean(out, ch)),
            Codes::Utf16 => push_utf16(out, bytes, 0),
            Codes::Utf32 => char::from_u32(code_of(bytes)).into_iter().for_each(|ch| push_clean(out, ch)),
            Codes::Mapped | Codes::Identity => {}
        }
    }

    pub(super) fn text(&self, code: u32, out: &mut String) -> bool {
        if let Some(range) = look_up(&self.texts, code) {
            push_utf16(out, &range.value, code - range.low);
            return true;
        }
        if self.codes == Codes::Identity
            && let Some(ch) = char::from_u32(code)
        {
            push_clean(out, ch);
        }
        self.codes == Codes::Identity
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::random;
    use super::*;

    fn parse(source: &str) -> CMap {
        CMap::parse(source.as_bytes(), None, &Budget::new(Duration::from_secs(60)))
    }

    fn text(map: &CMap, code: u32) -> Option<String> {
        let mut out = String::new();
        map.text(code, &mut out).then_some(out)
    }

    #[test]
    fn unicode_maps_give_text() {
        let map = parse(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def
            1 begincodespacerange <0000> <FFFF> endcodespacerange
            2 beginbfchar <0003> <0020> <0004> <00660066> endbfchar
            3 beginbfrange <0010> <0012> <0041> <0020> <0022> [<0061> <D83DDE00>] <0030> <0031> <D83DDE00> endbfrange
            endcmap",
        );
        for (code, wanted) in [
            (3, Some(" ")),
            (4, Some("ff")),
            (0x12, Some("C")),
            (0x13, None),
            (0x20, Some("a")),
            (0x21, Some("😀")),
            (0x22, None),
            (0x31, Some("😁")),
        ] {
            assert_eq!(text(&map, code).as_deref(), wanted, "{code}");
        }
    }

    #[test]
    fn code_lengths_follow_the_code_spaces() {
        let map = parse(
            "2 begincodespacerange <00> <80> <8140> <9ffc> endcodespacerange
            1 begincidrange <20> <7e> 231 endcidrange 1 begincidchar <8145> 700 endcidchar /WMode 1 def",
        );
        assert!(map.vertical);
        assert_eq!(map.next_code(b"A\x81\x45"), (0x41, 1));
        assert_eq!(map.next_code(b"\x81\x45A"), (0x8145, 2));
        assert_eq!(map.next_code(b"\x81"), (0x81, 1));
        assert_eq!(map.next_code(b"\xff\xff"), (0xff, 1));
        assert_eq!((map.cid(0x21), map.cid(0x8145), map.cid(0x8150)), (232, 700, 0));
    }

    #[test]
    fn known_names_need_no_table() {
        let identity = CMap::named(b"Identity-V");
        assert!(identity.vertical);
        assert_eq!((identity.next_code(b"\x01\x02\x03"), identity.cid(0x102)), ((0x102, 2), 0x102));
        let wide = CMap::named(b"UniJIS-UTF16-H");
        let mut out = String::new();
        assert_eq!(wide.next_code("😀".encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>().as_slice()).1, 4);
        wide.own_text(&[0x65, 0xe5], &mut out);
        CMap::named(b"UniGB-UTF8-H").own_text("本".as_bytes(), &mut out);
        CMap::named(b"UniGB-UTF32-H").own_text(&[0, 1, 0xf6, 0], &mut out);
        assert_eq!(out, "日本😀");
    }

    #[test]
    fn an_unknown_encoding_borrows_the_code_spaces_of_the_text() {
        let mut unknown = CMap::named(b"90ms-RKSJ-H");
        assert_eq!(unknown.next_code(b"AB").1, 2);
        unknown.borrow_spaces(&parse("1 begincodespacerange <00> <80> endcodespacerange"));
        assert_eq!(unknown.next_code(b"AB").1, 1);
    }

    #[test]
    fn random_maps_never_panic() {
        let parts = [
            "<00>",
            "<ffff>",
            "<ffffffff>",
            "<>",
            "[",
            "]",
            "1",
            "-9",
            "/N",
            "begincidrange",
            "endcidrange",
            "endbfrange",
            "endbfchar",
            "endcidchar",
            "endcodespacerange",
            "usecmap",
            "/Identity-H",
            "/WMode",
            "def",
            "<0041>",
            "<d800>",
        ];
        let mut next = random(6);
        for _ in 0..3000 {
            let source: Vec<&str> = (0..next() % 40).map(|_| parts[next() as usize % parts.len()]).collect();
            let map = parse(&source.join(" "));
            for code in [0, 0x41, 0xffff, u32::MAX] {
                let _ = (text(&map, code), map.cid(code), map.next_code(&code.to_be_bytes()), map.next_code(&[]));
            }
        }
    }
}
