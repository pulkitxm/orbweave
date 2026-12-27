#![allow(dead_code)]

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use super::support::TempDir;

const HOST: &str = "127.0.0.1";
const ALWAYS: (&str, &str) = ("200101000000Z", "20990101000000Z");
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };
const SERVER: &str = "
import socket, ssl, sys, threading
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain('cert.pem', 'key.pem')
listener = socket.create_server(('127.0.0.1', 0))
print(listener.getsockname()[1], flush=True)
def serve(client):
    try:
        client.settimeout(20)
        with context.wrap_socket(client, server_side=True) as secure:
            if secure.recv(65536):
                print('asked', flush=True)
                secure.sendall(b'HTTP/1.0 200 OK\\r\\nContent-Type: text/html\\r\\n\\r\\n<title>reached</title>')
    except OSError:
        pass
while True:
    threading.Thread(target=serve, args=(listener.accept()[0],), daemon=True).start()
";

pub struct SelfSigned {
    port: u16,
    process: Child,
    lines: Arc<Mutex<Vec<String>>>,
    _folder: TempDir,
}

fn openssl(folder: &Path, args: &[&str]) {
    let made = Command::new("openssl").args(args).current_dir(folder).output().expect("the openssl command makes a certificate");
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
}

fn certificate(folder: &Path, host: &str, (from, until): (&str, &str)) {
    let plan = format!(
        "[req]\ndistinguished_name=any\n[ca]\ndefault_ca=own\n[own]\ndatabase=index\nnew_certs_dir=.\nserial=serial\n\
         default_md=sha256\npolicy=any\nx509_extensions=names\n[any]\ncommonName=supplied\n[names]\nsubjectAltName=IP:{host}\n"
    );
    let serial = format!("{:016X}\n", orbweave_sys::random_u64() >> 1);
    for (name, body) in [("plan", plan.as_str()), ("index", ""), ("serial", &serial)] {
        std::fs::write(folder.join(name), body).expect("a file for openssl");
    }
    let curve = "ec_paramgen_curve:prime256v1";
    let subject = format!("/CN={host}");
    let asked = ["req", "-new", "-config", "plan", "-newkey", "ec", "-pkeyopt", curve, "-nodes", "-subj", &subject];
    openssl(folder, &[&asked[..], &["-keyout", "key.pem", "-out", "ask.pem"]].concat());
    let signed = ["ca", "-batch", "-selfsign", "-notext", "-config", "plan", "-keyfile", "key.pem", "-in", "ask.pem", "-out", "cert.pem"];
    openssl(folder, &[&signed[..], &["-startdate", from, "-enddate", until]].concat());
}

impl SelfSigned {
    pub fn start() -> SelfSigned {
        SelfSigned::start_with(HOST, ALWAYS)
    }

    pub fn start_with(host: &str, valid: (&str, &str)) -> SelfSigned {
        let folder = TempDir::new("self-signed");
        certificate(folder.path(), host, valid);
        let mut process = Command::new(PYTHON)
            .args(["-c", SERVER])
            .current_dir(folder.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("python serves the page");
        let mut output = BufReader::new(process.stdout.take().expect("its output"));
        let mut port = String::new();
        output.read_line(&mut port).expect("the port");
        let lines = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&lines);
        std::thread::spawn(move || output.lines().map_while(Result::ok).for_each(|line| log.lock().expect("the log").push(line)));
        SelfSigned { port: port.trim().parse().expect("a port"), process, lines, _folder: folder }
    }

    pub fn url(&self) -> String {
        format!("https://{HOST}:{}/page", self.port)
    }

    pub fn asked(&self) -> bool {
        !self.lines.lock().expect("the log").is_empty()
    }
}

impl Drop for SelfSigned {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
