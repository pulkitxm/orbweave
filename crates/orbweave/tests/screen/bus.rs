use std::io::{BufRead, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::Duration;

const ANSWER: Duration = Duration::from_secs(5);
const START: Duration = Duration::from_secs(25);
const DAEMON: &str = "org.freedesktop.DBus";
const FIXED: usize = 16;
const REPLY: u8 = 2;
const REFUSAL: u8 = 3;
const PATH: i64 = 1;
const MEMBER: i64 = 3;
const REPLY_TO: i64 = 5;
const SENDER: i64 = 7;
const SIGNATURE: i64 = 8;

pub enum Arg<'a> {
    Text(&'a str),
    Signed(i32),
    Unsigned(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text(String),
    Number(i64),
    List(Vec<Item>),
}

impl Item {
    pub fn text(&self) -> Option<&str> {
        if let Item::Text(text) = self { Some(text) } else { None }
    }

    pub fn number(&self) -> Option<i64> {
        if let Item::Number(number) = self { Some(*number) } else { None }
    }

    pub fn list(&self) -> &[Item] {
        if let Item::List(list) = self { list } else { &[] }
    }
}

pub struct Message {
    kind: u8,
    reply_to: i64,
    pub sender: String,
    pub path: String,
    pub member: String,
    pub items: Option<Vec<Item>>,
}

pub struct Bus {
    stream: BufReader<UnixStream>,
    serial: u32,
}

impl Bus {
    pub fn join(address: &str) -> Bus {
        let (kind, rest) = address.strip_prefix("unix:").and_then(|address| address.split_once('=')).expect("a unix bus");
        let place = rest.split(',').next().expect("a place");
        let stream = match kind {
            "abstract" => UnixStream::connect_addr(&SocketAddr::from_abstract_name(place).expect("a name")),
            _ => UnixStream::connect(place),
        };
        let mut stream = BufReader::new(stream.expect("the bus"));
        stream.get_ref().set_read_timeout(Some(ANSWER)).expect("a time limit");
        stream.get_mut().write_all(b"\0AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n").expect("sign in to the bus");
        for wanted in ["DATA", "OK"] {
            let mut line = String::new();
            stream.read_line(&mut line).expect("the welcome of the bus");
            assert!(line.starts_with(wanted), "the bus said {line:?}");
        }
        let mut bus = Bus { stream, serial: 0 };
        bus.ask_daemon("Hello", &[]).expect("a name on the bus");
        bus
    }

    pub fn join_patiently(address: &str) -> Bus {
        let bus = Bus::join(address);
        bus.stream.get_ref().set_read_timeout(Some(START)).expect("a time limit");
        bus
    }

    pub fn ask_daemon(&mut self, member: &str, args: &[Arg]) -> Option<Vec<Item>> {
        self.call(DAEMON, "/org/freedesktop/DBus", &format!("{DAEMON}.{member}"), args)
    }

    pub fn call(&mut self, to: &str, path: &str, method: &str, args: &[Arg]) -> Option<Vec<Item>> {
        self.serial += 1;
        let message = request(self.serial, to, path, method, args);
        self.stream.get_mut().write_all(&message).expect("write to the bus");
        loop {
            let answer = self.next()?;
            if answer.reply_to == i64::from(self.serial) && [REPLY, REFUSAL].contains(&answer.kind) {
                return answer.items.filter(|_| answer.kind == REPLY);
            }
        }
    }

    pub fn ignore_everything(mut self) {
        self.stream.get_ref().set_read_timeout(None).expect("no time limit");
        std::thread::spawn(move || {
            let mut ignored = [0; 4096];
            while self.stream.read(&mut ignored).is_ok_and(|count| count > 0) {}
        });
    }

    pub fn listen_to(&mut self, sender: &str) {
        let rule = format!("type='signal',sender='{sender}'");
        self.ask_daemon("AddMatch", &[Arg::Text(&rule)]).expect("the news of a program");
    }

    pub fn next(&mut self) -> Option<Message> {
        self.stream.fill_buf().ok()?;
        let mut head = vec![0; FIXED];
        self.stream.read_exact(&mut head).expect("the head of a message");
        let length = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize;
        let (body, fields) = (length(4), length(12));
        let start = (FIXED + fields).next_multiple_of(8);
        let kind = head[1];
        head.resize(start + body, 0);
        self.stream.read_exact(&mut head[FIXED..]).expect("the rest of a message");
        let fields = read("a(yv)", &head[..start], 12).expect("the fields of a message");
        let field =
            |wanted: i64| fields[0].list().iter().map(Item::list).find(|field| field[0].number() == Some(wanted)).map(|field| &field[1]);
        let text = |wanted: i64| field(wanted).and_then(Item::text).unwrap_or_default();
        Some(Message {
            kind,
            reply_to: field(REPLY_TO).and_then(Item::number).unwrap_or_default(),
            sender: text(SENDER).to_owned(),
            path: text(PATH).to_owned(),
            member: text(MEMBER).to_owned(),
            items: read(text(SIGNATURE), &head[start..], 0),
        })
    }
}

fn pad(bytes: &mut Vec<u8>, to: usize) {
    bytes.resize(bytes.len().next_multiple_of(to), 0);
}

fn put_text(bytes: &mut Vec<u8>, text: &str) {
    pad(bytes, 4);
    bytes.extend((text.len() as u32).to_le_bytes());
    bytes.extend(text.as_bytes());
    bytes.push(0);
}

fn request(serial: u32, to: &str, path: &str, method: &str, args: &[Arg]) -> Vec<u8> {
    let (interface, member) = method.rsplit_once('.').expect("an interface and a member");
    let mut fields = Vec::new();
    for (code, kind, value) in [(1, b'o', path), (2, b's', interface), (3, b's', member), (6, b's', to)] {
        pad(&mut fields, 8);
        fields.extend([code, 1, kind, 0]);
        put_text(&mut fields, value);
    }
    let mut body = Vec::new();
    let mut signature = Vec::new();
    for arg in args {
        pad(&mut body, 4);
        signature.push(match arg {
            Arg::Text(text) => {
                put_text(&mut body, text);
                b's'
            }
            Arg::Signed(number) => {
                body.extend(number.to_le_bytes());
                b'i'
            }
            Arg::Unsigned(number) => {
                body.extend(number.to_le_bytes());
                b'u'
            }
        });
    }
    if !signature.is_empty() {
        pad(&mut fields, 8);
        fields.extend([8, 1, b'g', 0, signature.len() as u8]);
        fields.extend(signature);
        fields.push(0);
    }
    let mut message = vec![b'l', 1, 0, 1];
    for number in [body.len() as u32, serial, fields.len() as u32] {
        message.extend(number.to_le_bytes());
    }
    message.extend(fields);
    pad(&mut message, 8);
    message.extend(body);
    message
}

pub fn read(signature: &str, bytes: &[u8], at: usize) -> Option<Vec<Item>> {
    let mut reader = Reader { bytes, at };
    let mut rest = signature.as_bytes();
    let mut found = Vec::new();
    while !rest.is_empty() {
        let (first, after) = rest.split_at_checked(length_of_first(rest))?;
        found.push(reader.item(first)?);
        rest = after;
    }
    Some(found)
}

fn length_of_first(signature: &[u8]) -> usize {
    match signature.first() {
        Some(b'a') => 1 + length_of_first(&signature[1..]),
        Some(b'(' | b'{') => {
            let mut open = 0;
            let closes = |kind: &u8| {
                open += match kind {
                    b'(' | b'{' => 1,
                    b')' | b'}' => -1,
                    _ => 0,
                };
                open == 0
            };
            signature.iter().position(closes).map_or(signature.len(), |last| last + 1)
        }
        _ => 1,
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let found = self.bytes.get(self.at..self.at + count)?;
        self.at += count;
        Some(found)
    }

    fn word(&mut self) -> Option<[u8; 4]> {
        self.at = self.at.next_multiple_of(4);
        self.take(4)?.try_into().ok()
    }

    fn text(&mut self, length: usize) -> Option<String> {
        let text = String::from_utf8_lossy(self.take(length)?).into_owned();
        self.take(1)?;
        Some(text)
    }

    fn item(&mut self, signature: &[u8]) -> Option<Item> {
        Some(match signature.first()? {
            b'y' => Item::Number(i64::from(self.take(1)?[0])),
            b'i' => Item::Number(i64::from(i32::from_le_bytes(self.word()?))),
            b'u' | b'b' => Item::Number(i64::from(u32::from_le_bytes(self.word()?))),
            b's' | b'o' => {
                let length = u32::from_le_bytes(self.word()?) as usize;
                Item::Text(self.text(length)?)
            }
            b'g' => {
                let length = usize::from(self.take(1)?[0]);
                Item::Text(self.text(length)?)
            }
            b'v' => {
                let length = usize::from(self.take(1)?[0]);
                let inner = self.text(length)?;
                self.item(inner.as_bytes())?
            }
            b'(' | b'{' => {
                self.at = self.at.next_multiple_of(8);
                let mut rest = &signature[1..signature.len() - 1];
                let mut fields = Vec::new();
                while !rest.is_empty() {
                    let (first, after) = rest.split_at_checked(length_of_first(rest))?;
                    fields.push(self.item(first)?);
                    rest = after;
                }
                Item::List(fields)
            }
            b'a' => {
                let length = u32::from_le_bytes(self.word()?) as usize;
                let element = &signature[1..];
                if element.starts_with(b"(") || element.starts_with(b"{") {
                    self.at = self.at.next_multiple_of(8);
                }
                let end = self.at + length;
                let mut found = Vec::new();
                while self.at < end {
                    found.push(self.item(element)?);
                }
                Item::List(found)
            }
            _ => return None,
        })
    }
}
