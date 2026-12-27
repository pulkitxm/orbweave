use std::path::{Path, PathBuf};

pub fn downloads_dir() -> PathBuf {
    orbweave_sys::paths::home_dir().join("Downloads")
}

pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' => '_',
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        "download".to_string()
    } else if reserved_device_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

fn reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|rest| {
                matches!(rest, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}")
            })
        })
}

pub fn is_attachment_disposition(disposition: &str) -> bool {
    disposition.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn without_counter(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, extension) = split_extension(name);
    let counted = stem
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(original, count)| !original.is_empty() && count.parse::<u32>().is_ok());
    counted.map(|(original, _)| format!("{original}{extension}")).filter(|original| taken(original)).unwrap_or_else(|| name.to_string())
}

pub fn unique_path(dir: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let name = sanitize_file_name(name);
    let first = dir.join(&name);
    if !exists(&first) {
        return first;
    }
    let (stem, extension) = split_extension(&name);
    let mut counter = 1u32;
    loop {
        let candidate = dir.join(format!("{stem} ({counter}){extension}"));
        if !exists(&candidate) {
            return candidate;
        }
        counter += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_counter_is_dropped_only_when_it_was_added_for_a_taken_name() {
        let taken = |name: &str| name == "report.txt";
        assert_eq!(without_counter("report (1).txt", taken), "report.txt");
        assert_eq!(without_counter("report (12).txt", taken), "report.txt");
        for name in ["report.txt", "other (1).txt", "report (a).txt", " (1).txt", "report (1) x.txt"] {
            assert_eq!(without_counter(name, taken), name);
        }
    }

    #[test]
    fn sanitizes_separators_controls_and_dots() {
        assert_eq!(sanitize_file_name("a/b:c.txt"), "a_b_c.txt");
        assert_eq!(sanitize_file_name("..hidden"), "hidden");
        assert_eq!(sanitize_file_name("name. "), "name");
        assert_eq!(sanitize_file_name("\u{0}"), "_");
        assert_eq!(sanitize_file_name("   "), "download");
        assert_eq!(sanitize_file_name("a<b>c\"d|e?f*g.txt"), "a_b_c_d_e_f_g.txt");
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_file_name("com1.tar.gz"), "_com1.tar.gz");
        assert_eq!(sanitize_file_name("lpt9"), "_lpt9");
        assert_eq!(sanitize_file_name("console.log"), "console.log");
        assert_eq!(sanitize_file_name("com10.txt"), "com10.txt");
        assert_eq!(sanitize_file_name(""), "download");
    }

    #[test]
    fn attachment_dispositions_are_recognised() {
        assert!(is_attachment_disposition("attachment"));
        assert!(is_attachment_disposition("Attachment; filename=\"a.pdf\""));
        assert!(is_attachment_disposition("  attachment ;filename=x"));
        assert!(!is_attachment_disposition("inline; filename=\"a.pdf\""));
        assert!(!is_attachment_disposition("filename=attachment"));
        assert!(!is_attachment_disposition(""));
    }

    #[test]
    fn unique_paths_count_up_before_the_extension() {
        let dir = Path::new("/d");
        let taken: HashSet<PathBuf> = ["/d/report.pdf", "/d/report (1).pdf", "/d/README"].iter().map(PathBuf::from).collect();
        let exists = |p: &Path| taken.contains(p);
        assert_eq!(unique_path(dir, "new.pdf", exists), PathBuf::from("/d/new.pdf"));
        assert_eq!(unique_path(dir, "report.pdf", exists), PathBuf::from("/d/report (2).pdf"));
        assert_eq!(unique_path(dir, "README", exists), PathBuf::from("/d/README (1)"));
    }
}
