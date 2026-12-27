#![cfg(target_os = "linux")]

mod screen;
mod support;

use std::io::{Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::{Duration, Instant};

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::Screen;
use serde_json::json;

const PASSWORD: &str = "synthetic-first-pw";
const KEYRING: &str = "org.freedesktop.secrets";
const SOON: Duration = Duration::from_millis(1000);
const PATIENCE: Duration = Duration::from_secs(90);
const FORM: &str = "<!doctype html><title>page</title><form id=\"f\"><input type=\"email\"><input type=\"password\"><button>Sign in</button></form>\
<script>f.addEventListener('submit', (event) => { event.preventDefault(); f.remove(); document.title = 'inside'; });</script>";
const SUBMIT: &str = "const fields = document.querySelectorAll('input'); fields[0].value = 'ada@example.com'; fields[1].value = 'synthetic-first-pw'; document.querySelector('button').click(); return true;";

fn site() -> Server {
    let router = Router::new().get("/", |_req: Request, ex: &mut Exchange<'_>| {
        ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(FORM.as_bytes().to_vec()))
    });
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the sign-in page")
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

fn bus_call(serial: u32, member: &str, signature: &str, body: &[u8]) -> Vec<u8> {
    let mut fields = Vec::new();
    let bus = "org.freedesktop.DBus";
    for (code, kind, value) in [(1u8, b'o', "/org/freedesktop/DBus"), (2, b's', bus), (3, b's', member), (6, b's', bus)] {
        pad(&mut fields, 8);
        fields.extend([code, 1, kind, 0]);
        put_text(&mut fields, value);
    }
    if !signature.is_empty() {
        pad(&mut fields, 8);
        fields.extend([8, 1, b'g', 0, signature.len() as u8]);
        fields.extend(signature.as_bytes());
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

fn connect(address: &str) -> UnixStream {
    let (kind, rest) = address.strip_prefix("unix:").and_then(|address| address.split_once('=')).expect("a unix bus");
    let place = rest.split(',').next().expect("a place");
    match kind {
        "abstract" => UnixStream::connect_addr(&SocketAddr::from_abstract_name(place).expect("a name")),
        _ => UnixStream::connect(place),
    }
    .expect("the session bus")
}

fn silent_keyring(screen: &Screen) {
    let mut bus = connect(screen.session_bus());
    bus.write_all(b"\0AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n").expect("sign in to the bus");
    let mut name = Vec::new();
    put_text(&mut name, KEYRING);
    pad(&mut name, 4);
    name.extend(0u32.to_le_bytes());
    bus.write_all(&bus_call(1, "Hello", "", &[])).expect("say hello");
    bus.write_all(&bus_call(2, "RequestName", "su", &name)).expect("take the name");
    std::thread::spawn(move || {
        let mut ignored = [0u8; 4096];
        while bus.read(&mut ignored).is_ok_and(|count| count > 0) {}
    });
    screen.wait("the silent keyring to own its name", || screen.owned_on_session_bus(KEYRING).then_some(()));
}

fn offered(screen: &Screen, server: &Server) -> String {
    let tab = screen.open_tab(&format!("http://{}/", server.local_addr()));
    screen.titled(&tab, "page");
    screen.person("evaluate", json!({ "tab": tab, "js": SUBMIT }));
    screen.see("push button", "Save");
    tab
}

fn press_save(screen: &Screen) {
    let (x, y) = screen.middle(&screen.see("push button", "Save"));
    screen.click(x, y);
}

fn sees_it_saving(screen: &Screen) {
    screen.wait("the card to say it is saving", || {
        screen.tree().iter().any(|node| node.role == "push button" && node.name.starts_with("Saving")).then_some(())
    });
}

fn saved(screen: &Screen) -> usize {
    screen.person("vault.list", json!({}))["entries"].as_array().map_or(0, Vec::len)
}

fn answers_for(screen: &Screen, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        let asked = Instant::now();
        screen.person("tabs.list", json!({}));
        assert!(asked.elapsed() < SOON, "the window was frozen for {:?}", asked.elapsed());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn hears_within(screen: &Screen, text: &str, time: Duration) {
    let started = Instant::now();
    while !screen.says(text) {
        assert!(started.elapsed() < time, "{text:?} was never said");
        answers_for(screen, Duration::from_millis(300));
    }
}

fn nothing_written(screen: &Screen) {
    let mut folders = vec![screen.data_dir().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
            } else if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                let bytes = std::fs::read(&path).unwrap_or_default();
                assert!(!bytes.windows(PASSWORD.len()).any(|part| part == PASSWORD.as_bytes()), "{} holds it", path.display());
            }
        }
    }
}

#[test]
fn without_a_keyring_the_person_is_told_and_can_try_again() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    offered(&screen, &server);
    press_save(&screen);
    answers_for(&screen, Duration::from_secs(2));
    hears_within(&screen, "The password was not saved: this system has no keyring service running", PATIENCE);
    screen.see("push button", "Save");
    assert_eq!(saved(&screen), 0);
    nothing_written(&screen);
}

#[test]
fn a_keyring_that_never_answers_does_not_hold_up_the_window() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    silent_keyring(&screen);
    offered(&screen, &server);
    press_save(&screen);
    answers_for(&screen, Duration::from_secs(2));
    sees_it_saving(&screen);
    hears_within(&screen, "The password was not saved: the keyring did not answer in time", PATIENCE);
    screen.see("push button", "Save");
    assert_eq!(saved(&screen), 0);
    nothing_written(&screen);
}

#[test]
fn a_keyring_that_answers_late_still_gets_the_password() {
    let server = site();
    let folder = support::TempDir::new("late-vault");
    let vault = folder.path().join("vault.json");
    let place = vault.display().to_string();
    let Some(screen) = Screen::open_with(&[("ORBWEAVE_TEST_VAULT", &place), ("ORBWEAVE_TEST_VAULT_DELAY_MS", "15000")], |_| {}) else {
        return;
    };
    let tab = offered(&screen, &server);
    press_save(&screen);
    sees_it_saving(&screen);
    screen.person("tab.close", json!({ "tab": tab }));
    answers_for(&screen, Duration::from_secs(2));
    assert_eq!(saved(&screen), 0);
    screen.wait("the login to be saved", || (saved(&screen) == 1).then_some(()));
    assert!(std::fs::read_to_string(&vault).expect("the vault").contains(PASSWORD));
    nothing_written(&screen);
}
