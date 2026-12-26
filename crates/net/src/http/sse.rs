use std::io::{self, BufRead, Read, Write};

use super::response::ChunkedWriter;

pub const SSE_HEADERS: &[(&str, &str)] =
    &[("Content-Type", "text/event-stream"), ("Cache-Control", "no-cache"), ("X-Accel-Buffering", "no")];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
    pub id: Option<String>,
    pub retry: Option<u64>,
}

impl SseEvent {
    pub fn data(data: impl Into<String>) -> Self {
        Self { data: data.into(), ..Self::default() }
    }

    pub fn named(event: impl Into<String>, data: impl Into<String>) -> Self {
        Self { event: Some(event.into()), data: data.into(), ..Self::default() }
    }

    pub fn encode(&self) -> String {
        let mut frame = String::with_capacity(self.data.len() + 32);
        if let Some(event) = &self.event {
            frame.push_str("event: ");
            frame.push_str(&single_line(event));
            frame.push('\n');
        }
        if let Some(id) = &self.id {
            frame.push_str("id: ");
            frame.push_str(&single_line(id));
            frame.push('\n');
        }
        if let Some(retry) = self.retry {
            frame.push_str(&format!("retry: {retry}\n"));
        }
        for line in split_lines(&self.data) {
            frame.push_str("data: ");
            frame.push_str(line);
            frame.push('\n');
        }
        frame.push('\n');
        frame
    }
}

fn single_line(s: &str) -> String {
    s.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

fn split_lines(data: &str) -> impl Iterator<Item = &str> {
    data.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).flat_map(|line| line.split('\r'))
}

pub struct SseStream<W: Write> {
    body: ChunkedWriter<W>,
}

impl<W: Write> SseStream<W> {
    pub fn start(inner: W, extra_headers: &[(&str, &str)]) -> io::Result<Self> {
        let mut headers: Vec<(&str, &str)> = SSE_HEADERS.to_vec();
        headers.extend_from_slice(extra_headers);
        Ok(Self { body: ChunkedWriter::start(inner, 200, &headers)? })
    }

    pub fn send(&mut self, event: &SseEvent) -> io::Result<()> {
        self.body.chunk(event.encode().as_bytes())
    }

    pub fn data(&mut self, data: &str) -> io::Result<()> {
        self.send(&SseEvent::data(data))
    }

    pub fn event(&mut self, name: &str, data: &str) -> io::Result<()> {
        self.send(&SseEvent::named(name, data))
    }

    pub fn comment(&mut self, text: &str) -> io::Result<()> {
        let mut frame = String::new();
        for line in split_lines(text) {
            frame.push(':');
            frame.push_str(line);
            frame.push('\n');
        }
        frame.push('\n');
        self.body.chunk(frame.as_bytes())
    }

    pub fn keepalive(&mut self) -> io::Result<()> {
        self.body.chunk(b":\n\n")
    }

    pub fn finish(self) -> io::Result<W> {
        self.body.finish()
    }
}

pub const MAX_EVENT_BYTES: usize = 32 * 1024 * 1024;

pub struct SseReader<R> {
    inner: R,
    last_id: Option<String>,
}

impl<R: BufRead> SseReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, last_id: None }
    }

    pub fn last_event_id(&self) -> Option<&str> {
        self.last_id.as_deref()
    }

    pub fn next_event(&mut self) -> io::Result<Option<SseEvent>> {
        let mut event = SseEvent::default();
        let mut has_data = false;
        let mut has_fields = false;
        let mut line = Vec::new();
        let mut budget = MAX_EVENT_BYTES;
        loop {
            line.clear();
            let n = self.inner.by_ref().take(budget as u64 + 1).read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(None);
            }
            budget = budget.checked_sub(n).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the event is too large"))?;
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line);
            if text.is_empty() {
                budget = MAX_EVENT_BYTES;
                if has_data {
                    event.id = event.id.or_else(|| self.last_id.clone());
                    return Ok(Some(event));
                }
                if has_fields {
                    event = SseEvent::default();
                    has_fields = false;
                }
                continue;
            }
            if text.starts_with(':') {
                continue;
            }
            let (field, value) = match text.split_once(':') {
                Some((f, v)) => (f.to_owned(), v.strip_prefix(' ').unwrap_or(v).to_owned()),
                None => (text.to_string(), String::new()),
            };
            has_fields = true;
            match field.as_str() {
                "event" => event.event = Some(value),
                "data" => {
                    if has_data {
                        event.data.push('\n');
                    }
                    event.data.push_str(&value);
                    has_data = true;
                }
                "id" if !value.contains('\0') => {
                    self.last_id = Some(value.clone());
                    event.id = Some(value);
                }
                "retry" => event.retry = value.parse().ok(),
                _ => {}
            }
        }
    }
}

impl<R: BufRead> Iterator for SseReader<R> {
    type Item = io::Result<SseEvent>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_event().transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn encodes_multiline_data() {
        let e = SseEvent { event: Some("msg".into()), data: "a\nb\r\nc".into(), id: Some("7".into()), retry: None };
        assert_eq!(e.encode(), "event: msg\nid: 7\ndata: a\ndata: b\ndata: c\n\n");
        assert_eq!(SseEvent::named("x\ny", "").encode(), "event: xy\ndata: \n\n");
    }

    #[test]
    fn reader_round_trips_writer_output() {
        let mut wire = Vec::new();
        {
            let mut e = SseEvent::named("progress", "{\"a\":1}\nline2");
            e.id = Some("1".into());
            wire.extend_from_slice(e.encode().as_bytes());
            wire.extend_from_slice(b": keepalive\n\n");
            wire.extend_from_slice(SseEvent::data("plain").encode().as_bytes());
        }
        let mut reader = SseReader::new(Cursor::new(wire));
        let first = reader.next_event().unwrap().unwrap();
        assert_eq!(first.event.as_deref(), Some("progress"));
        assert_eq!(first.data, "{\"a\":1}\nline2");
        let second = reader.next_event().unwrap().unwrap();
        assert_eq!(second.data, "plain");
        assert_eq!(second.id.as_deref(), Some("1"));
        assert!(reader.next_event().unwrap().is_none());
    }

    #[test]
    fn reader_handles_spec_quirks() {
        let wire = "data\n\ndata:no-space\r\n\r\nevent: only\n\nretry: 10\ndata:  two\n\n";
        let events: Vec<SseEvent> = SseReader::new(Cursor::new(wire.as_bytes().to_vec())).map(Result::unwrap).collect();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].data, "");
        assert_eq!(events[1].data, "no-space");
        assert_eq!(events[2].data, " two");
        assert_eq!(events[2].retry, Some(10));
        assert_eq!(events[2].event, None);
    }

    #[test]
    fn stream_writes_chunked_events() {
        let mut out = Vec::new();
        let mut sse = SseStream::start(&mut out, &[]).unwrap();
        sse.data("x").unwrap();
        sse.keepalive().unwrap();
        sse.comment("hi").unwrap();
        sse.finish().unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Content-Type: text/event-stream\r\n"));
        assert!(text.contains("X-Accel-Buffering: no\r\n"));
        assert!(text.contains("9\r\ndata: x\n\n\r\n"));
        assert!(text.contains("3\r\n:\n\n\r\n"));
        assert!(text.ends_with("0\r\n\r\n"));
    }
}
