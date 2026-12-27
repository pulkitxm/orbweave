use std::time::{Duration, Instant};

use super::testing::{Builder, DYNAMIC, FONT, LOCKS, dynamic_plain, lzw_encode, random, replace, sample, stream, zlib_fixed, zlib_stored};

const VARIATIONS: usize = 8000;
const NOTED: &str = "Name: Ada\nAgree ✔\nTyped\nBeta";
const RUN_LIMIT: Duration = Duration::from_millis(500);
const RUN_ALLOWED: Duration = Duration::from_secs(5);

pub(super) fn read(data: &[u8]) -> Option<String> {
    super::read(data, Duration::from_secs(60))
}

fn hex(data: &[u8]) -> Vec<u8> {
    data.iter().flat_map(|byte| format!("{byte:02x}").into_bytes()).chain(*b">").collect()
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for group in data.chunks(4) {
        let mut bytes = [0; 4];
        bytes[..group.len()].copy_from_slice(group);
        let value = u32::from_be_bytes(bytes);
        let digits = [4, 3, 2, 1, 0].map(|power| (value / 85u32.pow(power) % 85) as u8 + b'!');
        out.extend(&digits[..=group.len()]);
    }
    out.extend(b"~>");
    out
}

fn runs(data: &[u8]) -> Vec<u8> {
    data.chunks(128).flat_map(|chunk| [&[chunk.len() as u8 - 1], chunk].concat()).chain([128]).collect()
}

fn with_content(dict: &str, content: &[u8]) -> Vec<u8> {
    let (mut builder, root) = sample(&[""]);
    builder.set(5, stream(dict, content));
    builder.classic(root, "")
}

fn composite() -> (Builder, u32) {
    let font = "<< /Type /Font /Subtype /Type0 /BaseFont /Any /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>";
    let mut builder = Builder::default();
    let root = builder.pages(font, &["BT /F1 12 Tf 72 700 Td <000100020003> Tj 0 -14 Td <0004> Tj ET".into()]);
    builder.object("<< /Type /Font /Subtype /CIDFontType2 /DW 500 /W [1 [600 600] 3 4 700] >>".into());
    let map = b"1 begincodespacerange <0000> <ffff> endcodespacerange 2 beginbfrange <0001> <0002> [<65e5> <672c>] <0003> <0004> [<8a9e> <D83DDE00>] endbfrange";
    builder.object(stream("/Filter /FlateDecode", &zlib_fixed(map)));
    (builder, root)
}

fn with_forms() -> (Builder, u32) {
    let content = "q BT /F1 12 Tf 72 700 Td [(Pa) 20 (ge) -400 (words)] TJ ET Q /X0 Do BI /W 1 /H 1 ID \u{1} EI";
    let mut builder = Builder::default();
    let root = builder.pages(FONT, &[content.into()]);
    let resources = "<< /Font << /F1 3 0 R >> /XObject << /X0 6 0 R >> >>";
    builder.set(4, format!("<< /Type /Page /Parent 2 0 R /Resources {resources} /Contents 5 0 R >>").into());
    let form = b"/Span << /ActualText (real) >> BDC BT /F1 12 Tf 72 600 Td (fake) Tj ET EMC";
    builder.object(stream("/Type /XObject /Subtype /Form /Matrix [1 0 0 1 0 0]", form));
    (builder, root)
}

fn with_notes() -> (Builder, u32) {
    let mut builder = Builder::default();
    let root = builder.pages(FONT, &["BT /F1 12 Tf 50 700 Td (Name:) Tj 0 -40 Td (Agree) Tj ET".into()]);
    let notes = [
        "<< /Subtype /Widget /Rect [100 695 200 715] /AP << /N 7 0 R >> /Parent 6 0 R >>",
        "<< /Subtype /Widget /FT /Btn /AS /Yes /Rect [100 655 115 670] /AP << /N << /Yes 8 0 R >> >> >>",
        "<< /Subtype /FreeText /Rect [50 600 200 620] /Contents (Typed) >>",
    ];
    builder.set(1, "<< /Type /Catalog /Pages 2 0 R /AcroForm << /DR << /Font << /F1 3 0 R >> >> >> >>".into());
    let list = notes.join(" ");
    builder.set(4, format!("<< /Type /Page /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R /Annots [{list} 9 0 R] >>").into());
    builder.object("<< /FT /Tx /V (Ada) /Kids [] >>".into());
    builder.object(stream("/Subtype /Form /BBox [0 0 100 20] /Matrix [1 0 0 1 0 0]", b"BT /F1 12 Tf 2 5 Td (Ada) Tj ET"));
    builder.object(stream("/Subtype /Form /BBox [0 0 15 15]", b"0 0 m 9 9 l S"));
    builder.object("<< /Subtype /Widget /FT /Ch /V (b) /Opt [[(b) (Beta)]] /Rect [50 560 200 580] /MK << /R 0 >> >>".into());
    (builder, root)
}

fn locked_files() -> Vec<(Vec<u8>, &'static str)> {
    let mut files = Vec::new();
    for (index, lock) in LOCKS.into_iter().enumerate() {
        let (mut builder, root) = with_notes();
        let trailer = builder.lock(lock);
        let data = if index % 2 == 0 { builder.classic(root, &trailer) } else { builder.modern(root, &trailer) };
        files.push((data, NOTED));
    }
    files
}

fn valid_files() -> Vec<(Vec<u8>, &'static str)> {
    let (plain, root) = sample(&["First page", "Second page"]);
    let mut update = Builder::default();
    update.set(5, stream("", b"BT /F1 12 Tf (Changed page) Tj ET"));
    let classic = plain.classic(root, "");
    let (cjk, cjk_root) = composite();
    let (forms, forms_root) = with_forms();
    let show = b"BT /F1 12 Tf (Packed words) Tj ET";
    let (notes, notes_root) = with_notes();
    let mut files = locked_files();
    files.extend([
        (update.append(&classic, root, ""), "Changed page\n\nSecond page"),
        (classic, "First page\n\nSecond page"),
        (plain.modern(root, ""), "First page\n\nSecond page"),
        (plain.hybrid(root), "First page\n\nSecond page"),
        (cjk.classic(cjk_root, ""), "日本語\n😀"),
        (cjk.modern(cjk_root, ""), "日本語\n😀"),
        (forms.classic(forms_root, ""), "Page words\nreal"),
        (forms.hybrid(forms_root), "Page words\nreal"),
        (with_content("/Filter [/ASCII85Decode /LZWDecode]", &ascii85(&lzw_encode(show, true))), "Packed words"),
        (with_content("/Filter [/AHx /Fl]", &hex(&zlib_stored(show))), "Packed words"),
        (notes.classic(notes_root, ""), NOTED),
        (notes.modern(notes_root, ""), NOTED),
    ]);
    files
}

#[test]
fn every_kind_of_file_gives_its_text() {
    for (index, (data, text)) in valid_files().iter().enumerate() {
        assert_eq!(read(data).as_deref(), Some(*text), "file {index}");
    }
}

#[test]
fn every_filter_and_chain_gives_the_content() {
    let show = b"BT /F1 12 Tf (Packed words) Tj ET";
    let late = "/Filter /LZWDecode /DecodeParms << /EarlyChange 0 >>";
    let row = show.len();
    let png =
        [&[1u8], &show.iter().scan(0u8, |left, byte| Some(byte.wrapping_sub(std::mem::replace(left, *byte)))).collect::<Vec<u8>>()[..]];
    let predicted = format!("/Filter [/FlateDecode] /DecodeParms [<< /Predictor 15 /Columns {row} >>]");
    let tiff = format!("/Filter /FlateDecode /DecodeParms << /Predictor 2 /Columns {row} >>");
    for (dict, content) in [
        ("/Filter /FlateDecode", zlib_fixed(show)),
        ("/Filter /LZWDecode", lzw_encode(show, true)),
        (late, lzw_encode(show, false)),
        ("/Filter /ASCII85Decode", ascii85(show)),
        ("/Filter /ASCIIHexDecode", hex(show)),
        ("/Filter /RunLengthDecode", runs(show)),
        ("/Filter [/ASCIIHexDecode /ASCII85Decode /RunLengthDecode /FlateDecode]", hex(&ascii85(&runs(&zlib_fixed(show))))),
        (predicted.as_str(), zlib_fixed(&png.concat())),
        (tiff.as_str(), zlib_fixed(png[1])),
    ] {
        assert_eq!(read(&with_content(dict, &content)).as_deref(), Some("Packed words"), "{dict}");
    }
    let commented = [b"BT /F1 12 Tf (dynamic) Tj ET %".to_vec(), replace(&dynamic_plain(), b"\n", b" ")].concat();
    assert_eq!(read(&with_content("", &commented)).as_deref(), Some("dynamic"));
    assert_eq!(read(&with_content("/Filter /FlateDecode", &DYNAMIC)), None);
}

#[test]
fn content_split_over_streams_is_one_program() {
    let (mut builder, root) = sample(&["unused"]);
    builder.set(4, "<< /Type /Page /Resources << /Font << /F1 3 0 R >> >> /Contents [6 0 R 7 0 R] >>".into());
    builder.object(stream("", b"BT /F1 12 Tf (one"));
    builder.set(6, stream("", b"BT /F1 12 Tf"));
    builder.object(stream("", b"(joined) Tj ET"));
    assert_eq!(read(&builder.classic(root, "")).as_deref(), Some("joined"));
}

#[test]
fn pages_keep_their_own_fonts_under_one_name() {
    let (mut builder, root) = sample(&["a", "a"]);
    builder.object("<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>".into());
    builder.set(6, "<< /Type /Page /Resources << /Font << /F1 8 0 R >> >> /Contents 7 0 R >>".into());
    assert_eq!(read(&builder.classic(root, "")).as_deref(), Some("a\n\nα"));
}

#[test]
fn files_without_readable_text_are_refused() {
    let (builder, root) = sample(&["Hidden words"]);
    let lock = "/ID [<00> <00>] /Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <41> /U <41> >>";
    let locked = builder.classic(root, lock);
    let damaged = replace(&locked, b"startxref", b"startxxxx");
    let (scan, scan_root) = sample(&["", ""]);
    let no_unicode = replace(&composite().0.classic(1, ""), b"/ToUnicode", b"/ToNothing");
    for data in [locked, builder.modern(root, lock), damaged, scan.classic(scan_root, ""), no_unicode, b"plain words".to_vec(), Vec::new()]
    {
        assert_eq!(read(&data), None);
    }
}

#[test]
fn a_truncated_file_gives_the_pages_that_are_left() {
    let (builder, root) = sample(&["First page", "Second page"]);
    let data = builder.classic(root, "");
    let cut = super::document::find(&data, b"7 0 obj", 0).expect("the last content");
    assert_eq!(read(&data[..cut]).as_deref(), Some("First page"));
    let body = super::document::find(&data, b"4 0 obj", 0).expect("the first page");
    let loose = [&b"%PDF-1.4\n3 0 obj\n"[..], FONT.as_bytes(), b"\nendobj\n", &data[body..cut]].concat();
    assert_eq!(read(&loose).as_deref(), Some("First page"));
}

fn within_limits(data: &[u8]) -> Option<String> {
    let start = Instant::now();
    let text = super::read(data, RUN_LIMIT);
    assert!(start.elapsed() < RUN_ALLOWED, "{:?}", start.elapsed());
    text
}

#[test]
fn files_built_to_exhaust_the_reader_are_refused() {
    let mut builder = Builder::default();
    let content = "/X0 Do ".repeat(50);
    let root = builder.pages(FONT, std::slice::from_ref(&content));
    let names: String = (0..10).map(|index| format!("/X{index} {} 0 R ", 6 + index)).collect();
    builder.set(4, format!("<< /Type /Page /Resources << /XObject << {names} >> >> /Contents 5 0 R >>").into());
    for index in 1..=10 {
        builder.object(stream("/Subtype /Form", format!("/X{index} Do ").repeat(50).as_bytes()));
    }
    assert_eq!(within_limits(&builder.classic(root, "")), None);

    let bomb = zlib_fixed(&vec![b' '; 70 << 20]);
    assert!(bomb.len() < 1 << 20);
    assert_eq!(within_limits(&with_content("/Filter /FlateDecode", &bomb)), None);

    let (mut noted, root) = with_notes();
    let shown = "/Subtype /Form /BBox [0 0 9 9] /Resources << /Font << /F1 3 0 R >> >>";
    noted.set(7, stream(shown, "BT /F1 12 Tf (Ada) Tj ET ".repeat(200).as_bytes()));
    noted.set(4, format!("<< /Type /Page /Contents 5 0 R /Annots [{}] >>", "10 0 R 9 0 R ".repeat(100_000)).into());
    noted.object("<< /Subtype /Widget /Rect [100 695 200 715] /AP << /N 7 0 R >> >>".into());
    let _ = within_limits(&noted.classic(root, ""));

    let steps: String = (0..60_000).map(|step| format!("{} -0.1 Td (a) Tj 30 0 Td (b) Tj ", if step % 2 == 0 { 90 } else { 60 })).collect();
    let _ = within_limits(&with_content("", format!("BT /F1 1 Tf {steps} ET").as_bytes()));
    let back: String = (0..60_000).map(|step| format!("1 0 0 1 {} {} Tm (ab) Tj 30 0 Td (cd) Tj ", step * 100, -step)).collect();
    let _ = within_limits(&with_content("", format!("BT /F1 1 Tf {back} ET").as_bytes()));

    let (mut wide, root) = sample(&["x"]);
    wide.set(2, format!("<< /Kids [{}] >>", "2 0 R 4 0 R ".repeat(200_000)).into());
    let _ = within_limits(&wide.classic(root, ""));

    let _ = within_limits(&b"1 0 obj /XRef stream\nendstream ".repeat(100_000));
    let _ = within_limits(&b"trailer(".repeat(100_000));
    let _ = within_limits(&b"1 0 obj <</A[".repeat(100_000));
}

#[test]
fn a_crowded_dictionary_cannot_hold_up_the_reader() {
    let mut crowded = Builder::default();
    let root = crowded.pages(FONT, &["/A Do ".repeat(50_000)]);
    let names: String = (0..200_000).map(|index| format!("/N{index} {index} ")).collect();
    crowded.set(4, format!("<< /Type /Page /Resources << /XObject << {names} >> >> /Contents 5 0 R >>").into());
    let data = crowded.classic(root, "");
    let start = Instant::now();
    let _ = super::read(&data, 2 * RUN_LIMIT);
    assert!(start.elapsed() < RUN_ALLOWED, "{:?}", start.elapsed());
}

#[test]
fn text_over_the_output_limit_is_cut_and_not_refused() {
    let line = format!("1 0 0 1 0 -5 cm BT /F1 1 Tf ({}) Tj ET ", "words ".repeat(5000));
    let mut builder = Builder::default();
    let root = builder.pages(FONT, &[line.repeat(20)]);
    builder.set(2, format!("<< /Kids [{}] >>", "4 0 R ".repeat(4)).into());
    let text = read(&builder.classic(root, "")).expect("the text");
    assert!(text.len() > super::OUTPUT_LIMIT / 2 && text.len() < super::OUTPUT_LIMIT * 2, "{}", text.len());
}

fn damage(data: &mut Vec<u8>, next: &mut impl FnMut() -> u64) {
    const WORDS: [&[u8]; 20] = [
        b"/AP",
        b"/Parent 6 0 R",
        b"/Rect",
        b"/Encrypt",
        b"endobj",
        b" 0 R",
        b"<<",
        b">>",
        b"stream\n",
        b"endstream",
        b"[",
        b"]",
        b"99999999999999999999",
        b"-1",
        b"/Length",
        b"/Kids",
        b"/W",
        b"(",
        b"/Filter",
        b"\xff\xff\xff\xff",
    ];
    let mut pick = |limit: usize| next() as usize % limit.max(1);
    let at = pick(data.len());
    match pick(8) {
        0 if pick(4) == 0 => data.truncate(at),
        1 => {
            let end = (at + pick(200)).min(data.len());
            data.drain(at..end);
        }
        2 => {
            let word = WORDS[pick(WORDS.len())];
            data.splice(at..at, word.iter().copied());
        }
        3 => {
            let end = (at + pick(200)).min(data.len());
            let copy = data[at..end].to_vec();
            data.splice(at..at, copy);
        }
        4 | 5 => {
            if let Some(digit) = data[at..].iter_mut().find(|byte| byte.is_ascii_digit()) {
                *digit = b'0' + pick(10) as u8;
            }
        }
        _ => {
            if let Some(byte) = data.get_mut(at) {
                *byte = pick(256) as u8;
            }
        }
    }
}

#[test]
fn damaged_files_never_panic_or_run_long() {
    let files = valid_files();
    let mut readable = 0;
    for seed in 0..VARIATIONS {
        let mut next = random(seed as u64 + 1);
        let mut data = files[seed % files.len()].0.clone();
        for _ in 0..1 + next() % 12 {
            damage(&mut data, &mut next);
        }
        let start = Instant::now();
        readable += usize::from(super::read(&data, RUN_LIMIT).is_some());
        assert!(start.elapsed() < RUN_ALLOWED, "seed {seed} took {:?}", start.elapsed());
    }
    assert!(readable > VARIATIONS / 4, "{readable}");
}
