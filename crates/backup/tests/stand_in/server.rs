use std::path::Path;

#[cfg(not(unix))]
pub fn serve(_world: &Path, _socket: &str) {
    panic!("the stand-in serves HTTP on Unix only");
}

#[cfg(unix)]
pub fn serve(world: &Path, socket: &str) {
    let listener = std::os::unix::net::UnixListener::bind(socket).expect("socket");
    for stream in listener.incoming().flatten() {
        let world = world.to_path_buf();
        std::thread::spawn(move || exchange(&world, stream));
    }
}

#[cfg(unix)]
fn exchange(world: &Path, stream: std::os::unix::net::UnixStream) -> Option<()> {
    use crate::api::{self, Body, Mode, Request};
    use std::io::{BufRead, BufReader, Read, Write};

    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let (method, path) = (words.next()?.to_owned(), words.next()?.to_owned());
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim_end().split_once(':') else { break };
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    let header = |wanted: &str| headers.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.clone());
    let mut body = vec![0; header("content-length").and_then(|text| text.parse().ok()).unwrap_or(0)];
    reader.read_exact(&mut body).ok()?;
    let request = Request {
        method,
        url: format!("https://{}{path}", header("host")?),
        accept: header("accept").unwrap_or_default(),
        token: header("authorization").and_then(|text| text.strip_prefix("token ").map(str::to_owned)),
        body,
    };
    let reply = api::handle(world, &request);
    match reply.mode {
        Mode::Hang => std::thread::sleep(std::time::Duration::from_secs(600)),
        Mode::Drop => return None,
        Mode::Whole | Mode::Cut => {}
    }
    let bytes = match reply.body {
        Body::Empty => Vec::new(),
        Body::Json(value) => value.to_string().into_bytes(),
        Body::Bytes(bytes) => bytes,
    };
    let mut head = format!("HTTP/1.1 {} {}\r\nConnection: close\r\n", reply.status, api::reason(reply.status));
    if reply.status != 204 {
        head.push_str(&format!("Content-Length: {}\r\n", bytes.len()));
    }
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let mut stream = stream;
    stream.write_all(format!("{head}\r\n").as_bytes()).ok()?;
    let sent = if reply.mode == Mode::Cut { bytes.len() / 2 } else { bytes.len() };
    stream.write_all(&bytes[..sent]).ok()
}
