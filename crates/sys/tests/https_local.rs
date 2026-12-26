#![cfg(all(target_os = "linux", debug_assertions))]

mod https;

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;

use https::{PLENTY, Site, temp};
use orbweave_sys::https::{HttpsError, get, trust_only};

const SERVER: &str = r#"
import http.server, shutil, ssl, sys, threading
PAGE = b'<!doctype html><title>Synthetic</title>' + b'<p>synthetic page</p>' * 200
TAG = '"synthetic-1"'
class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def reply(self, status, body=b'', **headers):
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name.replace('_', '-'), value)
        if status != 304:
            self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path == '/moved':
            return self.reply(302, Location='/')
        if self.path == '/moved-to-plain-http':
            return self.reply(302, Location='http://127.0.0.1/')
        if self.path != '/':
            return self.reply(404, b'missing')
        if self.headers.get('If-None-Match') == TAG:
            return self.reply(304, ETag=TAG)
        start = self.headers.get('Range')
        if start and self.headers.get('If-Range', TAG) == TAG:
            start = int(start.removeprefix('bytes=').removesuffix('-'))
            span = f'bytes {start}-{len(PAGE) - 1}/{len(PAGE)}'
            return self.reply(206, PAGE[start:], ETag=TAG, Content_Range=span, Content_Type='text/html')
        self.reply(200, PAGE, ETag=TAG, Content_Type='text/html')
    def log_message(self, *arguments):
        pass
class Server(http.server.ThreadingHTTPServer):
    def finish_request(self, request, address):
        try:
            super().finish_request(context.wrap_socket(request, server_side=True), address)
        except OSError:
            pass
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
server = Server(('127.0.0.1', 0), Handler)
print(server.server_address[1], flush=True)
threading.Thread(target=server.serve_forever, daemon=True).start()
sys.stdin.read()
shutil.rmtree(sys.argv[3], ignore_errors=True)
"#;

struct Servers {
    trusted: String,
    unknown: String,
    _running: [Child; 2],
}

static SERVERS: LazyLock<Servers> = LazyLock::new(|| {
    let folder = temp("authorities");
    std::fs::create_dir_all(&folder).unwrap();
    let (trusted, unknown) = (authority(&folder, "trusted"), authority(&folder, "unknown"));
    let root = CString::new(folder.join("trusted.pem").into_os_string().into_encoded_bytes()).unwrap();
    trust_only(&root).expect("the test authority loads");
    let (first, second) = (serve(&trusted, &folder), serve(&unknown, &folder));
    Servers { trusted: first.0, unknown: second.0, _running: [first.1, second.1] }
});

fn openssl(arguments: &[&str], folder: &Path) {
    let made = Command::new("openssl").args(arguments).current_dir(folder).output().expect("the openssl command makes certificates");
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
}

fn authority(folder: &Path, name: &str) -> (PathBuf, PathBuf) {
    let key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"];
    let (root_key, root, key_file, leaf) =
        (format!("{name}-root.key"), format!("{name}.pem"), format!("{name}-leaf.key"), format!("{name}-leaf.pem"));
    let subject = format!("/CN=synthetic {name} authority");
    openssl(&[&["req", "-x509"], &key[..], &["-subj", &subject, "-keyout", &root_key, "-out", &root]].concat(), folder);
    let names = ["-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1", "-addext", "basicConstraints=critical,CA:FALSE"];
    let signed = ["-CA", &root, "-CAkey", &root_key, "-keyout", &key_file, "-out", &leaf];
    openssl(&[&["req", "-x509"], &key[..], &names, &signed].concat(), folder);
    (folder.join(leaf), folder.join(key_file))
}

fn serve((certificate, key): &(PathBuf, PathBuf), folder: &Path) -> (String, Child) {
    let mut process = Command::new("python3")
        .args(["-c", SERVER])
        .args([certificate.as_path(), key, folder])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("python serves https for this test");
    let mut port = String::new();
    BufReader::new(process.stdout.take().expect("stdout")).read_line(&mut port).expect("the port");
    (format!("https://127.0.0.1:{}", port.trim()), process)
}

fn site() -> Site {
    Site { origin: SERVERS.trusted.clone(), may_be_out: false }
}

#[test]
fn get_returns_the_page_with_an_etag_and_honours_if_none_match() {
    site().get_returns_the_page_with_an_etag_and_honours_if_none_match();
}

#[test]
fn bodies_over_the_limit_are_refused() {
    site().bodies_over_the_limit_are_refused();
}

#[test]
fn a_download_streams_to_a_file_and_resumes_with_a_range() {
    site().a_download_streams_to_a_file_and_resumes_with_a_range();
}

#[test]
fn a_download_respects_the_size_limit() {
    site().a_download_respects_the_size_limit();
}

#[test]
fn missing_pages_report_their_status() {
    site().missing_pages_report_their_status();
}

#[test]
fn redirects_are_followed_but_never_to_plain_http() {
    let landed = get(&site().request("/moved"), PLENTY).expect("the page behind the redirect");
    assert_eq!((landed.status, landed.final_url), (200, format!("{}/", site().origin)));
    let refused = get(&site().request("/moved-to-plain-http"), PLENTY);
    assert!(matches!(refused, Err(HttpsError::InsecureRedirect(_))), "{refused:?}");
}

#[test]
fn an_unknown_authority_is_refused() {
    let refused = get(&Site { origin: SERVERS.unknown.clone(), may_be_out: false }.request("/"), PLENTY);
    assert!(matches!(&refused, Err(HttpsError::Network(reason)) if reason.contains("certificate")), "{refused:?}");
}

#[test]
fn a_certificate_for_another_name_is_refused() {
    let origin = site().origin.replace("127.0.0.1", "localhost");
    let refused = get(&Site { origin, may_be_out: false }.request("/"), PLENTY);
    assert!(matches!(&refused, Err(HttpsError::Network(reason)) if reason.contains("certificate")), "{refused:?}");
}
