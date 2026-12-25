pub(crate) fn origin_of(address: &str) -> String {
    let Some((scheme, rest)) = address.split_once("://") else {
        return address.split_once(':').map(|(scheme, _)| format!("{}:", scheme.to_ascii_lowercase())).unwrap_or_default();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    format!("{}://{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase())
}

pub(crate) fn headless(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_keep_scheme_host_and_port() {
        assert_eq!(origin_of("https://Example.com:8443/path?q#f"), "https://example.com:8443");
        assert_eq!(origin_of("http://user:pw@host.test/x"), "http://host.test");
        assert_eq!(origin_of("file:///tmp/a.html"), "file://");
        assert_eq!(origin_of("about:blank"), "about:");
        assert_eq!(origin_of(""), "");
    }

    #[test]
    fn headless_flag_accepts_truthy_values() {
        assert!(headless(Some("1")));
        assert!(headless(Some("yes")));
        assert!(!headless(Some("0")));
        assert!(!headless(Some("False")));
        assert!(!headless(Some("")));
        assert!(!headless(None));
    }
}
