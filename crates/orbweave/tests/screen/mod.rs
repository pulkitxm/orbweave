#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use serde_json::{Value, json};

use crate::support::{self, TempDir};

pub const WAIT: Duration = Duration::from_secs(20);
pub const LAUNCHERS: [&str; 3] =
    ["/usr/libexec/at-spi-bus-launcher", "/usr/lib/at-spi2-core/at-spi-bus-launcher", "/usr/lib/at-spi-bus-launcher"];
pub const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
pub const REGISTRY: &str = "org.a11y.atspi.Registry";
pub const ROOT: &str = "/org/a11y/atspi/accessible/root";
pub const NOTHING: &str = "/org/a11y/atspi/null";
pub const DEEPEST: usize = 40;

pub const PRESS: u32 = 0;
pub const RELEASE: u32 = 1;
pub const CONTROL: u32 = 37;
pub const SHIFT: u32 = 50;
pub const ALT: u32 = 64;

pub const SPOKEN: [&str; 3] = ["paragraph", "status bar", "notification"];

pub const EXPANDED: u32 = 10;
pub const FOCUSABLE: u32 = 11;
pub const FOCUSED: u32 = 12;
pub const SHOWING: u32 = 25;

pub const ROLES: [(u32, &str); 31] = [
    (2, "alert"),
    (7, "check box"),
    (8, "check menu item"),
    (11, "combo box"),
    (16, "dialog"),
    (32, "list item"),
    (33, "menu"),
    (35, "menu item"),
    (39, "panel"),
    (40, "password text"),
    (43, "push button"),
    (45, "radio menu item"),
    (49, "scroll pane"),
    (50, "separator"),
    (54, "status bar"),
    (55, "table"),
    (62, "toggle button"),
    (63, "tool bar"),
    (65, "tree"),
    (73, "paragraph"),
    (75, "application"),
    (79, "entry"),
    (83, "heading"),
    (85, "section"),
    (88, "link"),
    (90, "table row"),
    (91, "tree item"),
    (95, "document web"),
    (98, "list box"),
    (101, "notification"),
    (110, "landmark"),
];

pub struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|folder| folder.join(program).is_file()))
}

pub fn missing() -> Option<&'static str> {
    if !LAUNCHERS.iter().any(|path| Path::new(path).is_file()) {
        return Some("at-spi2-core");
    }
    ["Xvfb", "dbus-daemon", "gdbus"].into_iter().find(|program| !on_path(program))
}

pub fn first_line(command: &mut Command) -> (Running, String) {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("start a helper");
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("its output")).read_line(&mut line).expect("read its first line");
    (Running(child), line.trim().to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub bus: String,
    pub path: String,
    pub role: String,
    pub name: String,
    pub states: u64,
    pub depth: usize,
}

impl Node {
    pub fn is(&self, state: u32) -> bool {
        self.states & (1 << state) != 0
    }

    pub fn at(&self, role: &str, name: &str) -> bool {
        self.role == role && self.name == name
    }
}

pub struct Screen {
    _app: Running,
    _bus: Running,
    _display: Running,
    data: TempDir,
    env: Vec<(&'static str, String)>,
    address: String,
}

impl Screen {
    pub fn open() -> Option<Screen> {
        Screen::open_with(&[], |_| {})
    }

    pub fn open_with(variables: &[(&str, &str)], seed: impl FnOnce(&Path)) -> Option<Screen> {
        if let Some(name) = missing() {
            eprintln!("skipped: the accessibility tree cannot be read here because {name} is not installed");
            return None;
        }
        let data = TempDir::new("a11y");
        seed(data.path());
        let (display, number) = first_line(Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "1280x800x24"]));
        let mut env = vec![
            ("DISPLAY", format!(":{number}")),
            ("XDG_RUNTIME_DIR", data.path().display().to_string()),
            ("GDK_BACKEND", "x11".to_owned()),
        ];
        let (bus, address) = first_line(
            Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address"]).envs(env.clone()).env_remove("WAYLAND_DISPLAY"),
        );
        env.push(("DBUS_SESSION_BUS_ADDRESS", address));
        let asked = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", "org.a11y.Bus.GetAddress"])
            .envs(env.clone())
            .output()
            .expect("ask for the accessibility bus");
        let address = words(&String::from_utf8_lossy(&asked.stdout)).pop();
        let Some(address) = address else {
            eprintln!("skipped: the accessibility bus did not start: {}", String::from_utf8_lossy(&asked.stderr).trim());
            return None;
        };
        let app = start(data.path(), &env, variables);
        let screen = Screen { _app: app, _bus: bus, _display: display, data, env, address };
        screen.ready();
        Some(screen)
    }

    fn ready(&self) {
        self.wait("the browser to answer", || self.cli(&["tabs", "list"]).then_some(()));
        self.see("entry", "Address");
    }

    pub fn quit_and_start_again(&mut self) {
        self.person("app.quit", json!({}));
        let started = Instant::now();
        while self._app.0.try_wait().expect("the state of the browser").is_none() {
            assert!(started.elapsed() < WAIT, "the browser did not quit");
            std::thread::sleep(Duration::from_millis(50));
        }
        self._app = start(self.data.path(), &self.env, &[]);
        self.ready();
    }

    pub fn cli(&self, args: &[&str]) -> bool {
        let mut command = support::command(self.data.path());
        let output = command.envs(self.env.clone()).args(args).arg("--no-launch").stdin(Stdio::null()).output();
        output.is_ok_and(|output| output.status.success())
    }

    pub fn ask(&self, args: &[&str]) {
        assert!(self.cli(args), "orbweave {} failed", args.join(" "));
    }

    fn run(&self, hello: &Value, id: &str, args: Value) -> Result<Value, Value> {
        let endpoint = RunDir::new(self.data.path().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
        let mut connection = Connection::open(&endpoint, hello).expect("connect to the browser");
        let reply = connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} was not sent: {error}"));
        reply.get("ok").cloned().ok_or(reply)
    }

    pub fn page_processes(&self) -> std::collections::BTreeSet<u32> {
        crate::support::display::page_processes(self._app.0.id())
    }

    pub fn person(&self, id: &str, args: Value) -> Value {
        self.run(&json!({ "client": "cli", "human": true }), id, args).unwrap_or_else(|reply| panic!("{id} failed: {reply}"))
    }

    pub fn refused(&self, id: &str, args: Value) -> Value {
        self.run(&json!({ "client": "cli", "human": true }), id, args).expect_err("a refusal")
    }

    pub fn evaluate(&self, tab: &str, js: &str) -> Value {
        self.person("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone()
    }

    pub fn agent(&self, id: &str, args: Value) -> Result<Value, Value> {
        self.run(&json!({ "client": "cli", "human": false, "agent": "helper" }), id, args)
    }

    pub fn open_tab(&self, url: &str) -> String {
        let opened = self.person("tab.open", json!({ "url": url, "background": false }));
        opened["tab"].as_str().expect("a tab id").to_owned()
    }

    pub fn listed(&self, tab: &str) -> Value {
        let listed = self.person("tabs.list", json!({ "scope": "all" }));
        listed["tabs"].as_array().into_iter().flatten().find(|entry| entry["tab"] == tab).cloned().unwrap_or_default()
    }

    pub fn titled(&self, tab: &str, title: &str) {
        self.wait(&format!("{tab} to be titled {title:?}"), || (self.listed(tab)["title"] == title).then_some(()));
    }

    pub fn wait<T>(&self, what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = probe() {
                return found;
            }
            if started.elapsed() > WAIT {
                let tree: Vec<String> = self
                    .tree()
                    .iter()
                    .map(|node| {
                        format!(
                            "{}{} {:?}{}",
                            "  ".repeat(node.depth),
                            node.role,
                            node.name,
                            if node.is(FOCUSED) { " focused" } else { "" }
                        )
                    })
                    .collect();
                panic!("waited too long for {what}\n{}", tree.join("\n"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn call(&self, bus: &str, path: &str, method: &str, args: &[&str]) -> Option<String> {
        let output = Command::new("gdbus")
            .args(["call", "--address", &self.address, "--timeout", "5", "--dest", bus, "--object-path", path, "--method", method, "--"])
            .args(args)
            .output()
            .expect("run gdbus");
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn node(&self, bus: &str, path: &str, depth: usize) -> Option<Node> {
        let ask = |method: &str| self.call(bus, path, &format!("{ACCESSIBLE}.{method}"), &[]);
        let role = role(&ask("GetRole")?)?;
        let name = self.call(bus, path, "org.freedesktop.DBus.Properties.Get", &[ACCESSIBLE, "Name"])?;
        let name = name.strip_prefix("(<")?.strip_suffix(">,)")?;
        let name = name.get(1..name.len().checked_sub(1)?)?.replace("\\'", "'").trim().to_owned();
        Some(Node { bus: bus.to_owned(), path: path.to_owned(), role, name, states: states(&ask("GetState")?), depth })
    }

    pub fn children(&self, bus: &str, path: &str) -> Vec<(String, String)> {
        let list = self.call(bus, path, &format!("{ACCESSIBLE}.GetChildren"), &[]).unwrap_or_default();
        let words = words(&list);
        words.as_chunks::<2>().0.iter().map(|[bus, path]| (bus.clone(), path.clone())).filter(|(_, path)| path != NOTHING).collect()
    }

    pub fn walk(&self, bus: &str, path: &str, depth: usize, into: &mut Vec<Node>) {
        let Some(node) = self.node(bus, path, depth) else { return };
        into.push(node);
        if depth < DEEPEST {
            for (bus, path) in self.children(bus, path) {
                self.walk(&bus, &path, depth + 1, into);
            }
        }
    }

    pub fn tree(&self) -> Vec<Node> {
        let mut nodes = Vec::new();
        for (bus, path) in self.children(REGISTRY, ROOT) {
            if self.node(&bus, &path, 0).is_some_and(|node| node.name == "Orbweave") {
                self.walk(&bus, &path, 0, &mut nodes);
            }
        }
        nodes
    }

    pub fn see(&self, role: &str, name: &str) -> Node {
        self.wait(&format!("{role} {name:?}"), || self.tree().into_iter().find(|node| node.at(role, name)))
    }

    pub fn says(&self, text: &str) -> bool {
        self.tree().iter().filter(|node| SPOKEN.contains(&node.role.as_str())).any(|node| {
            let said = self.call(&node.bus, &node.path, "org.a11y.atspi.Text.GetText", &["0", "-1"]);
            said.is_some_and(|said| said.contains(text))
        })
    }

    pub fn hear(&self, text: &str) {
        self.wait(&format!("{text:?} to be announced"), || self.says(text).then_some(()));
    }

    pub fn data_dir(&self) -> &Path {
        self.data.path()
    }

    pub fn session_bus(&self) -> &str {
        self.env.iter().find(|(name, _)| *name == "DBUS_SESSION_BUS_ADDRESS").map(|(_, address)| address.as_str()).expect("a session bus")
    }

    pub fn owned_on_session_bus(&self, name: &str) -> bool {
        let output = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/"])
            .args(["--method", "org.freedesktop.DBus.NameHasOwner", name])
            .envs(self.env.clone())
            .output()
            .expect("run gdbus");
        String::from_utf8_lossy(&output.stdout).contains("true")
    }

    pub fn focused(&self) -> Option<Node> {
        focus_in(&self.tree())
    }

    pub fn key(&self, held: &[u32], code: u32) {
        let send = |code: u32, kind: u32| {
            let args = [code.to_string(), String::new(), kind.to_string()];
            let path = "/org/a11y/atspi/registry/deviceeventcontroller";
            let method = "org.a11y.atspi.DeviceEventController.GenerateKeyboardEvent";
            self.call(REGISTRY, path, method, &args.each_ref().map(String::as_str)).expect("send a key");
        };
        held.iter().for_each(|code| send(*code, PRESS));
        send(code, PRESS);
        send(code, RELEASE);
        held.iter().rev().for_each(|code| send(*code, RELEASE));
    }

    pub fn write(&self, text: &str) {
        const ROWS: [(&str, u32); 6] = [("1234567890", 10), ("qwertyuiop", 24), ("asdfghjkl", 38), (":", 47), ("zxcvbnm", 52), ("./", 60)];
        for letter in text.chars() {
            let code = ROWS.iter().find_map(|(keys, first)| Some(first + keys.find(letter)? as u32));
            self.key(if letter == ':' { &[SHIFT] } else { &[] }, code.expect("a key for the letter"));
        }
    }

    pub fn click(&self, x: u32, y: u32) {
        self.mouse(x, y, "b1c");
    }

    pub fn drag(&self, (from, to): (u32, u32), y: u32) {
        self.mouse(from, y, "b1p");
        for step in 1..=8 {
            self.mouse((from * (8 - step) + to * step) / 8, y, "abs");
        }
        self.mouse(to, y, "b1r");
    }

    fn mouse(&self, x: u32, y: u32, action: &str) {
        let path = "/org/a11y/atspi/registry/deviceeventcontroller";
        let method = "org.a11y.atspi.DeviceEventController.GenerateMouseEvent";
        self.call(REGISTRY, path, method, &[&x.to_string(), &y.to_string(), action]).expect("a mouse event");
    }

    pub fn pixel(&self, x: i16, y: i16) -> [u8; 3] {
        let number = self.env.iter().find(|(name, _)| *name == "DISPLAY").expect("a display").1.trim_start_matches(':');
        let mut display = UnixStream::connect(format!("/tmp/.X11-unix/X{number}")).expect("the display");
        let mut read = |request: &[u8], fixed: usize, length: fn(&[u8]) -> usize| {
            display.write_all(request).expect("ask the display");
            let mut reply = vec![0; fixed];
            display.read_exact(&mut reply).expect("an answer of the display");
            assert_eq!(reply[0], 1, "the display refused: {reply:?}");
            let mut rest = vec![0; length(&reply) * 4];
            display.read_exact(&mut rest).expect("the rest of the answer");
            rest
        };
        let setup = read(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0], 8, |reply| usize::from(u16::from_le_bytes([reply[6], reply[7]])));
        let vendor = usize::from(u16::from_le_bytes([setup[16], setup[17]])).next_multiple_of(4);
        let root = 32 + vendor + usize::from(setup[21]) * 8;
        let mut request = vec![73, 2, 5, 0];
        request.extend(&setup[root..root + 4]);
        request.extend([x, y, 1, 1].iter().flat_map(|value| value.to_le_bytes()));
        request.extend(u32::MAX.to_le_bytes());
        let color = read(&request, 32, |reply| u32::from_le_bytes([reply[4], reply[5], reply[6], reply[7]]) as usize);
        [color[2], color[1], color[0]]
    }

    pub fn middle(&self, node: &Node) -> (u32, u32) {
        let extents = self.call(&node.bus, &node.path, "org.a11y.atspi.Component.GetExtents", &["0"]).expect("a place on the screen");
        let numbers: Vec<u32> = extents.split(|c: char| !c.is_ascii_digit()).filter_map(|part| part.parse().ok()).collect();
        let [x, y, width, height] = numbers[..] else { panic!("no place: {extents}") };
        (x + width / 2, y + height / 2)
    }

    pub fn text(&self, node: &Node) -> String {
        let said = self.call(&node.bus, &node.path, "org.a11y.atspi.Text.GetText", &["0", "-1"]).unwrap_or_default();
        words(&said).pop().unwrap_or_default()
    }

    pub fn lands(&self, held: &[u32], code: u32, role: &str, name: &str) {
        self.key(held, code);
        self.wait(&format!("the keyboard to reach {role} {name:?}"), || self.focused().filter(|node| node.at(role, name)));
    }
}

fn start(data: &Path, env: &[(&'static str, String)], variables: &[(&str, &str)]) -> Running {
    let mut app = support::command(data);
    app.envs(env.iter().map(|(name, value)| (*name, value.as_str())))
        .envs(variables.iter().copied())
        .env("HOME", data)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("ORBWEAVE_HIDDEN");
    Running(app.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().expect("start the browser"))
}

pub fn focus_in(tree: &[Node]) -> Option<Node> {
    let view =
        tree.iter().position(|node| node.role == "panel" && ["orbweave", "Page"].contains(&node.name.as_str()) && node.is(FOCUSED))?;
    let inside = tree[view + 1..].iter().take_while(|node| node.depth > tree[view].depth);
    inside.filter(|node| node.is(FOCUSED)).last().cloned()
}

pub fn on_page(tree: &[Node]) -> bool {
    tree.iter().any(|node| node.at("panel", "Page") && node.is(FOCUSED))
}

pub fn words(output: &str) -> Vec<String> {
    output.split('\'').skip(1).step_by(2).map(str::to_owned).collect()
}

pub fn role(output: &str) -> Option<String> {
    let number: u32 = output.strip_prefix("(uint32 ")?.strip_suffix(",)")?.parse().ok()?;
    let known = ROLES.iter().find(|(known, _)| *known == number);
    Some(known.map_or_else(|| format!("role {number}"), |(_, name)| (*name).to_owned()))
}

pub fn states(output: &str) -> u64 {
    let low = output.trim_start_matches(|c: char| !c.is_ascii_digit()).trim_start_matches("32 ");
    let digits: String = low.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0)
}
