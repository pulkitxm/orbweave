use std::borrow::Cow;

pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let width = b.len() + 1;
    let mut table = vec![0usize; (a.len() + 1) * width];
    for i in 0..=a.len() {
        table[i * width] = i;
    }
    for (j, cell) in table.iter_mut().enumerate().take(width) {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (table[(i - 1) * width + j] + 1).min(table[i * width + j - 1] + 1).min(table[(i - 1) * width + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(table[(i - 2) * width + j - 2] + 1);
            }
            table[i * width + j] = best;
        }
    }
    table[a.len() * width + b.len()]
}

pub fn closest<'a, I>(input: &str, candidates: I) -> Option<&'a str>
where
    I: IntoIterator<Item = &'a str>,
{
    let length = input.chars().count();
    let limit = (length / 3).max(1);
    let mut best: Option<(usize, &'a str)> = None;
    for candidate in candidates {
        if candidate == input || candidate.chars().count().abs_diff(length) > limit && !candidate.starts_with(input) {
            continue;
        }
        let score = if length >= 3 && candidate.starts_with(input) { 0 } else { edit_distance(input, candidate) };
        if score > limit {
            continue;
        }
        if best.is_none_or(|(current, _)| score < current) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

pub fn did_you_mean<'a, I>(input: &str, candidates: I, prefix: &str) -> String
where
    I: IntoIterator<Item = &'a str>,
{
    closest(input, candidates).map(|found| format!(" (did you mean {prefix}{found}?)")).unwrap_or_default()
}

pub const MAX_ECHO: usize = 80;

pub fn clip(text: &str) -> Cow<'_, str> {
    match text.char_indices().nth(MAX_ECHO) {
        Some((end, _)) => Cow::Owned(format!("{}...", &text[..end])),
        None => Cow::Borrowed(text),
    }
}

pub fn flag_name(field: &str) -> String {
    let mut out = String::with_capacity(field.len() + 4);
    for (index, c) in field.chars().enumerate() {
        if c == '_' {
            out.push('-');
        } else if c.is_ascii_uppercase() {
            if index > 0 && !out.ends_with('-') {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub fn wrap(text: &str, indent: usize, width: usize) -> Vec<String> {
    let pad = " ".repeat(indent);
    let room = width.saturating_sub(indent).max(20);
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > room {
                lines.push(format!("{pad}{line}"));
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(format!("{pad}{line}").trim_end().to_string());
    }
    lines
}

pub fn sentence(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.ends_with(['.', '!', '?']) { trimmed.to_string() } else { format!("{trimmed}.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huge_input_is_not_compared_against_short_candidates() {
        let huge = "x".repeat(4 * 1024 * 1024);
        let mut runs = (0..5).map(|_| {
            let started = std::time::Instant::now();
            assert_eq!(closest(&huge, ["tab", "url", "limit"]), None);
            started.elapsed()
        });
        assert!(runs.any(|took| took < std::time::Duration::from_millis(500)));
    }

    #[test]
    fn long_text_is_clipped_at_a_character_boundary() {
        assert_eq!(clip("short"), "short");
        let clipped = clip(&"\u{e9}".repeat(500)).into_owned();
        assert_eq!(clipped, format!("{}...", "\u{e9}".repeat(MAX_ECHO)));
    }

    #[test]
    fn flag_names_are_kebab_case() {
        assert_eq!(flag_name("maxChars"), "max-chars");
        assert_eq!(flag_name("fullPage"), "full-page");
        assert_eq!(flag_name("wait_until"), "wait-until");
        assert_eq!(flag_name("url"), "url");
    }

    #[test]
    fn distance_counts_edits_and_transpositions() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("abc", ""), 3);
        assert_eq!(edit_distance("format", "formt"), 1);
        assert_eq!(edit_distance("open", "opne"), 1);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn closest_prefers_small_distances() {
        let names = ["format", "full-page", "quality"];
        assert_eq!(closest("formt", names), Some("format"));
        assert_eq!(closest("qualty", names), Some("quality"));
        assert_eq!(closest("zzzzzz", names), None);
    }

    #[test]
    fn closest_accepts_prefixes_of_three_or_more_characters() {
        assert_eq!(closest("scr", ["open", "screenshot"]), Some("screenshot"));
        assert_eq!(closest("s", ["open", "screenshot"]), None);
    }

    #[test]
    fn suggestion_text_is_empty_without_a_match() {
        assert_eq!(did_you_mean("formt", ["format"], "--"), " (did you mean --format?)");
        assert_eq!(did_you_mean("xyz", ["format"], "--"), "");
    }

    #[test]
    fn wrap_breaks_on_word_boundaries() {
        let lines = wrap("one two three four five six", 2, 22);
        assert!(lines.iter().all(|l| l.starts_with("  ")));
        assert_eq!(lines.join(" ").split_whitespace().count(), 6);
        assert_eq!(wrap("short", 4, 100), vec!["    short".to_string()]);
    }

    #[test]
    fn sentence_adds_a_period_once() {
        assert_eq!(sentence("Open a tab"), "Open a tab.");
        assert_eq!(sentence("Open a tab."), "Open a tab.");
        assert_eq!(sentence(""), "");
    }
}
