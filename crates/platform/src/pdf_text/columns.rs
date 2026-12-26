use super::line::Line;

const GUTTER: f64 = 1.0;
const MAX_GAPS: usize = 8;
const SHARED_LINES: usize = 4;
const FIRST_LINES: usize = 32;
const WORDS: usize = 4;
const MAX_DEPTH: usize = 6;
const FILLED: f64 = 0.7;
const MOST: f64 = 0.6;
const STEP: f64 = 1.5;
const LEVEL: f64 = 0.5;

struct Block {
    lines: usize,
    shared: usize,
    gutter: (f64, f64),
}

fn gaps(line: &Line) -> impl Iterator<Item = (f64, f64)> {
    let mut end = f64::NEG_INFINITY;
    let wide = line.pieces.iter().filter_map(move |piece| {
        let before = end;
        end = end.max(piece.to);
        (piece.from - before > GUTTER * line.em && before.is_finite()).then_some((before, piece.from))
    });
    wide.take(MAX_GAPS)
}

fn narrowed(line: &Line, gutter: (f64, f64)) -> Option<(f64, f64)> {
    let shared = |gap: (f64, f64)| (gap.0.max(gutter.0), gap.1.min(gutter.1));
    gaps(line).map(shared).find(|(from, to)| to - from >= GUTTER * line.em)
}

fn beside(line: &Line, gutter: (f64, f64)) -> Option<(f64, f64)> {
    if line.to <= gutter.0 + GUTTER * line.em {
        Some((gutter.0.max(line.to), gutter.1))
    } else if line.from >= gutter.1 - GUTTER * line.em {
        Some((gutter.0, gutter.1.min(line.from)))
    } else {
        None
    }
    .filter(|(from, to)| to - from >= GUTTER * line.em)
}

fn block(lines: &[Line], gutter: (f64, f64)) -> Block {
    let mut found = Block { lines: 1, shared: 1, gutter };
    let mut widest = 0f64;
    for pair in lines.windows(2) {
        if found.lines >= FIRST_LINES && found.shared < SHARED_LINES {
            break;
        }
        let (above, line) = (&pair[0], &pair[1]);
        let Some(step) = above.above(line).filter(|_| line.right_to_left == 0) else { break };
        let usual = if widest > 0.0 { STEP * widest } else { 2.0 * STEP * line.height };
        let level = -LEVEL * line.height;
        if step < level || step > usual {
            break;
        }
        let both = narrowed(line, found.gutter);
        let Some(gutter) = both.or_else(|| beside(line, found.gutter)) else { break };
        found = Block { lines: found.lines + 1, shared: found.shared + usize::from(both.is_some()), gutter };
        widest = widest.max(step);
    }
    found
}

fn cut_index(line: &Line, gutter: (f64, f64)) -> usize {
    line.pieces.iter().position(|piece| piece.from >= gutter.1).unwrap_or(line.pieces.len())
}

fn is_running_text(parts: &[(f64, f64, usize)]) -> bool {
    let (from, to) = parts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(from, to), part| (from.min(part.0), to.max(part.1)));
    let filled = parts.iter().filter(|part| part.1 - part.0 >= FILLED * (to - from)).count();
    let long = parts.iter().filter(|part| part.2 >= WORDS).count();
    let most = MOST * parts.len() as f64;
    parts.len() >= SHARED_LINES && filled as f64 >= most && long as f64 >= most
}

fn holds_two_texts(lines: &[Line], gutter: (f64, f64)) -> bool {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for line in lines {
        let index = cut_index(line, gutter);
        let (before, after) = line.pieces.split_at(index);
        let at = after.first().map_or(line.text.len(), |piece| piece.text);
        let (first, second) = line.text.split_at_checked(at).unwrap_or_default();
        for (side, pieces, text) in [(&mut left, before, first), (&mut right, after, second)] {
            if !pieces.is_empty() {
                let from = pieces.iter().fold(f64::INFINITY, |from, piece| from.min(piece.from));
                let to = pieces.iter().fold(f64::NEG_INFINITY, |to, piece| to.max(piece.to));
                side.push((from, to, text.split_ascii_whitespace().count()));
            }
        }
    }
    is_running_text(&left) && is_running_text(&right)
}

pub(super) fn split_columns(lines: Vec<Line>, depth: usize) -> Vec<Line> {
    let mut blocks = Vec::new();
    let mut start = 0;
    while depth < MAX_DEPTH && start + SHARED_LINES <= lines.len() {
        let rest = &lines[start..];
        let found =
            gaps(&rest[0]).filter(|_| rest[0].right_to_left == 0).map(|gutter| block(rest, gutter)).max_by_key(|block| block.shared);
        let Some(found) = found.filter(|found| found.shared >= SHARED_LINES) else {
            start += 1;
            continue;
        };
        let end = start + found.lines;
        if holds_two_texts(&lines[start..end], found.gutter) {
            blocks.push((start, end, found.gutter));
        }
        start = end;
    }
    if blocks.is_empty() {
        return lines;
    }
    let mut ordered = Vec::with_capacity(lines.len() + blocks.len());
    let mut lines = lines.into_iter();
    let mut taken = 0;
    for (start, end, gutter) in blocks {
        ordered.extend(lines.by_ref().take(start - taken));
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for line in lines.by_ref().take(end - start) {
            match cut_index(&line, gutter) {
                0 => right.push(line),
                index if index == line.pieces.len() => left.push(line),
                index => {
                    let (first, second) = line.cut(index);
                    left.push(first);
                    right.push(second);
                }
            }
        }
        ordered.extend(split_columns(left, depth + 1));
        ordered.extend(split_columns(right, depth + 1));
        taken = end;
    }
    ordered.extend(lines);
    ordered
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Builder, FONT};
    use super::super::tests::read;

    const LEFT: [&str; 5] = [
        "The rivers and the hills went",
        "on for many miles before the",
        "first village came in sight of",
        "the travellers who were tired",
        "and hungry after the long day",
    ];
    const RIGHT: [&str; 5] = [
        "Another story begins on the",
        "right side of the page and it",
        "has nothing at all to do with",
        "the one on the left which is",
        "about travellers in the rain",
    ];

    fn rows(columns: &[&[&str]]) -> Option<String> {
        let mut content = String::from("BT /F1 10 Tf 40 700 Td (A title over all of the columns that is long) Tj ET ");
        for row in 0..columns.iter().map(|column| column.len()).max().unwrap_or(0) {
            for (index, column) in columns.iter().enumerate() {
                if let Some(text) = column.get(row) {
                    content.push_str(&format!("BT /F1 10 Tf {} {} Td ({text}) Tj ET ", 40 + index * 180, 680 - row * 12));
                }
            }
        }
        content.push_str("BT /F1 10 Tf 40 590 Td (Closing words that go below both of the columns) Tj ET");
        let mut builder = Builder::default();
        let root = builder.pages(FONT, &[content]);
        read(&builder.classic(root, ""))
    }

    fn expected(columns: &[&[&str]]) -> Option<String> {
        let body: Vec<String> = columns.iter().map(|column| column.join("\n")).collect();
        Some(format!("A title over all of the columns that is long\n{}\nClosing words that go below both of the columns", body.join("\n")))
    }

    #[test]
    fn columns_drawn_row_by_row_are_read_one_after_the_other() {
        assert_eq!(rows(&[&LEFT, &RIGHT]), expected(&[&LEFT, &RIGHT]));
        assert_eq!(rows(&[&LEFT[..4], &RIGHT]), expected(&[&LEFT[..4], &RIGHT]));
        assert_eq!(rows(&[&LEFT, &RIGHT[..4]]), expected(&[&LEFT, &RIGHT[..4]]));
        assert_eq!(rows(&[&LEFT, &RIGHT, &LEFT]), expected(&[&LEFT, &RIGHT, &LEFT]));
    }

    #[test]
    fn tables_and_short_blocks_stay_in_rows() {
        let table: [&[&str]; 2] =
            [&["Blue paper", "Red pens", "White glue", "Long ruler"], &["For letters", "For tests", "For cups", "For lines"]];
        let read = rows(&table).expect("the table");
        assert!(read.contains("Blue paper For letters\nRed pens For tests\n"), "{read}");
        let short = rows(&[&LEFT[..2], &RIGHT[..2]]).expect("the rows");
        assert!(short.contains("went Another"), "{short}");
        let priced = rows(&[&LEFT, &["1.00", "2.00", "3.00", "4.00", "5.00"]]).expect("the rows");
        assert!(priced.contains("went 1.00\n"), "{priced}");
    }
}
