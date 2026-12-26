use std::collections::{BTreeMap, HashMap};

pub(super) const DYNAMIC: [u8; 686] = [
    120, 218, 93, 214, 77, 142, 219, 48, 12, 5, 224, 189, 79, 145, 19, 24, 226, 175, 164, 227, 76, 59, 93, 116, 83, 160, 29, 204, 253, 75,
    75, 52, 252, 152, 77, 22, 1, 225, 200, 239, 35, 169, 180, 215, 215, 223, 239, 143, 127, 191, 62, 95, 191, 191, 94, 237, 245, 241, 231,
    51, 62, 127, 126, 255, 200, 47, 206, 131, 176, 128, 86, 1, 61, 5, 116, 30, 140, 5, 186, 10, 248, 41, 24, 231, 33, 88, 48, 87, 129, 60,
    5, 220, 207, 67, 203, 111, 248, 42, 209, 167, 196, 245, 60, 12, 75, 216, 86, 137, 193, 57, 216, 206, 195, 177, 70, 246, 99, 28, 126,
    137, 252, 60, 122, 57, 237, 62, 77, 127, 106, 68, 229, 60, 6, 214, 248, 126, 165, 241, 212, 24, 241, 121, 76, 172, 25, 59, 151, 249,
    212, 116, 158, 17, 93, 43, 239, 213, 118, 188, 4, 249, 198, 119, 87, 196, 53, 99, 206, 148, 49, 102, 145, 72, 154, 74, 212, 164, 251,
    100, 4, 105, 83, 231, 8, 156, 164, 230, 185, 223, 146, 48, 116, 154, 17, 59, 213, 220, 231, 78, 140, 20, 113, 52, 178, 167, 26, 126,
    166, 79, 16, 191, 72, 143, 252, 201, 43, 82, 62, 15, 8, 180, 205, 48, 160, 130, 192, 35, 207, 7, 12, 58, 41, 28, 168, 64, 8, 231, 251,
    34, 197, 144, 176, 160, 89, 225, 51, 63, 224, 240, 97, 225, 193, 197, 67, 211, 131, 193, 99, 44, 15, 46, 30, 170, 251, 121, 12, 30,
    147, 253, 234, 252, 218, 250, 35, 155, 31, 61, 154, 107, 128, 112, 1, 49, 222, 47, 204, 130, 253, 75, 30, 34, 92, 68, 172, 239, 4, 89,
    177, 19, 6, 7, 9, 23, 18, 79, 18, 198, 137, 48, 191, 102, 130, 139, 137, 223, 79, 116, 236, 153, 248, 157, 40, 44, 40, 253, 62, 35,
    160, 68, 131, 140, 80, 225, 162, 210, 239, 183, 30, 165, 187, 44, 88, 184, 206, 200, 29, 35, 176, 176, 202, 8, 23, 41, 46, 51, 93, 164,
    97, 31, 46, 24, 41, 48, 51, 161, 5, 96, 120, 246, 25, 50, 82, 39, 165, 101, 235, 8, 208, 8, 119, 191, 150, 83, 157, 149, 150, 205, 40,
    96, 35, 54, 37, 108, 164, 78, 11, 101, 123, 11, 224, 200, 148, 22, 56, 98, 117, 158, 83, 71, 64, 71, 121, 92, 19, 35, 94, 43, 115, 4,
    5, 71, 198, 221, 130, 71, 10, 15, 73, 14, 181, 128, 143, 53, 183, 240, 145, 241, 182, 37, 242, 221, 113, 108, 116, 244, 0, 146, 2, 68,
    150, 139, 71, 64, 40, 94, 157, 66, 72, 235, 38, 243, 36, 210, 134, 75, 122, 17, 105, 221, 101, 158, 171, 81, 9, 135, 113, 114, 24, 105,
    53, 234, 185, 104, 21, 140, 186, 182, 17, 70, 90, 141, 70, 174, 109, 5, 163, 62, 173, 93, 23, 201, 219, 70, 203, 75, 64, 193, 104, 88,
    60, 32, 42, 235, 78, 107, 105, 164, 96, 52, 105, 221, 42, 90, 183, 26, 221, 247, 19, 24, 205, 46, 18, 70, 90, 247, 26, 183, 60, 39,
    206, 80, 139, 249, 13, 36, 45, 72, 28, 109, 179, 75, 1, 137, 168, 217, 12, 37, 45, 74, 172, 45, 19, 157, 88, 26, 233, 5, 147, 181, 186,
    128, 147, 201, 90, 185, 40, 151, 147, 21, 39, 246, 124, 170, 149, 75, 135, 221, 2, 202, 10, 84, 140, 226, 62, 171, 225, 158, 211, 230,
    45, 164, 76, 234, 102, 207, 4, 12, 55, 157, 142, 209, 131, 202, 10, 21, 207, 140, 213, 112, 215, 89, 215, 117, 247, 23, 43, 185, 173,
    12, 183, 157, 251, 186, 130, 172, 254, 7, 160, 108, 0, 171, 251, 206, 175, 127, 2, 214, 223, 110, 151, 60, 43, 106, 69, 179, 204, 208,
    178, 122, 17, 73, 182, 170, 161, 214, 52, 186, 254, 23, 88, 189, 139, 52, 251, 223, 112, 235, 53, 147, 30, 90, 255, 1, 49, 197, 173,
    202,
];

pub(super) fn dynamic_plain() -> Vec<u8> {
    (0..60u32).flat_map(|n| format!("{n} squared is {} and {n} cubed is {}.\n", n * n, n * n * n).into_bytes()).collect()
}

pub(super) fn random(seed: u64) -> impl FnMut() -> u64 {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state >> 8
    }
}

pub(super) fn zlib_stored(plain: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = if plain.is_empty() { vec![plain] } else { plain.chunks(65_535).collect() };
    for (index, chunk) in chunks.iter().enumerate() {
        let length = chunk.len() as u16;
        out.push(u8::from(index + 1 == chunks.len()));
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(*chunk);
    }
    out.extend([0; 4]);
    out
}

#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    held: u32,
    count: u32,
}

impl BitWriter {
    fn low_first(&mut self, value: u32, bits: u32) {
        self.held |= value << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.out.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    fn high_first(&mut self, value: u32, bits: u32) {
        self.low_first(value.reverse_bits() >> (32 - bits), bits);
    }

    fn literal(&mut self, symbol: u32) {
        match symbol {
            0..144 => self.high_first(0x30 + symbol, 8),
            144..256 => self.high_first(0x190 + symbol - 144, 9),
            256..280 => self.high_first(symbol - 256, 7),
            _ => self.high_first(0xc0 + symbol - 280, 8),
        }
    }
}

pub(super) fn zlib_fixed(plain: &[u8]) -> Vec<u8> {
    let mut bits = BitWriter { out: vec![0x78, 0x01], ..BitWriter::default() };
    bits.low_first(0b011, 3);
    let mut seen: HashMap<&[u8], usize> = HashMap::new();
    let mut at = 0;
    while at < plain.len() {
        let key = plain.get(at..at + 3);
        let earlier = key.and_then(|key| seen.insert(key, at)).filter(|earlier| at - earlier <= 4);
        let length = earlier.map_or(0, |earlier| (0..258).take_while(|step| plain.get(at + step) == plain.get(earlier + step)).count());
        let length = length.min(plain.len() - at);
        if let Some(earlier) = earlier.filter(|_| length == 258 || (3..=10).contains(&length)) {
            if length == 258 {
                bits.literal(285);
            } else {
                bits.literal(254 + length as u32);
            }
            bits.high_first((at - earlier - 1) as u32, 5);
            at += length;
        } else {
            bits.literal(u32::from(plain[at]));
            at += 1;
        }
    }
    bits.literal(256);
    bits.low_first(0, 7);
    bits.out.extend([0; 4]);
    bits.out
}

pub(super) fn lzw_encode(plain: &[u8], early: bool) -> Vec<u8> {
    let (mut out, mut held, mut count) = (Vec::new(), 0u32, 0u32);
    let mut emit = |code: u32, width: u32| {
        held = held << width | code;
        count += width;
        while count >= 8 {
            count -= 8;
            out.push((held >> count) as u8);
            held &= (1 << count) - 1;
        }
    };
    let width_of = |next: u32| match next + u32::from(early) {
        0..512 => 9,
        512..1024 => 10,
        1024..2048 => 11,
        _ => 12,
    };
    let mut table: HashMap<(u32, u8), u32> = HashMap::new();
    let mut next = 258;
    let mut current: Option<u32> = None;
    emit(256, 9);
    for byte in plain {
        let Some(prefix) = current else {
            current = Some(u32::from(*byte));
            continue;
        };
        if let Some(code) = table.get(&(prefix, *byte)) {
            current = Some(*code);
            continue;
        }
        emit(prefix, width_of(next - u32::from(next > 258)));
        table.insert((prefix, *byte), next);
        next += 1;
        current = Some(u32::from(*byte));
        if next == 4094 {
            emit(u32::from(*byte), width_of(next - 1));
            emit(256, width_of(next));
            table.clear();
            next = 258;
            current = None;
        }
    }
    if let Some(prefix) = current {
        emit(prefix, width_of(next - u32::from(next > 258)));
        next += 1;
    }
    emit(257, width_of(next - 1));
    emit(0, 7);
    out
}

pub(super) fn replace(data: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        if data[at..].starts_with(from) {
            out.extend(to);
            at += from.len();
        } else {
            out.push(data[at]);
            at += 1;
        }
    }
    out
}

pub(super) fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend(data);
    out.extend(b"\nendstream");
    out
}

#[derive(Default, Clone)]
pub(super) struct Builder {
    objects: BTreeMap<u32, Vec<u8>>,
}

pub(super) const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";

pub(super) fn sample(pages: &[&str]) -> (Builder, u32) {
    let contents: Vec<String> = pages.iter().map(|text| format!("BT /F1 12 Tf 72 700 Td ({text}) Tj ET")).collect();
    let mut builder = Builder::default();
    let root = builder.pages(FONT, &contents);
    (builder, root)
}

impl Builder {
    pub(super) fn set(&mut self, number: u32, body: Vec<u8>) {
        self.objects.insert(number, body);
    }

    pub(super) fn object(&mut self, body: Vec<u8>) -> u32 {
        let number = self.next();
        self.set(number, body);
        number
    }

    pub(super) fn next(&self) -> u32 {
        self.objects.keys().last().map_or(1, |last| last + 1)
    }

    pub(super) fn pages(&mut self, font: &str, contents: &[String]) -> u32 {
        let kids: String = (0..contents.len()).map(|index| format!("{} 0 R ", 4 + index * 2)).collect();
        let root = self.object("<< /Type /Catalog /Pages 2 0 R >>".into());
        self.object(format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", contents.len()).into());
        self.object(font.into());
        for content in contents {
            let own = self.next() + 1;
            self.object(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {own} 0 R >>"
                )
                .into(),
            );
            self.object(stream("", content.as_bytes()));
        }
        root
    }

    fn write(&self, out: &mut Vec<u8>) -> BTreeMap<u32, usize> {
        let mut offsets = BTreeMap::new();
        for (number, body) in &self.objects {
            offsets.insert(*number, out.len());
            out.extend(format!("{number} 0 obj\n").bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        offsets
    }

    fn table(offsets: &BTreeMap<u32, usize>) -> String {
        offsets.iter().map(|(number, offset)| format!("{number} 1\n{offset:010} 00000 n \n")).collect()
    }

    pub(super) fn classic(&self, root: u32, trailer: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let offsets = self.write(&mut out);
        let start = out.len();
        let table = Self::table(&offsets);
        out.extend(
            format!(
                "xref\n0 1\n0000000000 65535 f \n{table}trailer\n<< /Size {} /Root {root} 0 R {trailer} >>\nstartxref\n{start}\n%%EOF\n",
                self.next()
            )
            .bytes(),
        );
        out
    }

    pub(super) fn append(&self, base: &[u8], root: u32, table: &str) -> Vec<u8> {
        let previous = base.windows(5).rposition(|window| window == b"xref\n").and_then(|_| {
            let mark = base.windows(9).rposition(|window| window == b"startxref")?;
            std::str::from_utf8(&base[mark + 9..]).ok()?.split_whitespace().next()?.parse::<usize>().ok()
        });
        let mut out = base.to_vec();
        let offsets = self.write(&mut out);
        let start = out.len();
        let entries = Self::table(&offsets);
        let trailer = format!("trailer\n<< /Size 99 /Root {root} 0 R /Prev {} >>", previous.expect("a base table"));
        out.extend(format!("xref\n{table}{entries}{trailer}\nstartxref\n{start}\n%%EOF\n").bytes());
        out
    }

    fn pack(&self) -> (Self, u32, Vec<u32>) {
        let (mut head, mut body, mut inside) = (String::new(), Vec::new(), Vec::new());
        let mut rest = Self::default();
        for (number, object) in &self.objects {
            if object.ends_with(b"endstream") {
                rest.set(*number, object.clone());
            } else {
                head.push_str(&format!("{number} {} ", body.len()));
                body.extend(object);
                body.push(b' ');
                inside.push(*number);
            }
        }
        let holder = self.next();
        let dict = format!("/Type /ObjStm /N {} /First {} /Filter /FlateDecode", inside.len(), head.len());
        rest.set(holder, stream(&dict, &zlib_fixed(&[head.as_bytes(), &body].concat())));
        (rest, holder, inside)
    }

    fn rows(offsets: &BTreeMap<u32, usize>, holder: u32, inside: &[u32]) -> BTreeMap<u32, [u8; 6]> {
        let row = |kind: u8, second: u32, third: u8| {
            let [a, b, c, d] = second.to_be_bytes();
            [kind, a, b, c, d, third]
        };
        let direct = offsets.iter().map(|(number, offset)| (*number, row(1, *offset as u32, 0)));
        let packed = inside.iter().enumerate().map(|(index, number)| (*number, row(2, holder, index as u8)));
        direct.chain(packed).collect()
    }

    fn cross_stream(rows: &BTreeMap<u32, [u8; 6]>, extra: &str) -> Vec<u8> {
        let ranges: String = rows.keys().map(|number| format!("{number} 1 ")).collect();
        let mut previous = [0u8; 6];
        let mut coded = Vec::new();
        for row in rows.values() {
            coded.push(2);
            coded.extend(row.iter().zip(previous).map(|(value, above)| value.wrapping_sub(above)));
            previous = *row;
        }
        let parms = "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 6 >>";
        stream(&format!("/Type /XRef /Size 999 /W [1 4 1] /Index [{ranges}] {parms} {extra}"), &zlib_fixed(&coded))
    }

    pub(super) fn modern(&self, root: u32, trailer: &str) -> Vec<u8> {
        let (rest, holder, inside) = self.pack();
        let mut out = b"%PDF-1.5\n".to_vec();
        let offsets = rest.write(&mut out);
        let start = out.len();
        let rows = Self::rows(&offsets, holder, &inside);
        out.extend(format!("{} 0 obj\n", holder + 1).bytes());
        out.extend(Self::cross_stream(&rows, &format!("/Root {root} 0 R {trailer}")));
        out.extend(format!("\nendobj\nstartxref\n{start}\n%%EOF\n").bytes());
        out
    }

    pub(super) fn hybrid(&self, root: u32) -> Vec<u8> {
        let (rest, holder, inside) = self.pack();
        let mut out = b"%PDF-1.4\n".to_vec();
        let offsets = rest.write(&mut out);
        let hidden = out.len();
        let rows = Self::rows(&BTreeMap::new(), holder, &inside);
        out.extend(format!("{} 0 obj\n", holder + 1).bytes());
        out.extend(Self::cross_stream(&rows, ""));
        out.extend(b"\nendobj\n");
        let start = out.len();
        let free: String = inside.iter().map(|number| format!("{number} 1\n0000000000 00000 f \n")).collect();
        let trailer = format!("trailer\n<< /Size 999 /Root {root} 0 R /XRefStm {hidden} >>");
        out.extend(format!("xref\n{free}{}{trailer}\nstartxref\n{start}\n%%EOF\n", Self::table(&offsets)).bytes());
        out
    }
}
