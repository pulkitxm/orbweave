use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use super::budget::Budget;
use super::filters::{Kind, Stage, decode, kind_of};
use super::lock::Lock;
use super::object::{Dict, Object, Stream};
use super::parser::{Parser, Token, is_space};
use super::repair;
use crate::slices::env::PdfRefusal;

const MAX_NUMBER: u32 = 8_388_607;
const MAX_ENTRIES: usize = 2_000_000;
const MAX_LOADS: usize = 16;
const MAX_CACHED: usize = 64 << 20;
const TAIL: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    Free,
    At(usize),
    Inside { stream: u32, index: usize },
}

pub(super) struct Packed {
    data: Vec<u8>,
    pub(super) index: Vec<(u32, usize)>,
}

impl Packed {
    fn size(&self) -> usize {
        self.data.len() + size_of_val(self.index.as_slice())
    }
}

#[derive(Default)]
struct PackedCache {
    held: HashMap<u32, Rc<Packed>>,
    order: VecDeque<u32>,
    bytes: usize,
}

pub(super) struct Document<'a> {
    pub(super) data: &'a [u8],
    pub(super) budget: &'a Budget,
    entries: RefCell<HashMap<u32, Entry>>,
    trailer: RefCell<Dict>,
    repaired: Cell<bool>,
    loads: Cell<usize>,
    packed: RefCell<PackedCache>,
    lock: RefCell<Option<Rc<Lock>>>,
    refusal: Cell<Option<PdfRefusal>>,
}

pub(super) fn find(data: &[u8], wanted: &[u8], from: usize) -> Option<usize> {
    let (first, rest) = wanted.split_first()?;
    let mut at = from;
    loop {
        at += data.get(at..)?.iter().position(|byte| byte == first)?;
        if data.get(at + 1..).is_some_and(|tail| tail.starts_with(rest)) {
            return Some(at);
        }
        at += 1;
    }
}

fn big_endian(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |value, byte| value << 8 | u64::from(*byte))
}

impl<'a> Document<'a> {
    pub(super) fn open(data: &'a [u8], budget: &'a Budget) -> Result<Self, PdfRefusal> {
        let document = Self {
            data,
            budget,
            entries: RefCell::default(),
            trailer: RefCell::default(),
            repaired: Cell::new(false),
            loads: Cell::new(0),
            packed: RefCell::default(),
            lock: RefCell::default(),
            refusal: Cell::new(None),
        };
        let complete = document.read_sections().is_some();
        document.unlock();
        if document.refusal.get().is_none() && (!complete || !document.has_root()) {
            document.repair();
        }
        if document.readable() { Ok(document) } else { Err(document.refusal.get().unwrap_or(PdfRefusal::NoText)) }
    }

    fn unlock(&self) {
        let (source, id) = {
            let trailer = self.trailer.borrow();
            (trailer.get(b"Encrypt").clone(), trailer.get(b"ID").clone())
        };
        if source == Object::Null || self.lock.borrow().is_some() {
            return;
        }
        let id = self.resolve(&id).array().and_then(|parts| self.resolve(parts.first()?).text().map(<[u8]>::to_vec));
        let lock = match self.resolve(&source).dict() {
            Some(dict) => Lock::open(self, dict, &id.unwrap_or_default()),
            None => Err(PdfRefusal::UnknownEncryption),
        };
        self.refusal.set(lock.as_ref().err().copied());
        *self.lock.borrow_mut() = lock.ok().map(Rc::new);
    }

    pub(super) fn readable(&self) -> bool {
        self.refusal.get().is_none() && !self.budget.exhausted()
    }

    fn has_root(&self) -> bool {
        self.root().is_some_and(|root| root.has(b"Pages"))
    }

    pub(super) fn root(&self) -> Option<Dict> {
        let root = self.trailer.borrow().get(b"Root").clone();
        self.resolve(&root).dict().cloned()
    }

    pub(super) fn parser(&self, at: usize) -> Parser<'a> {
        Parser::new(self.data, at, self.budget)
    }

    fn read_sections(&self) -> Option<()> {
        let tail = self.data.len().saturating_sub(TAIL);
        let marker = self.data.get(tail..)?.windows(9).rposition(|window| window == b"startxref")?;
        let Token::Int(start) = self.parser(tail + marker + 9).token()? else { return None };
        let mut next = usize::try_from(start).ok();
        let mut seen = HashSet::new();
        while let Some(at) = next {
            if !seen.insert(at) {
                break;
            }
            next = self.read_section(at)?;
        }
        Some(())
    }

    fn read_section(&self, at: usize) -> Option<Option<usize>> {
        let mut parser = self.parser(at);
        if parser.token()? != Token::Keyword(b"xref") {
            return self.read_xref_stream(at).map(|dict| dict.get(b"Prev").index());
        }
        let mut free = Vec::new();
        let trailer = loop {
            let mut number = match parser.token()? {
                Token::Keyword(b"trailer") => break parser.dict()?,
                Token::Int(first) => u32::try_from(first).ok()?,
                _ => return None,
            };
            let Token::Int(count) = parser.token()? else { return None };
            for _ in 0..count {
                let (Token::Int(offset), Token::Int(_), Token::Keyword(state)) = (parser.token()?, parser.token()?, parser.token()?) else {
                    return None;
                };
                match (state, usize::try_from(offset)) {
                    (b"n", Ok(offset)) if offset > 0 => self.add(number, Entry::At(offset)),
                    _ => free.push(number),
                }
                number = number.checked_add(1)?;
            }
        };
        if let Some(hybrid) = trailer.get(b"XRefStm").index() {
            self.read_xref_stream(hybrid)?;
        }
        for number in free {
            self.add(number, Entry::Free);
        }
        self.merge_trailer(&trailer);
        Some(trailer.get(b"Prev").index())
    }

    fn read_xref_stream(&self, at: usize) -> Option<Dict> {
        let (_, object) = self.object_at(at)?;
        let stream = object.stream().filter(|stream| stream.dict.get(b"Type").name() == Some(b"XRef"))?;
        let data = self.decoded(stream)?;
        let widths: Vec<usize> = stream.dict.get(b"W").array()?.iter().filter_map(Object::index).collect();
        let &[kind, second, third, ..] = widths.as_slice() else { return None };
        if widths.iter().any(|width| *width > 8) || kind + second + third == 0 {
            return None;
        }
        let size = stream.dict.get(b"Size").int().unwrap_or(0);
        let whole = [Object::Int(0), Object::Int(size)];
        let ranges = stream.dict.get(b"Index").array().unwrap_or(&whole);
        let numbers = ranges.as_chunks().0.iter().flat_map(|[first, count]| {
            let first = first.int().unwrap_or(0).max(0);
            first..first.saturating_add(count.int().unwrap_or(0))
        });
        for (number, row) in numbers.zip(data.chunks_exact(widths.iter().sum())) {
            let number = u32::try_from(number).ok()?;
            let (first, rest) = row.split_at(kind);
            let (offset, rest) = rest.split_at(second);
            let offset = big_endian(offset);
            let entry = match if kind == 0 { 1 } else { big_endian(first) } {
                0 => Entry::Free,
                1 => Entry::At(offset as usize),
                2 => Entry::Inside { stream: u32::try_from(offset).ok()?, index: big_endian(&rest[..third]) as usize },
                _ => continue,
            };
            self.add(number, entry);
        }
        self.merge_trailer(&stream.dict);
        Some(stream.dict.clone())
    }

    fn add(&self, number: u32, entry: Entry) {
        let mut entries = self.entries.borrow_mut();
        if number > MAX_NUMBER {
            return;
        }
        if entries.len() >= MAX_ENTRIES {
            self.budget.exhaust();
            return;
        }
        entries.entry(number).or_insert(entry);
    }

    pub(super) fn merge_trailer(&self, older: &Dict) {
        let mut trailer = self.trailer.borrow_mut();
        for key in [&b"Root"[..], b"Encrypt", b"ID"] {
            if !trailer.has(key) && older.has(key) {
                trailer.0.push((key.to_vec(), older.get(key).clone()));
            }
        }
    }

    pub(super) fn repair(&self) -> bool {
        if self.repaired.replace(true) {
            return false;
        }
        let found = repair::scan(self);
        *self.entries.borrow_mut() = found.objects.iter().map(|(number, at)| (*number, Entry::At(*at))).collect();
        *self.packed.borrow_mut() = PackedCache::default();
        for trailer in found.trailers.iter().rev() {
            self.merge_trailer(trailer);
        }
        self.unlock();
        for (stream, at) in found.packed {
            if self.entry(stream) == Some(Entry::At(at)) {
                self.unpack(stream, at, &found.objects);
            }
        }
        if !self.has_root() {
            self.trailer.borrow_mut().0.retain(|(key, _)| key != b"Root");
            if let Some(root) = self.of_type(b"Catalog").last() {
                self.trailer.borrow_mut().0.push((b"Root".to_vec(), Object::Reference(*root)));
            }
        }
        true
    }

    fn unpack(&self, stream: u32, at: usize, direct: &HashMap<u32, usize>) {
        let Some(packed) = self.packed(stream) else { return };
        let mut entries = self.entries.borrow_mut();
        for (index, (number, _)) in packed.index.iter().enumerate() {
            if entries.len() >= MAX_ENTRIES {
                self.budget.exhaust();
                return;
            }
            if direct.get(number).is_none_or(|direct| *direct < at) {
                entries.insert(*number, Entry::Inside { stream, index });
            }
        }
    }

    pub(super) fn of_type(&self, kind: &[u8]) -> Vec<u32> {
        let mut numbers: Vec<u32> = self.entries.borrow().keys().copied().collect();
        numbers.sort_unstable();
        numbers.retain(|number| self.load(*number).dict().is_some_and(|dict| dict.get(b"Type").name() == Some(kind)));
        numbers
    }

    fn entry(&self, number: u32) -> Option<Entry> {
        self.entries.borrow().get(&number).copied()
    }

    pub(super) fn load(&self, number: u32) -> Object {
        let loads = self.loads.get();
        if loads >= MAX_LOADS || !self.budget.spend(1) {
            return Object::Null;
        }
        self.loads.set(loads + 1);
        let mut found = self.load_entry(number);
        if found.is_none() && self.entry(number).is_some_and(|entry| entry != Entry::Free) && self.repair() {
            found = self.load_entry(number);
        }
        self.loads.set(loads);
        found.unwrap_or(Object::Null)
    }

    fn load_entry(&self, number: u32) -> Option<Object> {
        match self.entry(number)? {
            Entry::Free => None,
            Entry::At(at) => {
                let ((_, generation), mut object) = self.object_at(at).filter(|((found, _), _)| *found == number)?;
                if let Some(lock) = self.lock() {
                    lock.strings(self, (number, generation), &mut object);
                }
                Some(object)
            }
            Entry::Inside { stream, index } => {
                let packed = self.packed(stream)?;
                let direct = packed.index.get(index).filter(|(found, _)| *found == number);
                let (_, at) = direct.or_else(|| packed.index.iter().find(|(found, _)| *found == number))?;
                Parser::new(&packed.data, *at, self.budget).value()
            }
        }
    }

    pub(super) fn lock(&self) -> Option<Rc<Lock>> {
        self.lock.borrow().clone()
    }

    pub(super) fn object_at(&self, at: usize) -> Option<((u32, u32), Object)> {
        let mut parser = self.parser(at);
        let (Token::Int(number), Token::Int(generation), Token::Keyword(word)) = (parser.token()?, parser.token()?, parser.token()?) else {
            return None;
        };
        let owner = (u32::try_from(number).ok()?, u32::try_from(generation).unwrap_or(0));
        let extra = word.strip_prefix(b"obj")?.len();
        parser.at -= extra;
        let dict = match parser.value() {
            Some(Object::Dict(dict)) => dict,
            other => return Some((owner, other.unwrap_or(Object::Null))),
        };
        if parser.token() != Some(Token::Keyword(b"stream")) {
            return Some((owner, Object::Dict(dict)));
        }
        let start = parser.at + self.line_end(parser.at);
        let end = self.stream_end(start, &dict);
        Some((owner, Object::Stream(Stream { dict, start, end, owner })))
    }

    fn line_end(&self, at: usize) -> usize {
        match self.data.get(at..).unwrap_or_default() {
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => 0,
        }
    }

    fn stream_end(&self, start: usize, dict: &Dict) -> usize {
        let stated = self.resolve(dict.get(b"Length")).index().and_then(|length| start.checked_add(length));
        if let Some(end) = stated.filter(|end| *end <= self.data.len()) {
            let rest = &self.data[end..];
            let space = rest.iter().take(16).take_while(|byte| is_space(**byte)).count();
            if rest[space..].starts_with(b"endstream") {
                return end;
            }
        }
        let end = find(self.data, b"endstream", start).unwrap_or(self.data.len()).max(start);
        self.budget.spend(end - start);
        end
    }

    fn packed(&self, stream: u32) -> Option<Rc<Packed>> {
        if let Some(packed) = self.packed.borrow().held.get(&stream) {
            return Some(packed.clone());
        }
        let Entry::At(at) = self.entry(stream)? else { return None };
        let ((number, _), object) = self.object_at(at)?;
        let object = object.stream().filter(|_| number == stream)?;
        let data = self.decoded(object)?;
        let first = self.get(&object.dict, b"First").index()?;
        let count = self.get(&object.dict, b"N").index()?;
        let mut index = Vec::new();
        let mut parser = Parser::new(&data, 0, self.budget);
        while index.len() < count.min(MAX_ENTRIES) {
            let (Some(Token::Int(number)), Some(Token::Int(offset))) = (parser.token(), parser.token()) else { break };
            index.push((u32::try_from(number).ok()?, first.checked_add(usize::try_from(offset).ok()?)?));
        }
        let packed = Rc::new(Packed { data, index });
        self.keep(stream, &packed);
        Some(packed)
    }

    fn keep(&self, stream: u32, packed: &Rc<Packed>) {
        let mut cache = self.packed.borrow_mut();
        cache.bytes += packed.size();
        cache.held.insert(stream, packed.clone());
        cache.order.push_back(stream);
        while cache.bytes > MAX_CACHED
            && let Some(oldest) = cache.order.pop_front()
        {
            if let Some(dropped) = cache.held.remove(&oldest) {
                cache.bytes = cache.bytes.saturating_sub(dropped.size());
            }
        }
    }

    pub(super) fn resolve<'o>(&self, object: &'o Object) -> Cow<'o, Object> {
        let mut current = Cow::Borrowed(object);
        for _ in 0..MAX_LOADS {
            let Object::Reference(number) = current.as_ref() else { return current };
            current = Cow::Owned(self.load(*number));
        }
        Cow::Owned(Object::Null)
    }

    pub(super) fn get<'o>(&self, dict: &'o Dict, key: &[u8]) -> Cow<'o, Object> {
        self.resolve(self.find(dict, key))
    }

    pub(super) fn find<'o>(&self, dict: &'o Dict, key: &[u8]) -> &'o Object {
        if self.budget.spend(dict.0.len()) { dict.get(key) } else { &Object::Null }
    }

    pub(super) fn decoded(&self, stream: &Stream) -> Option<Vec<u8>> {
        if stream.dict.has(b"F") {
            return None;
        }
        let filters = self.get(&stream.dict, b"Filter");
        let filters = filters.array().unwrap_or(std::slice::from_ref(filters.as_ref()));
        let params = self.get(&stream.dict, b"DecodeParms");
        let params = params.array().unwrap_or(std::slice::from_ref(params.as_ref()));
        let mut stages = Vec::new();
        let mut own_lock = None;
        for (index, filter) in filters.iter().enumerate() {
            let filter = self.resolve(filter);
            if *filter == Object::Null {
                continue;
            }
            let mut stage = Stage::new(kind_of(filter.name()?)?);
            let params = self.resolve(params.get(index).unwrap_or(&Object::Null));
            if stage.kind == Kind::Plain {
                let name = params.dict().and_then(|params| self.get(params, b"Name").name().map(<[u8]>::to_vec));
                own_lock.get_or_insert(name.unwrap_or_else(|| b"Identity".to_vec()));
            }
            if let Some(params) = params.dict() {
                let read = |key: &[u8], default: usize| self.get(params, key).index().unwrap_or(default);
                stage.predictor = read(b"Predictor", 1);
                stage.colors = read(b"Colors", 1);
                stage.bits = read(b"BitsPerComponent", 8);
                stage.columns = read(b"Columns", 1);
                stage.early = read(b"EarlyChange", 1) != 0;
            }
            stages.push(stage);
        }
        let data = self.data.get(stream.start..stream.end)?;
        let Some(lock) = self.lock() else { return decode(data, &stages, self.budget) };
        if data.len() > self.budget.stream_limit() || !self.budget.spend(data.len()) {
            self.budget.exhaust();
            return None;
        }
        self.budget.decoded(data.len());
        let mut data = data.to_vec();
        lock.stream(own_lock.as_deref(), stream.owner, &mut data)?;
        decode(&data, &stages, self.budget)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::{Builder, replace, sample};
    use super::*;

    fn with<T>(data: &[u8], check: impl FnOnce(&Document<'_>) -> T) -> Option<T> {
        let budget = Budget::new(Duration::from_secs(60));
        Document::open(data, &budget).ok().map(|document| check(&document))
    }

    fn contents(document: &Document<'_>, number: u32) -> Option<Vec<u8>> {
        document.load(number).stream().and_then(|stream| document.decoded(stream))
    }

    #[test]
    fn every_table_form_finds_the_same_objects() {
        let (builder, root) = sample(&["First page"]);
        for data in [builder.classic(root, ""), builder.modern(root, ""), builder.hybrid(root)] {
            let read = with(&data, |document| {
                assert!(!document.repaired.get());
                (document.root().map(|root| root.get(b"Type").clone()), contents(document, 5))
            });
            let (kind, content) = read.expect("a document");
            assert_eq!(kind, Some(Object::Name(b"Catalog".to_vec())));
            assert!(find(&content.expect("the content"), b"First page", 0).is_some());
        }
    }

    #[test]
    fn updates_replace_and_free_objects() {
        let (builder, root) = sample(&["Old words"]);
        let base = builder.classic(root, "");
        let mut update = Builder::default();
        update.set(5, "<< /Length 9 >>\nstream\nNew words\nendstream".into());
        let data = update.append(&base, root, "3 1\n0000000000 00001 f \n");
        let read = with(&data, |document| (contents(document, 5), document.load(3), document.load(4).dict().is_some()));
        assert_eq!(read, Some((Some(b"New words".to_vec()), Object::Null, true)));
    }

    #[test]
    fn damaged_tables_are_rebuilt_from_the_objects() {
        let (builder, root) = sample(&["Kept words"]);
        let classic = builder.classic(root, "");
        let modern = builder.modern(root, "");
        let mut shifted = b"junk before the header\n".to_vec();
        shifted.extend(&classic);
        let cut = |data: &[u8], mark: &[u8]| data[..find(data, mark, 0).expect("the mark")].to_vec();
        for data in [
            shifted,
            cut(&classic, b"xref\n"),
            cut(&modern, b"startxref"),
            replace(&classic, b"startxref\n", b"startxref\n9"),
            replace(&classic, b"trailer", b"tra1ler"),
            replace(&classic, b" 00000 n", b" 00000 x"),
        ] {
            let read = with(&data, |document| {
                assert!(document.repaired.get());
                contents(document, 5)
            });
            assert!(find(&read.flatten().expect("the content"), b"Kept words", 0).is_some());
        }
    }

    #[test]
    fn rebuilt_tables_prefer_the_last_definition() {
        let (builder, root) = sample(&["Old words"]);
        let mut data = builder.modern(root, "");
        data.truncate(find(&data, b"startxref", 0).expect("the mark"));
        data.extend(b"2 0 obj (newer) endobj\n");
        assert_eq!(with(&data, |document| document.load(2)), Some(Object::Text(b"newer".to_vec())));
    }

    #[test]
    fn a_wrong_offset_or_length_is_corrected() {
        let (builder, root) = sample(&["Kept words"]);
        let classic = builder.classic(root, "");
        let entry = format!("{:010}", find(&classic, b"5 0 obj", 0).expect("the object"));
        for data in [replace(&classic, entry.as_bytes(), b"0000000009"), replace(&classic, b"/Length ", b"/Length 9")] {
            let read = with(&data, |document| contents(document, 5)).flatten().expect("the content");
            assert!(find(&read, b"Kept words", 0).is_some());
        }
    }

    #[test]
    fn encrypted_and_foreign_files_are_refused() {
        let (builder, root) = sample(&["Hidden words"]);
        let lock = "/Encrypt << /Filter /Standard /V 1 >>";
        let classic = builder.classic(root, lock);
        assert!(with(&classic, |_| ()).is_none());
        assert!(with(&builder.modern(root, lock), |_| ()).is_none());
        assert!(with(&replace(&classic, b"startxref", b"startxxxx"), |_| ()).is_none());
        for data in [&b""[..], b"plain words, not a document", b"%PDF-1.7\nstartxref\n0\n%%EOF"] {
            assert!(with(data, |document| document.root()).flatten().is_none());
        }
    }

    #[test]
    fn loops_between_objects_end() {
        let mut builder = Builder::default();
        let root = builder.object("<< /Type /Catalog /Pages 2 0 R >>".into());
        builder.object("3 0 R".into());
        builder.object("2 0 R".into());
        builder.object("<< /Length 4 0 R >>\nstream\nself\nendstream".into());
        let read = with(&builder.classic(root, ""), |document| {
            (document.resolve(&Object::Reference(2)).into_owned(), contents(document, 4).map(|data| data.starts_with(b"self")))
        });
        assert_eq!(read, Some((Object::Null, Some(true))));
        let looped = replace(&builder.classic(root, "/Prev 00000"), b"/Prev 00000", b"/Prev 1");
        assert!(with(&looped, |_| ()).is_some());
    }
}
