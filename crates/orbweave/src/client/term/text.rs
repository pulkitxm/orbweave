use super::canvas::scroll_region;

const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115f),
    (0x231a, 0x231b),
    (0x2329, 0x232a),
    (0x23e9, 0x23ec),
    (0x23f0, 0x23f0),
    (0x23f3, 0x23f3),
    (0x25fd, 0x25fe),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267f, 0x267f),
    (0x2693, 0x2693),
    (0x26a1, 0x26a1),
    (0x26aa, 0x26ab),
    (0x26bd, 0x26be),
    (0x26c4, 0x26c5),
    (0x26ce, 0x26ce),
    (0x26d4, 0x26d4),
    (0x26ea, 0x26ea),
    (0x26f2, 0x26f3),
    (0x26f5, 0x26f5),
    (0x26fa, 0x26fa),
    (0x26fd, 0x26fd),
    (0x2705, 0x2705),
    (0x270a, 0x270b),
    (0x2728, 0x2728),
    (0x274c, 0x274c),
    (0x274e, 0x274e),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27b0, 0x27b0),
    (0x27bf, 0x27bf),
    (0x2b1b, 0x2b1c),
    (0x2b50, 0x2b50),
    (0x2b55, 0x2b55),
    (0x2e80, 0x303e),
    (0x3041, 0xa4cf),
    (0xa960, 0xa97c),
    (0xac00, 0xd7a3),
    (0xf900, 0xfaff),
    (0xfe10, 0xfe19),
    (0xfe30, 0xfe6f),
    (0xff01, 0xff60),
    (0xffe0, 0xffe6),
    (0x16fe0, 0x1b2ff),
    (0x1f004, 0x1f004),
    (0x1f0cf, 0x1f0cf),
    (0x1f18e, 0x1f18e),
    (0x1f191, 0x1f19a),
    (0x1f200, 0x1f320),
    (0x1f32d, 0x1f335),
    (0x1f337, 0x1f37c),
    (0x1f37e, 0x1f393),
    (0x1f3a0, 0x1f3ca),
    (0x1f3cf, 0x1f3d3),
    (0x1f3e0, 0x1f3f0),
    (0x1f3f4, 0x1f3f4),
    (0x1f3f8, 0x1f43e),
    (0x1f440, 0x1f440),
    (0x1f442, 0x1f4fc),
    (0x1f4ff, 0x1f53d),
    (0x1f54b, 0x1f567),
    (0x1f57a, 0x1f57a),
    (0x1f595, 0x1f596),
    (0x1f5a4, 0x1f5a4),
    (0x1f5fb, 0x1f64f),
    (0x1f680, 0x1f6c5),
    (0x1f6cc, 0x1f6cc),
    (0x1f6d0, 0x1f6df),
    (0x1f6eb, 0x1f6ec),
    (0x1f6f4, 0x1f6fc),
    (0x1f7e0, 0x1f7f0),
    (0x1f90c, 0x1f93a),
    (0x1f93c, 0x1f945),
    (0x1f947, 0x1f9ff),
    (0x1fa70, 0x1faff),
    (0x20000, 0x3fffd),
];
const ZERO: &[(u32, u32)] = &[
    (0x0300, 0x036f),
    (0x0483, 0x0489),
    (0x0591, 0x05bd),
    (0x05bf, 0x05bf),
    (0x05c1, 0x05c2),
    (0x05c4, 0x05c5),
    (0x0610, 0x061a),
    (0x064b, 0x065f),
    (0x0670, 0x0670),
    (0x06d6, 0x06dc),
    (0x06df, 0x06e4),
    (0x0900, 0x0902),
    (0x093c, 0x093c),
    (0x0941, 0x0948),
    (0x094d, 0x094d),
    (0x0e31, 0x0e31),
    (0x0e34, 0x0e3a),
    (0x0e47, 0x0e4e),
    (0x1160, 0x11ff),
    (0x1ab0, 0x1aff),
    (0x1dc0, 0x1dff),
    (0x200b, 0x200f),
    (0x202a, 0x202e),
    (0x2060, 0x206f),
    (0x20d0, 0x20f0),
    (0xfe00, 0xfe0f),
    (0xfe20, 0xfe2f),
    (0xfeff, 0xfeff),
    (0xe0001, 0xe01ef),
];

fn listed(ranges: &[(u32, u32)], code: u32) -> bool {
    let at = ranges.partition_point(|&(_, last)| last < code);
    ranges.get(at).is_some_and(|&(first, _)| first <= code)
}

fn width(character: char) -> usize {
    let code = u32::from(character);
    if code < 0x300 {
        1
    } else if listed(ZERO, code) {
        0
    } else {
        1 + usize::from(listed(WIDE, code))
    }
}

pub fn fit(text: &str, cols: usize) -> String {
    let mut used = 0;
    let mut line: String = text
        .chars()
        .filter(|character| !character.is_control())
        .take_while(|&character| {
            used += width(character);
            used <= cols
        })
        .collect();
    let shown: usize = line.chars().map(width).sum();
    line.extend(std::iter::repeat_n(' ', cols.saturating_sub(shown)));
    line
}

pub fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for source in text.lines() {
        let mut line = String::new();
        let mut used = 0;
        for character in source.chars() {
            let wide = width(character);
            if used + wide > cols.max(1) && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(character);
            used += wide;
        }
        lines.push(line);
    }
    lines
}

pub fn text_rows(shown: &mut Vec<String>, page: Vec<String>, shift: i64) -> String {
    let distance = usize::try_from(shift.unsigned_abs()).unwrap_or(usize::MAX);
    let mut out = String::new();
    if shown.len() == page.len() && distance > 0 && distance < page.len() {
        let mut moved = shown.clone();
        if shift > 0 {
            moved.rotate_left(distance);
            moved[page.len() - distance..].fill(String::new());
        } else {
            moved.rotate_right(distance);
            moved[..distance].fill(String::new());
        }
        let kept = |lines: &[String]| lines.iter().zip(&page).filter(|(old, new)| old == new).count();
        if kept(&moved) > kept(shown) {
            out = scroll_region(shift as i32, page.len() as u16);
            *shown = moved;
        }
    }
    for (row, line) in page.iter().enumerate().filter(|(row, line)| shown.get(*row) != Some(line)) {
        out.push_str(&format!("\x1b[{};1H{line}", row + 1));
    }
    *shown = page;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_text_never_carries_an_escape_code_to_the_terminal() {
        let words: [&[u8]; 9] =
            [b"\x1b[2J", b"\x1b]0;x\x07", b"\r", b"\0", b"\x7f", "\u{9b}31m".as_bytes(), "\u{202e}".as_bytes(), b"\xff", b"\n\n"];
        let mut rng = crate::mutate::Rng::new(63);
        for _ in 0..crate::mutate::rounds(10_000) {
            let page = crate::mutate::mutate(&mut rng, "Plain 漢字 words\nand e\u{301} more 😀 lines".as_bytes(), &words);
            let page: Vec<String> = wrap(&String::from_utf8_lossy(&page), 9).iter().map(|line| fit(line, 9)).collect();
            assert!(page.iter().all(|line| !line.contains(char::is_control)), "{page:?}");
            assert!(page.iter().all(|line| line.chars().map(width).sum::<usize>() == 9), "{page:?}");
        }
    }

    #[test]
    fn lines_are_measured_in_terminal_cells() {
        assert_eq!(fit("abc", 5), "abc  ");
        assert_eq!(fit("漢字かな", 5), "漢字 ");
        assert_eq!(fit("e\u{301}\x1b[31m😀!", 7), "e\u{301}[31m😀");
        assert_eq!(fit("한국어", 6), "한국어");
        assert_eq!(fit("漢", 1), " ");
    }

    #[test]
    fn long_lines_wrap_before_a_wide_character_would_overflow() {
        assert_eq!(wrap("abcdef\n\nxy", 4), vec!["abcd", "ef", "", "xy"]);
        assert_eq!(wrap("a漢字b", 4), vec!["a漢", "字b"]);
        assert_eq!(wrap("cafe\u{301}s", 4), vec!["cafe\u{301}", "s"]);
        assert_eq!(wrap("漢字", 1), vec!["漢", "字"]);
    }

    #[test]
    fn only_rows_that_changed_are_written() {
        let page = |first: u32| (first..first + 6).map(|line| format!("line {line}")).collect::<Vec<_>>();
        let mut shown = Vec::new();
        assert_eq!(text_rows(&mut shown, page(0), 0).matches("line").count(), 6);
        assert_eq!(text_rows(&mut shown, page(0), 0), "");
        assert_eq!(text_rows(&mut shown, page(2), 2), "\x1b[1;6r\x1b[2S\x1b[r\x1b[5;1Hline 6\x1b[6;1Hline 7");
        assert_eq!(text_rows(&mut shown, page(1), -1), "\x1b[1;6r\x1b[1T\x1b[r\x1b[1;1Hline 1");
        assert_eq!(text_rows(&mut shown, page(40), 39).matches("line").count(), 6);
        let mut changed = page(40);
        changed[3] = "other".into();
        assert_eq!(text_rows(&mut shown, changed, 0), "\x1b[4;1Hother");
    }

    #[test]
    fn the_width_tables_are_sorted() {
        for table in [WIDE, ZERO] {
            assert!(table.iter().all(|(first, last)| first <= last));
            assert!(table.windows(2).all(|pair| pair[0].1 < pair[1].0));
        }
    }
}
