mod common;

use std::io::{BufRead, Cursor, Read, Write};
use std::net::{Shutdown, TcpListener};
use std::thread;
use std::time::Duration;

use common::mutate::{Rng, mutate, rounds};
use orbweave_net::client::{ClientRequest, HttpClient};
use orbweave_net::http::parse::{BodyFraming, read_body, read_head, request_framing};
use orbweave_net::http::{HttpError, Limits, Request};

const PIECES: &[&[u8]] = &[
    b"\r\n",
    b"\n",
    b"\r",
    b"\0",
    b" ",
    b"\t",
    b":",
    b";",
    b"0\r\n\r\n",
    b"\r\n\r\n",
    b"Content-Length: 5\r\n",
    b"Content-Length: 0\r\n",
    b"content-length:+3\r\n",
    b"Content-Length: 3, 3\r\n",
    b"Transfer-Encoding: chunked\r\n",
    b"Transfer-Encoding: identity\r\n",
    b"Transfer-Encoding : chunked\r\n",
    b"Transfer-Encoding: x, chunked\r\n",
    b"Expect: 100-continue\r\n",
    b"HTTP/1.1 100 Continue\r\n\r\n",
    b"GET / HTTP/1.1\r\n",
    b"ffffffffffffffff\r\n",
    b"7fffffffffffffff\r\n",
    b"18446744073709551616",
    b"0x1",
    b"-1",
    b"\xff\xfe",
    b"\xc2\xa0",
];

const LIMITS: Limits = Limits { max_head_bytes: 2048, max_headers: 12, max_body_bytes: 4096 };

struct Sample {
    raw: Vec<u8>,
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn chunk(rng: &mut Rng, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        let (piece, left) = rest.split_at(1 + rng.below(rest.len()));
        let size = if rng.one_in(2) { format!("{:x}", piece.len()) } else { format!("{:04X}", piece.len()) };
        out.extend_from_slice(size.as_bytes());
        if rng.one_in(4) {
            out.extend_from_slice(b" ;name=value");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(piece);
        out.extend_from_slice(b"\r\n");
        rest = left;
    }
    out.extend_from_slice(b"0\r\n");
    if rng.one_in(4) {
        out.extend_from_slice(b"X-Trailer: end\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

fn body_and_framing(rng: &mut Rng) -> (Vec<u8>, String, Vec<u8>) {
    let len = rng.below(200);
    let body = rng.bytes(len);
    if rng.one_in(2) {
        let wire = chunk(rng, &body);
        return (body, "Transfer-Encoding: chunked\r\n".into(), wire);
    }
    (body.clone(), format!("Content-Length: {}\r\n", body.len()), body)
}

fn sample(rng: &mut Rng) -> Sample {
    let method = (*rng.pick(&["GET", "POST", "PUT", "M-SEARCH"])).to_owned();
    let target = (*rng.pick(&["/", "/mcp", "/a/b?c=d&e", "/%2e%2e/", "/x?y=/z"])).to_owned();
    let mut headers = vec![("Host".to_owned(), "127.0.0.1:1".to_owned())];
    for index in 0..rng.below(5) {
        headers.push((format!("X-{index}"), (*rng.pick(&["", "v", "a: b", "h\u{e9}", "a\tb"])).to_owned()));
    }
    let (body, framing, wire) = body_and_framing(rng);
    let mut raw = format!("{method} {target} HTTP/1.1\r\n").into_bytes();
    for (name, value) in &headers {
        raw.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    raw.extend_from_slice(framing.as_bytes());
    raw.extend_from_slice(b"\r\n");
    raw.extend_from_slice(&wire);
    Sample { raw, method, target, headers, body }
}

fn read_one(reader: &mut Cursor<Vec<u8>>) -> Result<Option<Request>, HttpError> {
    let Some(mut request) = read_head(reader, &LIMITS)? else { return Ok(None) };
    let framing = request_framing(&request, &LIMITS)?;
    request.body = read_body(reader, framing, &LIMITS)?;
    Ok(Some(request))
}

fn field_lines(head: &[u8]) -> Vec<(String, String)> {
    String::from_utf8(head.to_vec())
        .unwrap()
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .skip_while(|line| line.is_empty())
        .skip(1)
        .take_while(|line| !line.is_empty())
        .map(|line| line.split_once(':').unwrap())
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim_matches([' ', '\t']).to_owned()))
        .collect()
}

fn strict_chunks(wire: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut at = 0;
    let mut body = Vec::new();
    loop {
        let end = at + wire[at..].windows(2).position(|pair| pair == b"\r\n")?;
        let line = std::str::from_utf8(&wire[at..end]).ok()?;
        let digits = line.split_once(';').map_or(line, |(digits, _)| digits.trim_end_matches([' ', '\t']));
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let size = usize::from_str_radix(digits, 16).ok()?;
        at = end + 2;
        if size == 0 {
            break;
        }
        body.extend_from_slice(wire.get(at..at.checked_add(size)?)?);
        at += size;
        if wire.get(at..at + 2)? != b"\r\n" {
            return None;
        }
        at += 2;
    }
    loop {
        let end = at + wire[at..].iter().position(|&b| b == b'\n')?;
        let empty = matches!(&wire[at..end], b"" | b"\r");
        at = end + 1;
        if empty {
            return Some((body, at));
        }
    }
}

#[test]
fn valid_requests_survive_a_pipelined_round_trip() {
    let mut rng = Rng::new(1);
    for round in 0..rounds(3000) {
        let samples: Vec<Sample> = (0..3).map(|_| sample(&mut rng)).collect();
        let mut reader = Cursor::new(samples.iter().flat_map(|s| s.raw.clone()).collect::<Vec<u8>>());
        for expected in &samples {
            let request = read_one(&mut reader).unwrap().unwrap();
            assert_eq!((&request.method, &request.target), (&expected.method, &expected.target), "round {round}");
            assert_eq!(request.body, expected.body, "round {round}");
            for (name, value) in &expected.headers {
                assert_eq!(request.header(name), Some(value.as_str()), "round {round}");
            }
        }
        assert!(read_one(&mut reader).unwrap().is_none());
    }
}

#[test]
fn mutated_requests_never_hide_a_second_request() {
    let mut rng = Rng::new(2);
    let mut accepted = 0;
    for round in 0..rounds(40_000) {
        let valid = sample(&mut rng).raw;
        let raw = mutate(&mut rng, &valid, PIECES);
        let mut reader = Cursor::new(raw.clone());
        let Ok(Some(request)) = read_head(&mut reader, &LIMITS) else { continue };
        let head = reader.position() as usize;
        let shown = raw.escape_ascii().to_string();
        assert!(head <= LIMITS.max_head_bytes);
        assert!(request.headers.len() <= LIMITS.max_headers);
        let fields = field_lines(&raw[..head]);
        assert_eq!(fields.len(), request.headers.len(), "round {round}: {shown}");
        let lengths: Vec<&str> = fields.iter().filter(|(name, _)| name == "content-length").map(|(_, value)| value.as_str()).collect();
        let codings: Vec<&str> = fields.iter().filter(|(name, _)| name == "transfer-encoding").map(|(_, value)| value.as_str()).collect();
        let Ok(framing) = request_framing(&request, &LIMITS) else { continue };
        assert!(lengths.is_empty() || codings.is_empty(), "round {round}: both framings were accepted");
        assert!(codings.len() <= 1 && codings.iter().all(|c| c.eq_ignore_ascii_case("chunked")), "round {round}: {shown}");
        assert!(lengths.iter().all(|l| *l == lengths[0] && l.bytes().all(|b| b.is_ascii_digit())), "round {round}: {shown}");
        let Ok(body) = read_body(&mut reader, framing, &LIMITS) else { continue };
        let used = reader.position() as usize - head;
        assert!(body.len() <= LIMITS.max_body_bytes);
        match framing {
            BodyFraming::Chunked => assert_eq!(strict_chunks(&raw[head..]), Some((body, used)), "round {round}: {shown}"),
            BodyFraming::Length(n) => assert_eq!((used, body.len()), (n, n), "round {round}: {shown}"),
            BodyFraming::Empty | BodyFraming::UntilClose => assert_eq!(used, 0, "round {round}: {shown}"),
        }
        accepted += 1;
    }
    assert!(accepted > 1000, "only {accepted} mutants were accepted");
}

#[test]
fn mutated_chunked_bodies_match_a_strict_decoder() {
    let mut rng = Rng::new(3);
    let mut accepted = 0;
    for round in 0..rounds(60_000) {
        let len = rng.below(60);
        let body = rng.bytes(len);
        let valid = chunk(&mut rng, &body);
        let wire = mutate(&mut rng, &valid, PIECES);
        let mut reader = Cursor::new(wire.clone());
        if let Ok(decoded) = read_body(&mut reader, BodyFraming::Chunked, &LIMITS) {
            assert_eq!(
                strict_chunks(&wire),
                Some((decoded, reader.position() as usize)),
                "round {round}: {:?}",
                wire.escape_ascii().to_string()
            );
            accepted += 1;
        }
    }
    assert!(accepted > 1000, "only {accepted} mutants were accepted");
}

struct Endless {
    pattern: Vec<u8>,
    at: usize,
    served: usize,
}

impl Endless {
    fn new(pattern: &[u8]) -> Endless {
        Endless { pattern: pattern.to_vec(), at: 0, served: 0 }
    }
}

impl Read for Endless {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let available = self.fill_buf()?;
        let n = available.len().min(buf.len());
        buf[..n].copy_from_slice(&available[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for Endless {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        assert!(self.served < 1024 * 1024, "read far past every limit");
        Ok(&self.pattern[self.at..])
    }

    fn consume(&mut self, amount: usize) {
        self.served += amount;
        self.at = (self.at + amount) % self.pattern.len();
    }
}

#[test]
fn endless_input_stops_at_the_limits() {
    for pattern in [&b"a"[..], b"\r\n", b"\n", b"GET / HTTP/1.1\r\n", b"A: b\r\n", b" ", b"\0", b"GET /", b"\xff"] {
        let mut endless = Endless::new(pattern);
        assert!(read_head(&mut endless, &LIMITS).is_err());
        assert!(endless.served <= LIMITS.max_head_bytes + 1, "{pattern:?} read {}", endless.served);
    }
    for pattern in
        [&b"1\r\na\r\n"[..], b"1;x=yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy\r\na\r\n", b"a", b"0", b"0\r\nA: b\r\n", b"fff\r\n"]
    {
        let mut endless = Endless::new(pattern);
        assert!(read_body(&mut endless, BodyFraming::Chunked, &LIMITS).is_err());
        assert!(endless.served <= 64 * 1024, "{pattern:?} read {}", endless.served);
    }
    let mut endless = Endless::new(b"a");
    assert!(matches!(read_body(&mut endless, BodyFraming::UntilClose, &LIMITS), Err(HttpError::Status(413, _))));
    assert!(endless.served <= LIMITS.max_body_bytes + 1);
}

type Answer = (u16, Vec<u8>);

fn response(rng: &mut Rng) -> (Vec<u8>, u16, Vec<u8>) {
    let status = *rng.pick(&[200u16, 201, 400, 404, 500]);
    let (body, framing, wire) = body_and_framing(rng);
    let mut raw = Vec::new();
    if rng.one_in(4) {
        raw.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    raw.extend_from_slice(format!("HTTP/1.1 {status} Some reason\r\nX-A: b\r\n{framing}\r\n").as_bytes());
    raw.extend_from_slice(&wire);
    (raw, status, body)
}

#[test]
fn mutated_responses_end_with_an_answer_or_an_error() {
    let mut rng = Rng::new(4);
    let cases: Vec<(Vec<u8>, Option<Answer>)> = (0..rounds(3000))
        .map(|_| {
            let (raw, status, body) = response(&mut rng);
            if rng.one_in(5) { (raw, Some((status, body))) } else { (mutate(&mut rng, &raw, PIECES), None) }
        })
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let answers: Vec<Vec<u8>> = cases.iter().map(|(raw, _)| raw.clone()).collect();
    let serving = thread::spawn(move || {
        for raw in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Cursor::new(Vec::new());
            let mut buf = [0u8; 1024];
            while !request.get_ref().ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                request.get_mut().extend_from_slice(&buf[..n]);
            }
            let _ = stream.write_all(&raw);
            let _ = stream.shutdown(Shutdown::Write);
        }
    });
    for (raw, expected) in &cases {
        let mut client = HttpClient::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let answer = client.send(&ClientRequest::get("/"));
        if let Some((status, body)) = expected {
            let answer = answer.unwrap();
            assert_eq!((answer.status, &answer.body), (*status, body));
            assert!(client.is_reusable());
        } else if let Err(error) = answer {
            let timed_out = matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock);
            assert!(!timed_out, "{:?}", raw.escape_ascii().to_string());
            assert!(!client.is_reusable());
        }
    }
    serving.join().unwrap();
}
