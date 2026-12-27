use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod url;

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod soup;
#[cfg(target_os = "windows")]
mod winhttp;

#[cfg(target_vendor = "apple")]
use apple as backend;
#[cfg(all(unix, not(target_vendor = "apple")))]
use soup as backend;
#[cfg(target_os = "windows")]
use winhttp as backend;

#[cfg(all(debug_assertions, unix, not(target_vendor = "apple")))]
pub use soup::trust_only;
pub use url::Url;

pub const MAX_REDIRECTS: usize = 10;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const PROGRESS_BYTES: u64 = 256 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

pub fn default_user_agent() -> String {
    format!("orbweave/{}", env!("CARGO_PKG_VERSION"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub timeout: Duration,
    pub user_agent: String,
    pub if_none_match: Option<String>,
    pub range_from: Option<u64>,
    pub if_range: Option<String>,
    pub max_bytes: Option<u64>,
}

impl Request {
    pub fn new(url: impl Into<String>) -> Self {
        Request {
            url: url.into(),
            headers: Vec::new(),
            timeout: DEFAULT_TIMEOUT,
            user_agent: default_user_agent(),
            if_none_match: None,
            range_from: None,
            if_range: None,
            max_bytes: None,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    fn wire_headers(&self) -> Vec<(String, String)> {
        let mut out = vec![("User-Agent".to_string(), self.user_agent.clone())];
        if let Some(tag) = &self.if_none_match {
            out.push(("If-None-Match".into(), tag.clone()));
        }
        if let Some(from) = self.range_from.filter(|&n| n > 0) {
            out.push(("Range".into(), format!("bytes={from}-")));
            if let Some(tag) = &self.if_range {
                out.push(("If-Range".into(), tag.clone()));
            }
        }
        for (name, value) in &self.headers {
            if !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                out.push((name.clone(), value.clone()));
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub final_url: String,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub final_url: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub final_url: String,
    pub length: u64,
    pub resumed: bool,
}

impl Downloaded {
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

#[derive(Debug)]
pub enum HttpsError {
    InvalidUrl(String),
    InsecureUrl(String),
    InsecureRedirect(String),
    TooManyRedirects,
    Timeout,
    Cancelled,
    TooLarge(u64),
    Network(String),
    Io(io::Error),
    Unsupported(String),
}

impl fmt::Display for HttpsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpsError::InvalidUrl(u) => write!(f, "invalid URL {u:?}"),
            HttpsError::InsecureUrl(u) => write!(f, "refusing a non-https URL {u:?}"),
            HttpsError::InsecureRedirect(u) => write!(f, "refusing a redirect to the non-https URL {u:?}"),
            HttpsError::TooManyRedirects => write!(f, "more than {MAX_REDIRECTS} redirects"),
            HttpsError::Timeout => f.write_str("the request timed out"),
            HttpsError::Cancelled => f.write_str("the request was cancelled"),
            HttpsError::TooLarge(limit) => write!(f, "the response is larger than {limit} bytes"),
            HttpsError::Network(m) => write!(f, "network error: {m}"),
            HttpsError::Io(e) => write!(f, "io: {e}"),
            HttpsError::Unsupported(m) => write!(f, "https is unavailable: {m}"),
        }
    }
}

impl std::error::Error for HttpsError {}

impl From<io::Error> for HttpsError {
    fn from(e: io::Error) -> Self {
        HttpsError::Io(e)
    }
}

pub(crate) trait Sink {
    fn head(&mut self, head: &Head) -> Result<bool, HttpsError>;
    fn data(&mut self, chunk: &[u8]) -> Result<(), HttpsError>;
}

pub(crate) struct Exchange<'a> {
    pub url: &'a Url,
    pub headers: &'a [(String, String)],
    pub timeout: Duration,
    pub cancel: &'a AtomicBool,
}

impl Exchange<'_> {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

struct Follow<'a> {
    inner: &'a mut dyn Sink,
    location: Option<String>,
    head: Option<Head>,
}

impl Sink for Follow<'_> {
    fn head(&mut self, head: &Head) -> Result<bool, HttpsError> {
        if is_redirect(head.status)
            && let Some(location) = head.header("location")
        {
            self.location = Some(location.to_string());
            return Ok(false);
        }
        self.head = Some(head.clone());
        self.inner.head(head)
    }

    fn data(&mut self, chunk: &[u8]) -> Result<(), HttpsError> {
        self.inner.data(chunk)
    }
}

pub fn require_https(text: &str) -> Result<Url, HttpsError> {
    let url = Url::parse(text)?;
    if !url.is_https() {
        return Err(HttpsError::InsecureUrl(text.to_string()));
    }
    Ok(url)
}

fn run(request: &Request, cancel: &AtomicBool, sink: &mut dyn Sink) -> Result<Head, HttpsError> {
    let mut url = require_https(&request.url)?;
    let headers = request.wire_headers();
    for _ in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Relaxed) {
            return Err(HttpsError::Cancelled);
        }
        let mut follow = Follow { inner: &mut *sink, location: None, head: None };
        backend::exchange(&Exchange { url: &url, headers: &headers, timeout: request.timeout, cancel }, &mut follow)?;
        if let Some(location) = follow.location {
            let next = url.join(&location)?;
            if !next.is_https() {
                return Err(HttpsError::InsecureRedirect(next.to_string()));
            }
            url = next;
            continue;
        }
        let mut head = follow.head.ok_or_else(|| HttpsError::Network("no response".into()))?;
        head.final_url = url.to_string();
        return Ok(head);
    }
    Err(HttpsError::TooManyRedirects)
}

struct Memory {
    limit: u64,
    body: Vec<u8>,
}

impl Sink for Memory {
    fn head(&mut self, head: &Head) -> Result<bool, HttpsError> {
        if let Some(length) = head.header("content-length").and_then(|v| v.trim().parse::<u64>().ok())
            && length > self.limit
        {
            return Err(HttpsError::TooLarge(self.limit));
        }
        self.body.clear();
        Ok(true)
    }

    fn data(&mut self, chunk: &[u8]) -> Result<(), HttpsError> {
        if self.body.len() as u64 + chunk.len() as u64 > self.limit {
            return Err(HttpsError::TooLarge(self.limit));
        }
        self.body.extend_from_slice(chunk);
        Ok(())
    }
}

pub fn get(request: &Request, max_body: u64) -> Result<Response, HttpsError> {
    let cancel = AtomicBool::new(false);
    let mut sink = Memory { limit: max_body, body: Vec::new() };
    let head = run(request, &cancel, &mut sink)?;
    Ok(Response { status: head.status, headers: head.headers, body: sink.body, final_url: head.final_url })
}

pub fn content_range_start(value: &str) -> Option<u64> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, _) = rest.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    start.trim().parse().ok()
}

struct FileSink<'a> {
    dest: &'a Path,
    range_from: Option<u64>,
    limit: Option<u64>,
    writer: Option<BufWriter<File>>,
    written: u64,
    total: Option<u64>,
    resumed: bool,
    range_mismatch: bool,
    progress: &'a mut dyn FnMut(u64, Option<u64>),
    reported: u64,
    reported_at: Instant,
}

impl Sink for FileSink<'_> {
    fn head(&mut self, head: &Head) -> Result<bool, HttpsError> {
        let length = head.header("content-length").and_then(|v| v.trim().parse::<u64>().ok());
        let start = match (head.status, self.range_from) {
            (206, Some(from)) => {
                if head.header("content-range").and_then(content_range_start) != Some(from) {
                    self.range_mismatch = true;
                    return Ok(false);
                }
                from
            }
            (200, _) => 0,
            _ => return Ok(false),
        };
        self.total = length.map(|n| n.saturating_add(start));
        if let (Some(total), Some(limit)) = (self.total, self.limit)
            && total > limit
        {
            return Err(HttpsError::TooLarge(limit));
        }
        let file = if start > 0 {
            let file = OpenOptions::new().append(true).open(self.dest)?;
            if file.metadata()?.len() != start {
                self.range_mismatch = true;
                return Ok(false);
            }
            file
        } else {
            if let Some(parent) = self.dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            File::create(self.dest)?
        };
        self.resumed = start > 0;
        self.written = start;
        self.reported = start;
        self.writer = Some(BufWriter::with_capacity(64 * 1024, file));
        (self.progress)(self.written, self.total);
        Ok(true)
    }

    fn data(&mut self, chunk: &[u8]) -> Result<(), HttpsError> {
        let Some(writer) = self.writer.as_mut() else { return Ok(()) };
        self.written += chunk.len() as u64;
        if let Some(limit) = self.limit
            && self.written > limit
        {
            return Err(HttpsError::TooLarge(limit));
        }
        writer.write_all(chunk)?;
        if self.written - self.reported >= PROGRESS_BYTES || self.reported_at.elapsed() >= PROGRESS_INTERVAL {
            self.reported = self.written;
            self.reported_at = Instant::now();
            (self.progress)(self.written, self.total);
        }
        Ok(())
    }
}

pub fn download(
    request: &Request,
    dest: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<Downloaded, HttpsError> {
    let mut attempt = request.clone();
    if attempt.range_from.is_some_and(|from| std::fs::metadata(dest).map(|m| m.len() != from).unwrap_or(true)) {
        attempt.range_from = None;
    }
    loop {
        let mut sink = FileSink {
            dest,
            range_from: attempt.range_from.filter(|&n| n > 0),
            limit: attempt.max_bytes,
            writer: None,
            written: 0,
            total: None,
            resumed: false,
            range_mismatch: false,
            progress: &mut *progress,
            reported: 0,
            reported_at: Instant::now(),
        };
        let result = run(&attempt, cancel, &mut sink);
        let writer = sink.writer.take();
        let finished = match writer {
            Some(writer) => {
                let file = writer.into_inner().map_err(|e| HttpsError::Io(e.into_error()))?;
                file.sync_all()?;
                true
            }
            None => false,
        };
        let head = result?;
        if sink.range_mismatch && attempt.range_from.is_some() {
            attempt.range_from = None;
            continue;
        }
        if finished {
            (sink.progress)(sink.written, sink.total);
        }
        return Ok(Downloaded {
            status: head.status,
            headers: head.headers,
            final_url: head.final_url,
            length: if finished { sink.written } else { 0 },
            resumed: sink.resumed,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_headers_carry_conditionals_and_user_agent() {
        let mut request = Request::new("https://a.test/");
        request.if_none_match = Some("\"e1\"".into());
        request.range_from = Some(10);
        request.if_range = Some("\"e2\"".into());
        let request = request.header("Accept", "application/json").header("user-agent", "ignored");
        let headers = request.wire_headers();
        assert_eq!(find_header(&headers, "user-agent"), Some(default_user_agent().as_str()));
        assert!(default_user_agent().starts_with("orbweave/"));
        assert_eq!(find_header(&headers, "if-none-match"), Some("\"e1\""));
        assert_eq!(find_header(&headers, "range"), Some("bytes=10-"));
        assert_eq!(find_header(&headers, "if-range"), Some("\"e2\""));
        assert_eq!(find_header(&headers, "accept"), Some("application/json"));
        assert_eq!(headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("user-agent")).count(), 1);
    }

    #[test]
    fn range_zero_sends_no_range() {
        let mut request = Request::new("https://a.test/");
        request.range_from = Some(0);
        request.if_range = Some("x".into());
        assert_eq!(find_header(&request.wire_headers(), "range"), None);
    }

    #[test]
    fn content_range_parsing() {
        assert_eq!(content_range_start("bytes 100-199/200"), Some(100));
        assert_eq!(content_range_start("bytes 0-0/*"), Some(0));
        assert_eq!(content_range_start("bytes */200"), None);
        assert_eq!(content_range_start("items 1-2/3"), None);
    }

    #[test]
    fn non_https_urls_are_refused_before_any_network() {
        assert!(matches!(get(&Request::new("http://orbweave.pulkit.page/"), 10), Err(HttpsError::InsecureUrl(_))));
        assert!(matches!(get(&Request::new("ftp://a.test/"), 10), Err(HttpsError::InsecureUrl(_))));
        assert!(matches!(get(&Request::new("not a url"), 10), Err(HttpsError::InvalidUrl(_))));
        let cancel = AtomicBool::new(false);
        let dest = std::env::temp_dir().join("ow-never-written");
        assert!(matches!(download(&Request::new("http://a.test/"), &dest, &mut |_, _| {}, &cancel), Err(HttpsError::InsecureUrl(_))));
        assert!(!dest.exists());
    }

    #[test]
    fn a_resumed_download_that_claims_an_endless_rest_is_refused() {
        let dest = std::env::temp_dir().join("ow-never-resumed");
        let mut sink = FileSink {
            dest: &dest,
            range_from: Some(10),
            limit: Some(100),
            writer: None,
            written: 0,
            total: None,
            resumed: false,
            range_mismatch: false,
            progress: &mut |_, _| {},
            reported: 0,
            reported_at: Instant::now(),
        };
        let headers = vec![("content-length".into(), u64::MAX.to_string()), ("content-range".into(), "bytes 10-99/100".into())];
        let head = Head { status: 206, headers, final_url: String::new() };
        assert!(matches!(sink.head(&head), Err(HttpsError::TooLarge(100))));
    }

    #[test]
    fn redirect_detection() {
        for status in [301, 302, 303, 307, 308] {
            assert!(is_redirect(status));
        }
        assert!(!is_redirect(304));
        assert!(!is_redirect(200));
    }
}
