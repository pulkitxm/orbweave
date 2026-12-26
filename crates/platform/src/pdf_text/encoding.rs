const GAP: char = '␀';
const STANDARD: [&str; 7] = [
    " !\u{22}#$%&’()*+,-./0123456789:;<=>?",
    "@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\u{5c}]^_",
    "‘abcdefghijklmnopqrstuvwxyz{|}~␀",
    "␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀",
    "␀¡¢£⁄¥ƒ§¤'“«‹›ﬁﬂ␀–†‡·␀¶•‚„”»…‰␀¿",
    "␀`´ˆ˜¯˘˙¨␀˚¸␀˝˛ˇ\u{2014}␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀",
    "␀Æ␀ª␀␀␀␀ŁØŒº␀␀␀␀␀æ␀␀␀ı␀␀łøœß␀␀␀␀",
];
const MAC_ROMAN: [&str; 7] = [
    " !\u{22}#$%&'()*+,-./0123456789:;<=>?",
    "@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\u{5c}]^_",
    "`abcdefghijklmnopqrstuvwxyz{|}~␀",
    "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü",
    "†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø",
    "¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–\u{2014}“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ",
    "‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ␀ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ",
];
const WIN_ANSI: [&str; 7] = [
    " !\u{22}#$%&'()*+,-./0123456789:;<=>?",
    "@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\u{5c}]^_",
    "`abcdefghijklmnopqrstuvwxyz{|}~•",
    "€•‚ƒ„…†‡ˆ‰Š‹Œ•Ž••‘’“”•–\u{2014}˜™š›œ•žŸ",
    " ¡¢£¤¥¦§¨©ª«¬-®¯°±²³´µ¶·¸¹º»¼½¾¿",
    "ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞß",
    "àáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ",
];
const SYMBOL: [&str; 7] = [
    " !∀#∃%&∋()∗+,−./0123456789:;<=>?",
    "≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_",
    "␀αβχδεφγηιϕκλμνοπθρστυϖωξψζ{|}∼␀",
    "␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀␀",
    "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…␀␀↵",
    "ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓",
    "◊〈®©™∑␀␀␀␀␀␀␀␀␀␀␀〉∫⌠␀⌡␀␀␀␀␀␀␀␀␀␀",
];

const CORK_UPPER: [&str; 4] = [
    "ĂĄĆČĎĚĘĞ•ĽŁŃŇŊŐŔŘŚŠŞŤŢŰŮŸŹŽŻĲİđ§",
    "ăąćčďěęğĺľłńňŋőŕřśšşťţűůÿźžżĳ¡¿£",
    "ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖŒØÙÚÛÜÝÞß",
    "àáâãäåæçèéêëìíîïðñòóôõöœøùúûüýþß",
];

pub(super) fn numbered_glyph(number: u8) -> Option<String> {
    let text = match number {
        11 | 27 => "ff",
        12 | 28 => "fi",
        13 | 29 => "fl",
        14 | 30 => "ffi",
        15 | 31 => "ffl",
        16 => "“",
        17 => "”",
        18 => "„",
        19 => "«",
        20 => "»",
        21 => "–",
        22 => "\u{2014}",
        25 => "ı",
        0x80.. => {
            let row = CORK_UPPER.get(usize::from(number - 0x80) / 32)?;
            return row.chars().nth(usize::from(number) % 32).map(String::from);
        }
        _ => return Encoding::WinAnsi.char(number).map(String::from),
    };
    Some(text.into())
}

const DOCUMENT_ACCENTS: [char; 8] = ['˘', 'ˇ', 'ˆ', '˙', '˝', '˛', '˚', '˜'];
const DOCUMENT_UPPER: [char; 31] = [
    '•', '†', '‡', '…', '\u{2014}', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚', '™', 'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ',
    'Ž', 'ı', 'ł', 'œ', 'š', 'ž',
];

pub(super) fn document_char(code: u8) -> char {
    match code {
        0x18..=0x1f => DOCUMENT_ACCENTS[usize::from(code - 0x18)],
        0x80..=0x9e => DOCUMENT_UPPER[usize::from(code - 0x80)],
        0xa0 => '€',
        _ => code as char,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    Standard,
    MacRoman,
    WinAnsi,
    Symbol,
    Dingbats,
}

impl Encoding {
    pub(super) fn named(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"StandardEncoding" => Self::Standard,
            b"MacRomanEncoding" => Self::MacRoman,
            b"WinAnsiEncoding" | b"PDFDocEncoding" => Self::WinAnsi,
            _ => return None,
        })
    }

    pub(super) fn char(self, code: u8) -> Option<char> {
        let table = match self {
            Self::Standard => &STANDARD,
            Self::MacRoman => &MAC_ROMAN,
            Self::WinAnsi => &WIN_ANSI,
            Self::Symbol => &SYMBOL,
            Self::Dingbats => return dingbat(code),
        };
        let row = table.get(usize::from(code).checked_sub(32)? / 32)?;
        row.chars().nth(usize::from(code) % 32).filter(|ch| *ch != GAP)
    }
}

fn dingbat(code: u8) -> Option<char> {
    let special = match code {
        0x20 => ' ',
        0x25 => '☎',
        0x2a => '☛',
        0x2b => '☞',
        0x48 => '★',
        0x6c => '●',
        0x6e => '■',
        0x73 => '▲',
        0x74 => '▼',
        0x75 => '◆',
        0x77 => '◗',
        0xa8 => '♣',
        0xa9 => '♦',
        0xaa => '♥',
        0xab => '♠',
        0xd5 => '→',
        0xd6 => '↔',
        0xd7 => '↕',
        0xac..=0xb5 => return char::from_u32(0x2460 + u32::from(code) - 0xac),
        0x21..=0x7e => return char::from_u32(0x2700 + u32::from(code) - 0x20),
        0xa1..=0xef | 0xf1..=0xfe => return char::from_u32(0x2700 + u32::from(code) - 0x40),
        _ => return None,
    };
    Some(special)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_complete() {
        for table in [&STANDARD[..], &MAC_ROMAN, &WIN_ANSI, &SYMBOL, &CORK_UPPER] {
            assert!(table.iter().all(|row| row.chars().count() == 32));
        }
    }

    #[test]
    fn numbered_glyphs_follow_the_layout_of_tex_fonts() {
        for (number, text) in [(30, "ffi"), (65, "A"), (0x88, "•"), (0xb0, "ř"), (0xfc, "ü"), (0xff, "ß")] {
            assert_eq!(numbered_glyph(number).as_deref(), Some(text), "{number}");
        }
        assert_eq!(numbered_glyph(5), None);
    }

    #[test]
    fn document_strings_have_their_own_encoding() {
        for (code, ch) in [(0x1b, '˙'), (0x41, 'A'), (0x80, '•'), (0x8d, '“'), (0x9e, 'ž'), (0xa0, '€'), (0xe9, 'é')] {
            assert_eq!(document_char(code), ch, "{code}");
        }
    }

    #[test]
    fn codes_give_the_characters_of_their_encoding() {
        for (encoding, code, ch) in [
            (Encoding::Standard, 0x27, Some('’')),
            (Encoding::Standard, 0xae, Some('ﬁ')),
            (Encoding::Standard, 0x80, None),
            (Encoding::WinAnsi, 0x27, Some('\'')),
            (Encoding::WinAnsi, 0x80, Some('€')),
            (Encoding::WinAnsi, 0xe9, Some('é')),
            (Encoding::WinAnsi, 0x1f, None),
            (Encoding::WinAnsi, 0xff, Some('ÿ')),
            (Encoding::MacRoman, 0x8e, Some('é')),
            (Encoding::Symbol, 0x61, Some('α')),
            (Encoding::Dingbats, 0x33, Some('✓')),
            (Encoding::Dingbats, 0xc0, Some('➀')),
        ] {
            assert_eq!(encoding.char(code), ch, "{encoding:?} {code}");
        }
        assert_eq!(Encoding::named(b"MacExpertEncoding"), None);
    }
}
