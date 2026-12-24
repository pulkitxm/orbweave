use super::HttpsError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
}

impl Url {
    pub fn parse(text: &str) -> Result<Url, HttpsError> {
        let invalid = || HttpsError::InvalidUrl(text.to_string());
        if text.chars().any(|c| c.is_ascii_whitespace() || c.is_ascii_control()) {
            return Err(invalid());
        }
        let (scheme, rest) = text.split_once("://").ok_or_else(invalid)?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return Err(invalid());
        }
        let rest = rest.split('#').next().unwrap_or("");
        let split = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(split);
        if authority.is_empty() || authority.contains('@') {
            return Err(invalid());
        }
        let (host, port) = split_port(authority).ok_or_else(invalid)?;
        let path = if path.is_empty() {
            "/".to_string()
        } else if path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_string()
        };
        Ok(Url { scheme, host: host.to_ascii_lowercase(), port, path })
    }

    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    pub fn port_or_default(&self) -> u16 {
        self.port.unwrap_or(if self.is_https() { 443 } else { 80 })
    }

    pub fn origin(&self) -> String {
        match self.port {
            Some(port) => format!("{}://{}:{port}", self.scheme, self.host),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }

    pub fn join(&self, location: &str) -> Result<Url, HttpsError> {
        let location = location.trim();
        if location.contains("://") {
            return Url::parse(location);
        }
        if let Some(rest) = location.strip_prefix("//") {
            return Url::parse(&format!("{}://{rest}", self.scheme));
        }
        if location.starts_with('/') {
            return Url::parse(&format!("{}{location}", self.origin()));
        }
        let bare = self.path.split('?').next().unwrap_or("/");
        if location.starts_with('?') {
            return Url::parse(&format!("{}{bare}{location}", self.origin()));
        }
        let dir = &bare[..bare.rfind('/').map_or(0, |i| i + 1)];
        Url::parse(&format!("{}{}{location}", self.origin(), if dir.is_empty() { "/" } else { dir }))
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", self.origin(), self.path)
    }
}

fn split_port(authority: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &authority[..end + 2];
        let tail = &rest[end + 1..];
        return match tail.strip_prefix(':') {
            Some(port) => Some((host, Some(port.parse().ok()?))),
            None if tail.is_empty() => Some((host, None)),
            None => None,
        };
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && !host.contains(':') => Some((host, Some(port.parse().ok()?))),
        Some(_) => None,
        None => Some((authority, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_parts() {
        let url = Url::parse("HTTPS://Orbweave.Pulkit.Page:8443/api/v1?x=1#frag").unwrap();
        assert_eq!(url.scheme, "https");
        assert_eq!(url.host, "orbweave.pulkit.page");
        assert_eq!(url.port, Some(8443));
        assert_eq!(url.path, "/api/v1?x=1");
        assert_eq!(url.to_string(), "https://orbweave.pulkit.page:8443/api/v1?x=1");
        assert_eq!(Url::parse("https://a.test").unwrap().path, "/");
        assert_eq!(Url::parse("https://a.test?q").unwrap().path, "/?q");
        assert_eq!(Url::parse("https://[::1]:9/x").unwrap().host, "[::1]");
    }

    #[test]
    fn rejects_bad_urls() {
        for bad in ["", "a.test", "https://", "https://user@a.test/", "https://a.test:x/", "https://a b/", "https://a.test/\n"] {
            assert!(Url::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn joins_locations() {
        let base = Url::parse("https://a.test/dir/file?q=1").unwrap();
        assert_eq!(base.join("https://b.test/x").unwrap().to_string(), "https://b.test/x");
        assert_eq!(base.join("//c.test/y").unwrap().to_string(), "https://c.test/y");
        assert_eq!(base.join("/root").unwrap().to_string(), "https://a.test/root");
        assert_eq!(base.join("other").unwrap().to_string(), "https://a.test/dir/other");
        assert_eq!(base.join("?z=2").unwrap().to_string(), "https://a.test/dir/file?z=2");
        assert_eq!(base.join("http://d.test/").unwrap().scheme, "http");
    }
}
