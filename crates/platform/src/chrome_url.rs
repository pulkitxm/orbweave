pub const CHROME_SCHEME: &str = "orbweave";
pub const CHROME_HOST: &str = "chrome";

pub fn chrome_url(path: &str) -> String {
    format!("{CHROME_SCHEME}://{CHROME_HOST}/{}", path.trim_start_matches('/'))
}

pub fn is_chrome_url(url: &str) -> bool {
    url.get(..CHROME_SCHEME.len() + 1).is_some_and(|prefix| prefix.eq_ignore_ascii_case(&format!("{CHROME_SCHEME}:")))
}

pub fn chrome_request_path(url: &str) -> Option<String> {
    let scheme_end = url.find("://")?;
    if !url[..scheme_end].eq_ignore_ascii_case(CHROME_SCHEME) {
        return None;
    }
    let rest = &url[scheme_end + 3..];
    let (host, path) = match rest.find('/') {
        Some(slash) => (&rest[..slash], &rest[slash + 1..]),
        None => (rest, ""),
    };
    if !host.eq_ignore_ascii_case(CHROME_HOST) {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let decoded = percent_decode(path)?;
    if decoded.split('/').any(|segment| segment == "..") {
        return None;
    }
    Some(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            out.push(high << 4 | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_chrome_urls_without_double_slashes() {
        assert_eq!(chrome_url("index.html"), "orbweave://chrome/index.html");
        assert_eq!(chrome_url("/ui/app.js"), "orbweave://chrome/ui/app.js");
    }

    #[test]
    fn recognises_the_scheme_case_insensitively() {
        assert!(is_chrome_url("orbweave://chrome/x"));
        assert!(is_chrome_url("OrbWeave://chrome/x"));
        assert!(!is_chrome_url("https://example.com"));
        assert!(!is_chrome_url("orb"));
    }

    #[test]
    fn extracts_decoded_paths_without_query_or_fragment() {
        assert_eq!(chrome_request_path("orbweave://chrome/index.html?x=1#top").as_deref(), Some("index.html"));
        assert_eq!(chrome_request_path("orbweave://chrome/a%20b/c.css").as_deref(), Some("a b/c.css"));
        assert_eq!(chrome_request_path("orbweave://chrome").as_deref(), Some(""));
        assert_eq!(chrome_request_path("orbweave://chrome/").as_deref(), Some(""));
    }

    #[test]
    fn rejects_other_hosts_schemes_traversal_and_bad_escapes() {
        assert_eq!(chrome_request_path("orbweave://other/index.html"), None);
        assert_eq!(chrome_request_path("https://chrome/index.html"), None);
        assert_eq!(chrome_request_path("orbweave://chrome/../secret"), None);
        assert_eq!(chrome_request_path("orbweave://chrome/%2e%2e/secret"), None);
        assert_eq!(chrome_request_path("orbweave://chrome/%zz"), None);
        assert_eq!(chrome_request_path("orbweave://chrome/%ff"), None);
    }
}
