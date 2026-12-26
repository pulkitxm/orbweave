use std::path::Path;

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

fn keeps_in_file_url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~/:!$&'()*+,;=@".contains(&byte)
}

pub fn file_url(path: &Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    #[cfg(windows)]
    return Some(windows_file_url(&path.to_string_lossy()));
    #[cfg(unix)]
    return Some(encoded("file://", std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str())));
}

#[cfg(any(windows, test))]
fn windows_file_url(absolute: &str) -> String {
    let path = match absolute.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => absolute.strip_prefix(r"\\?\").unwrap_or(absolute).to_string(),
    }
    .replace('\\', "/");
    let (prefix, rest) = match path.strip_prefix("//") {
        Some(share) => ("file://", share.to_string()),
        None => ("file:///", path),
    };
    encoded(prefix, rest.as_bytes())
}

fn encoded(prefix: &str, path: &[u8]) -> String {
    let mut url = String::from(prefix);
    for &byte in path {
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

    #[cfg(unix)]
    #[test]
    fn paths_become_file_urls() {
        assert_eq!(file_url(Path::new("/tmp/My Pages/a#1.html")).as_deref(), Some("file:///tmp/My%20Pages/a%231.html"));
        assert!(file_url(Path::new("notes.html")).is_some_and(|url| url.starts_with("file:///") && url.ends_with("/notes.html")));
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
