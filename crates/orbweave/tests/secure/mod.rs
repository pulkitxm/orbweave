#![allow(dead_code)]

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::support::TempDir;

const HOST: &str = "127.0.0.1";
const ALWAYS: (&str, &str) = ("20200101000000Z", "20990101000000Z");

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
        "[ca]\ndefault_ca=own\n[own]\ndatabase=index\nnew_certs_dir=.\nrand_serial=yes\ndefault_md=sha256\npolicy=any\n\
         x509_extensions=names\n[any]\ncommonName=supplied\n[names]\nsubjectAltName=IP:{host}\n"
    );
    for (name, body) in [("plan", plan.as_str()), ("index", "")] {
        std::fs::write(folder.join(name), body).expect("a file for openssl");
    }
    let curve = "ec_paramgen_curve:prime256v1";
    let subject = format!("/CN={host}");
    openssl(
        folder,
        &["req", "-new", "-newkey", "ec", "-pkeyopt", curve, "-nodes", "-subj", &subject, "-keyout", "key.pem", "-out", "ask.pem"],
    );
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
        std::fs::write(folder.path().join("page"), "HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n<title>reached</title>")
            .expect("a page");
        let mut process = Command::new("openssl")
            .args(["s_server", "-accept", "127.0.0.1:0", "-cert", "cert.pem", "-key", "key.pem", "-HTTP"])
            .current_dir(folder.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("openssl serves the page");
        let lines = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&lines);
        let output = BufReader::new(process.stdout.take().expect("its output"));
        std::thread::spawn(move || output.lines().map_while(Result::ok).for_each(|line| log.lock().expect("the log").push(line)));
        let started = Instant::now();
        let port = loop {
            let found = lines
                .lock()
                .expect("the log")
                .iter()
                .find_map(|line: &String| line.strip_prefix("ACCEPT ")?.rsplit(':').next()?.parse().ok());
            if let Some(port) = found {
                break port;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "openssl did not start");
            std::thread::sleep(Duration::from_millis(50));
        };
        SelfSigned { port, process, lines, _folder: folder }
    }

    pub fn url(&self) -> String {
        format!("https://{HOST}:{}/page", self.port)
    }

    pub fn asked(&self) -> bool {
        self.lines.lock().expect("the log").iter().any(|line| line.contains("FILE:"))
    }
}

impl Drop for SelfSigned {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
