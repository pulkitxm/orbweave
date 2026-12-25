pub(crate) fn has_scheme(address: &str) -> bool {
    let Some((scheme, _)) = address.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

pub(crate) fn launchable_external(address: &str) -> bool {
    has_scheme(address)
        && address.split_once(':').is_some_and(|(scheme, _)| scheme.len() > 1)
        && !address.chars().any(|c| c.is_control() || c.is_whitespace())
}

const LAUNCH_SCHEMES: [&str; 3] = ["http", "https", "file"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchItem {
    Url(String),
    Path(String),
}

pub(crate) fn launch_items(args: impl IntoIterator<Item = String>, exists: impl Fn(&str) -> bool) -> Vec<LaunchItem> {
    let mut items = Vec::new();
    for arg in args {
        if arg.starts_with('-') {
            continue;
        }
        let scheme = arg.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase());
        if has_scheme(&arg) && scheme.as_deref().is_some_and(|scheme| LAUNCH_SCHEMES.contains(&scheme)) {
            items.push(LaunchItem::Url(arg));
        } else if !arg.is_empty() && exists(&arg) {
            items.push(LaunchItem::Path(arg));
        } else {
            return Vec::new();
        }
    }
    items
}

fn keeps_in_file_url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~/:!$&'()*+,;=@".contains(&byte)
}

pub(crate) fn windows_file_url(absolute: &str) -> String {
    let path = match absolute.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => absolute.strip_prefix(r"\\?\").unwrap_or(absolute).to_string(),
    }
    .replace('\\', "/");
    let (prefix, rest) = match path.strip_prefix("//") {
        Some(share) => ("file://", share.to_string()),
        None => ("file:///", path),
    };
    let mut url = String::from(prefix);
    for byte in rest.bytes() {
        if keeps_in_file_url(byte) {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_must_be_well_formed() {
        assert!(has_scheme("https://example.com"));
        assert!(has_scheme("about:blank"));
        assert!(has_scheme("data:text/html,hi"));
        assert!(has_scheme("view-source+x.y:z"));
        assert!(!has_scheme("example.com"));
        assert!(!has_scheme("1http://x"));
        assert!(!has_scheme(":nothing"));
        assert!(!has_scheme("ht tp://x"));
    }

    #[test]
    fn external_launches_need_a_real_url() {
        assert!(launchable_external("https://example.com/a?b=c"));
        assert!(launchable_external("mailto:ada@example.com"));
        assert!(launchable_external("file:///C:/Users/ada/Downloads/report.pdf"));
        assert!(!launchable_external("calc"));
        assert!(!launchable_external(r"C:\Windows\System32\calc.exe"));
        assert!(!launchable_external("c:/tools/run.bat"));
        assert!(!launchable_external("https://example.com/a b"));
        assert!(!launchable_external("https://example.com/\n"));
        assert!(!launchable_external(""));
    }

    #[test]
    fn launch_arguments_become_urls_only_when_every_one_is_openable() {
        let exists = |path: &str| path == "notes.html" || path == "/tmp/page.html" || path == r"C:\pages\a.html";
        let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_string()).collect::<Vec<_>>();
        assert_eq!(
            launch_items(args(&["--new-window", "https://example.com/a", "notes.html", "FILE:///x"]), exists),
            vec![
                LaunchItem::Url("https://example.com/a".into()),
                LaunchItem::Path("notes.html".into()),
                LaunchItem::Url("FILE:///x".into())
            ]
        );
        assert_eq!(launch_items(args(&[r"C:\pages\a.html"]), exists), vec![LaunchItem::Path(r"C:\pages\a.html".into())]);
        assert_eq!(launch_items(args(&["tab", "open", "https://example.com"]), exists), Vec::new());
        assert_eq!(launch_items(args(&["javascript:alert(1)"]), exists), Vec::new());
        assert_eq!(launch_items(args(&["missing.html"]), exists), Vec::new());
        assert_eq!(launch_items(args(&[]), exists), Vec::new());
    }

    #[test]
    fn windows_paths_become_file_urls() {
        assert_eq!(windows_file_url(r"C:\Users\Ada\My Pages\a#1.html"), "file:///C:/Users/Ada/My%20Pages/a%231.html");
        assert_eq!(windows_file_url(r"\\?\C:\x\y.html"), "file:///C:/x/y.html");
        assert_eq!(windows_file_url(r"\\server\share\doc.html"), "file://server/share/doc.html");
        assert_eq!(windows_file_url(r"\\?\UNC\server\share\doc.html"), "file://server/share/doc.html");
        assert_eq!(windows_file_url("C:\\caf\u{e9}.html"), "file:///C:/caf%C3%A9.html");
    }
}
