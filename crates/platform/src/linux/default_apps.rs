use crate::default_browser::{APP_ID, APP_NAME, APP_SUMMARY};

const DEFAULTS: &str = "Default Applications";
const GENERATED: &str = "X-Orbweave-Generated=true";

pub(crate) const KINDS: [(&str, &str); 7] = [
    ("http", "x-scheme-handler/http"),
    ("https", "x-scheme-handler/https"),
    ("html", "text/html"),
    ("xhtml", "application/xhtml+xml"),
    ("svg", "image/svg+xml"),
    ("webp", "image/webp"),
    ("pdf", "application/pdf"),
];

fn section_of(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.strip_suffix(']')
}

fn pair(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    line.split_once('=').map(|(key, value)| (key.trim(), value.trim()))
}

fn apps(value: &str) -> impl Iterator<Item = &str> {
    value.split(';').map(str::trim).filter(|app| !app.is_empty())
}

fn joined(lines: Vec<String>) -> String {
    if lines.is_empty() { String::new() } else { lines.join("\n") + "\n" }
}

fn rewrite(text: &str, section: &str, mut edit: impl FnMut(&str, &str) -> Option<String>) -> Vec<String> {
    let mut inside = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        if let Some(name) = section_of(line) {
            inside = name == section;
        } else if inside && let Some((key, value)) = pair(line) {
            lines.extend(
                edit(key, value)
                    .map(|value| if value == *pair(line).unwrap_or_default().1 { line.to_string() } else { format!("{key}={value}") }),
            );
            continue;
        }
        lines.push(line.to_string());
    }
    lines
}

pub(crate) fn with_defaults(text: &str, id: &str) -> String {
    let mut missing: Vec<&str> = KINDS.iter().map(|(_, mime)| *mime).collect();
    let mut lines = rewrite(text, DEFAULTS, |key, value| {
        if !KINDS.iter().any(|(_, mime)| *mime == key) {
            return Some(value.to_string());
        }
        let position = missing.iter().position(|mime| *mime == key)?;
        missing.remove(position);
        let others = apps(value).filter(|app| *app != id);
        Some(std::iter::once(id).chain(others).map(|app| format!("{app};")).collect())
    });
    let added = missing.iter().map(|mime| format!("{mime}={id};"));
    match lines.iter().position(|line| section_of(line) == Some(DEFAULTS)) {
        Some(header) => {
            lines.splice(header + 1..header + 1, added);
        }
        None => {
            if lines.last().is_some_and(|line| !line.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{DEFAULTS}]"));
            lines.extend(added);
        }
    }
    joined(lines)
}

pub(crate) fn without_app(text: &str, id: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for section in [DEFAULTS, "Added Associations", "Removed Associations"] {
        lines = rewrite(&joined(lines), section, |_, value| {
            if !apps(value).any(|app| app == id) {
                return Some(value.to_string());
            }
            let kept: String = apps(value).filter(|app| *app != id).map(|app| format!("{app};")).collect();
            (!kept.is_empty()).then_some(kept)
        });
    }
    let bare = lines.iter().all(|line| line.trim().is_empty() || section_of(line).is_some());
    if bare { String::new() } else { joined(lines) }
}

pub(crate) fn without_kde_browser(text: &str, id: &str) -> String {
    joined(rewrite(text, "General", |key, value| (key != "BrowserApplication" || value != id).then(|| value.to_string())))
}

pub(crate) fn default_app<'a>(lists: &'a [String], mime: &str, installed: impl Fn(&str) -> bool) -> Option<&'a str> {
    lists.iter().find_map(|text| {
        let mut inside = false;
        let mut found = None;
        for line in text.lines() {
            if let Some(name) = section_of(line) {
                inside = name == DEFAULTS;
            } else if inside
                && let Some((key, value)) = pair(line)
                && key == mime
            {
                found = apps(value).find(|app| installed(app));
            }
        }
        found
    })
}

pub(crate) fn exec_word(path: &str) -> String {
    let path = path.replace('%', "%%");
    if path.chars().all(|c| c.is_ascii_alphanumeric() || "_./+-%".contains(c)) {
        return path;
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

pub(crate) fn desktop_entry(exe: &str, icon: &str) -> String {
    let exe = exec_word(exe);
    let types: String = KINDS.iter().rev().map(|(_, mime)| format!("{mime};")).collect();
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.5\nName={APP_NAME}\nGenericName=Web Browser\nComment={APP_SUMMARY}\nExec={exe} %U\n\
         Icon={icon}\nTerminal=false\nCategories=Network;WebBrowser;\nKeywords=browser;web;internet;agent;\nMimeType={types}x-scheme-handler/orbweave;\n\
         StartupNotify=true\nStartupWMClass={APP_ID}\nActions=new-window;\n{GENERATED}\n\n\
         [Desktop Action new-window]\nName=New Window\nExec={exe} --new-window\n"
    )
}

pub(crate) fn is_generated(entry: &str) -> bool {
    entry.lines().any(|line| line.trim() == GENERATED)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "page.pulkit.orbweave.desktop";
    const PACKAGED: &str = include_str!("../../../../packaging/linux/page.pulkit.orbweave.desktop");

    #[test]
    fn an_empty_list_gets_every_kind() {
        let text = with_defaults("", ID);
        assert!(text.starts_with("[Default Applications]\nx-scheme-handler/http=page.pulkit.orbweave.desktop;\n"), "{text}");
        for (_, mime) in KINDS {
            assert_eq!(default_app(std::slice::from_ref(&text), mime, |_| true), Some(ID));
        }
        assert_eq!(with_defaults(&text, ID), text);
        assert_eq!(without_app(&text, ID), "");
    }

    #[test]
    fn the_previous_choice_stays_behind_ours_and_comes_back() {
        let before = "# mine\n[Added Associations]\ntext/html=other.desktop;\n\n[Default Applications]\ntext/html=fox.desktop\ntext/plain = edit.desktop\n";
        let after = with_defaults(before, ID);
        assert!(after.contains("\ntext/html=page.pulkit.orbweave.desktop;fox.desktop;\n"), "{after}");
        assert!(after.starts_with("# mine\n[Added Associations]\ntext/html=other.desktop;\n\n[Default Applications]\n"), "{after}");
        assert!(after.contains("\ntext/plain = edit.desktop\n"), "{after}");
        assert_eq!(after.matches("text/html=").count(), 2);
        let removed = without_app(&after, ID);
        assert_eq!(removed, before.replace("fox.desktop\n", "fox.desktop;\n"));
    }

    #[test]
    fn repeated_keys_collapse_into_one() {
        let after = with_defaults("[Default Applications]\ntext/html=a.desktop\ntext/html=b.desktop\n", ID);
        assert_eq!(after.matches("text/html=").count(), 1);
    }

    #[test]
    fn removal_leaves_lists_without_us_alone() {
        let text = "[Default Applications]\ntext/html=fox.desktop\n";
        assert_eq!(without_app(text, ID), text);
        let kde = "[General]\nBrowserApplication=page.pulkit.orbweave.desktop\nfont=Sans\n\n[Other]\nBrowserApplication=page.pulkit.orbweave.desktop\n";
        assert_eq!(without_kde_browser(kde, ID), "[General]\nfont=Sans\n\n[Other]\nBrowserApplication=page.pulkit.orbweave.desktop\n");
    }

    #[test]
    fn the_first_list_with_an_installed_app_decides() {
        let lists = [
            "[Default Applications]\ntext/html=gone.desktop\n",
            "[Added Associations]\ntext/html=x.desktop\n[Default Applications]\ntext/html=gone.desktop;fox.desktop;\n",
        ]
        .map(str::to_string);
        assert_eq!(default_app(&lists, "text/html", |app| app != "gone.desktop"), Some("fox.desktop"));
        assert_eq!(default_app(&lists, "text/html", |_| false), None);
        assert_eq!(default_app(&lists, "image/webp", |_| true), None);
    }

    #[test]
    fn exec_words_are_quoted_as_the_desktop_entry_format_wants() {
        assert_eq!(exec_word("/opt/orbweave/bin/orbweave"), "/opt/orbweave/bin/orbweave");
        assert_eq!(exec_word("/home/ada/My Apps/orbweave"), "\"/home/ada/My Apps/orbweave\"");
        assert_eq!(exec_word("/a%b"), "/a%%b");
        assert_eq!(exec_word("/a $b"), r#""/a \\$b""#);
        assert_eq!(exec_word(r"/a \b"), r#""/a \\\\b""#);
    }

    #[test]
    fn a_generated_entry_matches_the_packaged_one() {
        let entry = desktop_entry("orbweave", APP_ID);
        assert!(is_generated(&entry) && !is_generated(PACKAGED));
        assert_eq!(entry.replace("X-Orbweave-Generated=true\n", ""), PACKAGED.replace("\r\n", "\n"));
    }
}
