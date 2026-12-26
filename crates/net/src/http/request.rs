use std::fmt;
use std::net::SocketAddr;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Headers(Vec<(String, String)>);

const SECRET_HEADERS: &[&str] = &["authorization", "proxy-authorization", "cookie", "set-cookie"];

pub(crate) fn loggable<'a>(name: &str, value: &'a str) -> &'a str {
    if SECRET_HEADERS.iter().any(|secret| secret.eq_ignore_ascii_case(name)) { "[redacted]" } else { value }
}

impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter().map(|(name, value)| (name, loggable(name, value)))).finish()
    }
}

impl Headers {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.0.push((name.into(), value.into()));
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn get_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.0.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn count(&self, name: &str) -> usize {
        self.get_all(name).count()
    }

    pub fn has_token(&self, name: &str, token: &str) -> bool {
        self.get_all(name).flat_map(|v| v.split(',')).any(|t| t.trim_matches([' ', '\t']).eq_ignore_ascii_case(token))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub path: String,
    pub query: String,
    pub minor_version: u8,
    pub headers: Headers,
    pub body: Vec<u8>,
    pub params: Vec<(String, String)>,
    pub peer: Option<SocketAddr>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    pub fn has_token(&self, name: &str, token: &str) -> bool {
        self.headers.has_token(name, token)
    }

    pub fn keep_alive(&self) -> bool {
        self.minor_version >= 1 && !self.has_token("connection", "close")
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn query_param(&self, name: &str) -> Option<String> {
        self.query.split('&').filter_map(|pair| pair.split_once('=').or(Some((pair, "")))).find_map(|(k, v)| {
            let key = percent_decode(k, true)?;
            (key == name).then(|| percent_decode(v, true)).flatten()
        })
    }

    pub fn accepts(&self, mime: &str) -> bool {
        self.headers.get_all("accept").flat_map(|v| v.split(',')).any(|item| {
            let media = item.split(';').next().unwrap_or("").trim();
            media.eq_ignore_ascii_case(mime) || media == "*/*"
        })
    }

    pub fn accepts_explicitly(&self, mime: &str) -> bool {
        self.headers
            .get_all("accept")
            .flat_map(|v| v.split(','))
            .any(|item| item.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(mime))
    }

    pub fn body_text(&self) -> Option<&str> {
        std::str::from_utf8(&self.body).ok()
    }
}

pub fn percent_decode(input: &str, plus_is_space: bool) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hi = hex_value(*bytes.get(i + 1)?)?;
                let lo = hex_value(*bytes.get(i + 2)?)?;
                out.push(hi << 4 | lo);
                i += 3;
            }
            b'+' if plus_is_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_with(headers: &[(&str, &str)]) -> Request {
        let mut h = Headers::new();
        for (k, v) in headers {
            h.push(*k, *v);
        }
        Request { minor_version: 1, headers: h, ..Request::default() }
    }

    #[test]
    fn header_lookup_is_case_insensitive() {
        let r = request_with(&[("Content-Type", "application/json"), ("X-A", "1"), ("x-a", "2")]);
        assert_eq!(r.header("content-type"), Some("application/json"));
        assert_eq!(r.headers.count("X-A"), 2);
    }

    #[test]
    fn token_lists_are_split() {
        let r = request_with(&[("Connection", "keep-alive, Upgrade")]);
        assert!(r.has_token("connection", "upgrade"));
        assert!(!r.has_token("connection", "close"));
        assert!(r.keep_alive());
        assert!(!request_with(&[("Connection", "close")]).keep_alive());
        let mut old = request_with(&[("Connection", "keep-alive")]);
        old.minor_version = 0;
        assert!(!old.keep_alive());
    }

    #[test]
    fn accept_matching() {
        let r = request_with(&[("Accept", "application/json, text/event-stream;q=0.9")]);
        assert!(r.accepts("text/event-stream"));
        assert!(r.accepts_explicitly("application/json"));
        let any = request_with(&[("Accept", "*/*")]);
        assert!(any.accepts("text/event-stream"));
        assert!(!any.accepts_explicitly("text/event-stream"));
    }

    #[test]
    fn query_params_are_decoded() {
        let r = Request { query: "a=1&name=hello%20world&flag&x=a+b".into(), ..Request::default() };
        assert_eq!(r.query_param("name").as_deref(), Some("hello world"));
        assert_eq!(r.query_param("flag").as_deref(), Some(""));
        assert_eq!(r.query_param("x").as_deref(), Some("a b"));
        assert_eq!(r.query_param("missing"), None);
    }

    #[test]
    fn percent_decode_rejects_bad_escapes() {
        assert_eq!(percent_decode("%41%62", false).as_deref(), Some("Ab"));
        assert_eq!(percent_decode("a+b", false).as_deref(), Some("a+b"));
        assert_eq!(percent_decode("%4", false), None);
        assert_eq!(percent_decode("%zz", false), None);
        assert_eq!(percent_decode("%ff", false), None);
    }
}
