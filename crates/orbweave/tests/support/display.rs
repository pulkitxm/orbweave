use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(10);

static HELD: OnceLock<Option<UnixStream>> = OnceLock::new();

pub struct OwnDisplay {
    pub name: String,
    server: Child,
}

impl OwnDisplay {
    pub fn start() -> OwnDisplay {
        OwnDisplay::start_with("1920x1080x24")
    }

    pub fn start_with(size: &str) -> OwnDisplay {
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", size, "-noreset", "-nolisten", "tcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb starts");
        let mut number = String::new();
        BufReader::new(server.stdout.take().expect("stdout")).read_line(&mut number).expect("the display number");
        OwnDisplay { name: format!(":{}", number.trim()), server }
    }
}

impl Drop for OwnDisplay {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

pub fn hold() {
    HELD.get_or_init(|| {
        let (mut stream, body) = connect(&std::env::var("DISPLAY").ok()?)?;
        park_pointer(&mut stream, &body).expect("the pointer moves out of the way");
        Some(stream)
    });
}

pub fn first_screen(body: &[u8]) -> usize {
    32 + usize::from(half(body, 16)).next_multiple_of(4) + usize::from(body[21]) * 8
}

fn park_pointer(stream: &mut UnixStream, body: &[u8]) -> std::io::Result<()> {
    const WARP_POINTER: [u8; 4] = [41, 0, 6, 0];
    let screen = first_screen(body);
    let root = word(body, screen);
    let (width, height) = (half(body, screen + 20), half(body, screen + 22));
    let mut request = WARP_POINTER.to_vec();
    request.extend([0; 4]);
    request.extend(root.to_le_bytes());
    request.extend([0; 8]);
    request.extend((width - 1).to_le_bytes());
    request.extend((height - 1).to_le_bytes());
    stream.write_all(&request)
}

pub fn connect(name: &str) -> Option<(UnixStream, Vec<u8>)> {
    let display = name.split_once(':')?.1.split('.').next()?.to_owned();
    let socket = PathBuf::from(format!("/tmp/.X11-unix/X{display}"));
    if !socket.exists() {
        return None;
    }
    let started = Instant::now();
    loop {
        match greet(&socket, &display) {
            Ok(connected) => return Some(connected),
            Err(error) => assert!(started.elapsed() < WAIT, "the display {name} does not answer: {error}"),
        }
        std::thread::sleep(POLL);
    }
}

fn greet(socket: &Path, display: &str) -> std::io::Result<(UnixStream, Vec<u8>)> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(WAIT))?;
    let (kind, data) = cookie(display).unwrap_or_default();
    let mut hello = vec![b'l', 0, 11, 0, 0, 0];
    hello.extend((kind.len() as u16).to_le_bytes());
    hello.extend((data.len() as u16).to_le_bytes());
    hello.extend([0, 0]);
    hello.extend(padded(&kind));
    hello.extend(padded(&data));
    stream.write_all(&hello)?;
    let mut head = [0; 8];
    stream.read_exact(&mut head)?;
    let mut body = vec![0; usize::from(half(&head, 6)) * 4];
    stream.read_exact(&mut body)?;
    if head[0] != 1 {
        return Err(std::io::Error::other(String::from_utf8_lossy(&body).into_owned()));
    }
    Ok((stream, body))
}

fn cookie(display: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let path = std::env::var_os("XAUTHORITY").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".Xauthority")))?;
    let bytes = std::fs::read(path).ok()?;
    let mut rest = bytes.as_slice();
    let field = |rest: &mut &[u8]| -> Option<Vec<u8>> {
        let size = usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?]));
        let value = rest.get(2..2 + size)?.to_vec();
        *rest = &rest[2 + size..];
        Some(value)
    };
    loop {
        rest = rest.get(2..)?;
        let [_, number, name, data] = [field(&mut rest)?, field(&mut rest)?, field(&mut rest)?, field(&mut rest)?];
        if number.is_empty() || number == display.as_bytes() {
            return Some((name, data));
        }
    }
}

pub fn page_processes(browser: u32) -> BTreeSet<u32> {
    let mut parents = HashMap::new();
    let mut pages = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("the process list").flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else { continue };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        let Some((name, rest)) = stat.rsplit_once(')') else { continue };
        let mut fields = rest.split_whitespace();
        if fields.next() == Some("Z") {
            continue;
        }
        parents.insert(pid, fields.next().and_then(|parent| parent.parse::<u32>().ok()).unwrap_or(0));
        if name.ends_with("(WebKitWebProces") {
            pages.push(pid);
        }
    }
    let ours = |pid: &u32| std::iter::successors(Some(*pid), |pid| parents.get(pid).copied()).any(|pid| pid == browser);
    pages.into_iter().filter(ours).collect()
}

pub fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

pub fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

pub fn padded(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out.resize(bytes.len().next_multiple_of(4), 0);
    out
}
