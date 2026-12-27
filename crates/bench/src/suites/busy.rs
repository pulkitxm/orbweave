use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::agent::Mcp;
use super::{Table, every_second, give_up, launch_loaded, median_of, report_failure, sleep_s, stop};
use crate::browsers::{Browser, Launch, Session};
use crate::keys::Keyboard;
use crate::probe::{self, TreeSample};
use crate::stats::Rng;
use crate::{BLANK, Ctx, machine};

const PERSON_PAGE: &str = "person.html";
const KEYS_PER_TAB: usize = 10;
const KEY_GAP: Duration = Duration::from_millis(120);
const PATIENCE: Duration = Duration::from_secs(10);
const LONG_HOLD_NS: u64 = 16_000_000;

struct Http {
    host: String,
    token: String,
    agent: String,
    stream: BufReader<TcpStream>,
}

impl Http {
    fn connect(session: &Session, agent: &str) -> Result<Http, String> {
        let run = session.profile.join("data/run");
        let read = |name: &str| std::fs::read_to_string(run.join(name)).map_err(|e| format!("cannot read {name}: {e}"));
        let endpoint: Value = serde_json::from_str(&read("endpoint.json")?).map_err(|e| e.to_string())?;
        let host = endpoint["http"].as_str().and_then(|url| url.strip_prefix("http://")).ok_or("the HTTP API is off")?.to_owned();
        let stream = BufReader::new(TcpStream::connect(&host).map_err(|e| e.to_string())?);
        Ok(Http { host, token: read("token")?.trim().to_owned(), agent: agent.to_owned(), stream })
    }

    fn run(&mut self, tool: &str, args: &Value) -> Result<Value, String> {
        let body = args.to_string();
        let head = format!(
            "POST /api/v1/commands/{tool} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nX-Orbweave-Agent: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.host,
            self.token,
            self.agent,
            body.len()
        );
        let failed = |e: std::io::Error| e.to_string();
        self.stream.get_mut().write_all(format!("{head}{body}").as_bytes()).map_err(failed)?;
        let mut status = String::new();
        self.stream.read_line(&mut status).map_err(failed)?;
        let mut length = 0;
        loop {
            let mut line = String::new();
            if self.stream.read_line(&mut line).map_err(failed)? == 0 {
                return Err("the HTTP connection ended".into());
            }
            match line.trim_end().split_once(':') {
                Some((name, value)) if name.eq_ignore_ascii_case("content-length") => length = value.trim().parse().unwrap_or(0),
                Some(_) => {}
                None => break,
            }
        }
        let mut reply = vec![0; length];
        self.stream.read_exact(&mut reply).map_err(failed)?;
        if status.split_whitespace().nth(1) != Some("200") {
            return Err(String::from_utf8_lossy(&reply).into_owned());
        }
        serde_json::from_slice(&reply).map_err(|e| e.to_string())
    }
}

enum Transport<'a> {
    Mcp(Box<Mcp>),
    Cli(&'a Ctx, &'a Session, String),
    Http(Box<Http>),
}

fn words(tool: &str, args: &Value) -> Vec<String> {
    let mut words: Vec<String> = match tool {
        "tab_open" => vec!["tab".into(), "open".into()],
        "tab_close" => vec!["tab".into(), "close".into()],
        _ => vec![tool.to_owned()],
    };
    let text = |key: &str| args[key].as_str().map(str::to_owned);
    words.extend(["url", "target", "value"].iter().filter_map(|key| text(key)));
    match text("tab") {
        Some(tab) if tool == "tab_close" => words.push(tab),
        Some(tab) => words.extend(["--tab".to_owned(), tab]),
        None => {}
    }
    words
}

impl<'a> Transport<'a> {
    fn open(ctx: &'a Ctx, session: &'a Session, number: usize) -> Result<Transport<'a>, String> {
        let agent = format!("busy-{number}");
        match number % 3 {
            0 => Ok(Transport::Mcp(Box::new(Mcp::start(ctx, session, &agent)?.0))),
            1 => Ok(Transport::Cli(ctx, session, agent)),
            _ => Ok(Transport::Http(Box::new(Http::connect(session, &agent)?))),
        }
    }

    fn call(&mut self, tool: &str, args: &Value) -> (u64, Result<Value, String>) {
        match self {
            Transport::Mcp(mcp) => mcp.tool(tool, args.clone()),
            Transport::Cli(ctx, session, agent) => ctx.setup.cli(session, agent, &words(tool, args)),
            Transport::Http(http) => {
                let start = orbweave_sys::clock::monotonic_ns();
                let outcome = http.run(tool, args);
                (orbweave_sys::clock::monotonic_ns() - start, outcome)
            }
        }
    }

    fn stop(self) {
        if let Transport::Mcp(mcp) = self {
            mcp.stop();
        }
    }
}

#[derive(Default)]
struct Work {
    commands: Vec<(&'static str, u64)>,
    errors: Vec<String>,
}

struct Agent<'a> {
    transport: Transport<'a>,
    pace: Rng,
    think_ms: usize,
    work: Work,
}

impl Agent<'_> {
    fn call(&mut self, tool: &'static str, args: &Value) -> Option<Value> {
        let (spent, outcome) = self.transport.call(tool, args);
        let value = match outcome {
            Ok(value) => {
                self.work.commands.push((tool, spent));
                Some(value)
            }
            Err(error) => {
                self.work.errors.push(format!("{tool}: {error}"));
                None
            }
        };
        std::thread::sleep(Duration::from_millis((self.think_ms / 2 + self.pace.below(self.think_ms.max(1))) as u64));
        value
    }

    fn errand(&mut self, first: &str, form: &str) {
        let Some(tab) = self.call("tab_open", &json!({ "url": first })).and_then(|v| v["tab"].as_str().map(str::to_owned)) else {
            return;
        };
        self.call("snapshot", &json!({ "tab": tab }));
        self.call("navigate", &json!({ "url": form, "tab": tab }));
        self.call("fill", &json!({ "target": "css:#name", "value": "Ada Lovelace", "tab": tab }));
        self.call("fill", &json!({ "target": "css:#email", "value": "ada@example.com", "tab": tab }));
        self.call("click", &json!({ "target": "css:#send", "tab": tab }));
        self.call("text", &json!({ "tab": tab }));
        self.call("tab_close", &json!({ "tab": tab }));
    }
}

fn agent(ctx: &Ctx, session: &Session, run: &str, number: usize, until: Instant) -> Work {
    let transport = match Transport::open(ctx, session, number) {
        Ok(transport) => transport,
        Err(error) => return Work { errors: vec![error], ..Work::default() },
    };
    let pace = Rng::new(ctx.seed ^ (number as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut agent = Agent { transport, pace, think_ms: ctx.options.think_ms, work: Work::default() };
    let mut page = number;
    while Instant::now() < until && session.running() {
        agent.errand(&ctx.server.url(ctx.page(page), run, page), &ctx.server.url("form.html", run, page));
        page += 1;
    }
    agent.transport.stop();
    agent.work
}

#[derive(Default)]
struct Person {
    typed: Vec<f64>,
    shown: Vec<f64>,
    lost: usize,
}

impl Person {
    fn act(&mut self, ctx: &Ctx, run: &str, kind: &str, act: impl FnOnce()) {
        let sent_us = orbweave_sys::clock::now_us();
        act();
        let painted = ctx.server.take(run, kind, PATIENCE).and_then(|beacon| beacon.number("painted_ms"));
        match (painted, kind) {
            (None, _) => self.lost += 1,
            (Some(at), "typed") => self.typed.push(at * 1e6 - sent_us as f64 * 1e3),
            (Some(at), _) => self.shown.push(at * 1e6 - sent_us as f64 * 1e3),
        }
        std::thread::sleep(KEY_GAP);
    }

    fn sit(ctx: &Ctx, run: &str, keyboard: &mut Keyboard, busy: &AtomicBool) -> Person {
        let mut person = Person::default();
        while busy.load(Ordering::SeqCst) {
            for letter in b"abcdefghij".iter().take(KEYS_PER_TAB) {
                person.act(ctx, run, "typed", || keyboard.letter(*letter));
            }
            person.act(ctx, run, "shown", || keyboard.next_tab());
        }
        person
    }
}

fn holds(session: &Session, from_ns: u64, to_ns: u64) -> Vec<u64> {
    let inside = |event: &Value| event["ev"] == "loop_held" && event["t_ns"].as_u64().is_some_and(|t| (from_ns..=to_ns).contains(&t));
    session.log_events().iter().filter(|event| inside(event)).filter_map(|event| event["held_ns"].as_u64()).collect()
}

struct Snapshot {
    memory: Option<f64>,
    main_memory: Option<f64>,
    processes: Option<f64>,
    threads: Option<f64>,
    files: Option<f64>,
}

fn snapshot(session: &Session) -> Snapshot {
    let samples = super::window(session, 3);
    let handles = probe::handles(session.root);
    Snapshot {
        memory: median_of(&samples, TreeSample::memory),
        main_memory: median_of(&samples, |s| s.memory_of("main")),
        processes: median_of(&samples, |s| Some(s.count() as u64)),
        threads: handles.map(|(threads, _)| threads as f64),
        files: handles.map(|(_, files)| files as f64),
    }
}

fn push_snapshot(table: &mut Table, scenario: &str, when: &str, snapshot: &Snapshot, conditions: &Value) {
    for (name, value) in [
        ("memory_bytes", snapshot.memory),
        ("main.memory_bytes", snapshot.main_memory),
        ("processes", snapshot.processes),
        ("main.threads", snapshot.threads),
        ("main.files", snapshot.files),
    ] {
        table.push(scenario, Browser::Orbweave, &format!("busy.{when}.{name}"), value, conditions, Value::Null);
    }
}

fn idle(session: &Session, scenario: &str, table: &mut Table, seconds: u64, conditions: &Value) {
    let samples = every_second(session, seconds + 1, TreeSample::cpu);
    let (all, main) = (probe::activity(&samples, |_| true), probe::activity(&samples, |kind| kind == "main"));
    for (name, value) in [
        ("cpu_pct", all.cpu_pct()),
        ("wakeups_per_s", all.wakeups_per_s()),
        ("main.cpu_pct", main.cpu_pct()),
        ("main.wakeups_per_s", main.wakeups_per_s()),
    ] {
        table.push(scenario, Browser::Orbweave, &format!("idle.{name}"), value, conditions, Value::Null);
    }
}

struct Shift {
    works: Vec<Work>,
    person: Option<Person>,
    from_ns: u64,
    to_ns: u64,
}

fn shift(ctx: &Ctx, session: &Session, run: &str, agents: usize, keyboard: Option<&mut Keyboard>, mut each: impl FnMut()) -> Shift {
    let quiet = ctx.tag("errand");
    ctx.server.ignore(&quiet);
    let busy = AtomicBool::new(true);
    let from_ns = orbweave_sys::clock::monotonic_ns();
    let until = Instant::now() + Duration::from_secs(ctx.options.duration_s);
    let (works, person) = std::thread::scope(|scope| {
        let person = keyboard.map(|keyboard| scope.spawn(|| Person::sit(ctx, run, keyboard, &busy)));
        let agents: Vec<_> = (0..agents)
            .map(|number| {
                scope.spawn({
                    let quiet = &quiet;
                    move || agent(ctx, session, quiet, number, until)
                })
            })
            .collect();
        while Instant::now() < until && session.running() {
            each();
            sleep_s(1);
        }
        let works = agents.into_iter().map(|work| work.join().unwrap_or_default()).collect();
        busy.store(false, Ordering::SeqCst);
        (works, person.and_then(|person| person.join().ok()))
    });
    Shift { works, person, from_ns, to_ns: orbweave_sys::clock::monotonic_ns() }
}

fn push_shift(table: &mut Table, scenario: &str, session: &Session, shift: &Shift, conditions: &Value) {
    let mut push = |metric: &str, value: f64| table.push(scenario, Browser::Orbweave, metric, Some(value), conditions, Value::Null);
    let wall_s = (shift.to_ns - shift.from_ns) as f64 / 1e9;
    let commands = shift.works.iter().flat_map(|work| &work.commands);
    for (tool, spent) in commands.clone() {
        push(&format!("command.{tool}_ns"), *spent as f64);
    }
    push("command.done_per_s", commands.count() as f64 / wall_s);
    push("command.errors", shift.works.iter().map(|work| work.errors.len()).sum::<usize>() as f64);
    let mut slowest: Vec<f64> = shift.works.iter().filter(|w| !w.commands.is_empty()).map(|w| w.commands.len() as f64).collect();
    slowest.sort_by(f64::total_cmp);
    if let (Some(least), Some(most)) = (slowest.first(), slowest.last()) {
        push("command.least_to_most_served_ratio", least / most);
    }
    if let Some(person) = &shift.person {
        person.typed.iter().for_each(|ns| push("person.key_to_paint_ns", *ns));
        person.shown.iter().for_each(|ns| push("person.switch_to_paint_ns", *ns));
        push("person.lost", person.lost as f64);
    }
    let holds = holds(session, shift.from_ns, shift.to_ns);
    push("loop.longest_hold_ns", holds.iter().copied().max().unwrap_or(0) as f64);
    push("loop.over_16_ms_per_s", holds.iter().filter(|held| **held > LONG_HOLD_NS).count() as f64 / wall_s);
    push("loop.held_pct", holds.iter().sum::<u64>() as f64 / wall_s / 1e7);
}

fn settings() -> Value {
    json!({ "tabs": { "sleep_enabled": false, "archive_enabled": false } })
}

fn kept_tabs(count: usize) -> Value {
    let now = orbweave_sys::now_ms();
    let tab = |index: usize| {
        let url = format!("https://site{index}.example.com/");
        json!({ "type": "tab", "id": format!("k{index}"), "url": url, "title": format!("Tab {index}"), "created_ms": now, "last_active_ms": now })
    };
    json!({
        "version": 1,
        "active_space": "s_desk",
        "spaces": [
            { "id": "s_desk", "name": "Desk", "store_key": "0123456789abcdef0123456789abcdef", "today": [] },
            { "id": "s_kept", "name": "Kept", "store_key": "fedcba9876543210fedcba9876543210", "today": (0..count).map(tab).collect::<Vec<_>>() },
        ],
    })
}

fn desk(ctx: &Ctx, run: &str) -> Result<Session, String> {
    let kept = ctx.options.tabs.as_ref().and_then(|tabs| tabs.iter().copied().max()).unwrap_or(0);
    let launch = Launch {
        urls: (0..2).map(|index| ctx.server.url(PERSON_PAGE, run, index)).collect(),
        settings: Some(settings()),
        files: if kept == 0 { Vec::new() } else { vec![("state.json", kept_tabs(kept).to_string())] },
        ..Launch::default()
    };
    let session = ctx.setup.launch(Browser::Orbweave, launch)?;
    match ctx.server.wait_pages(run, "load", 2, Duration::from_secs(30), || session.running()).len() {
        2 => Ok(session),
        loaded => Err(give_up(session, &format!("only {loaded} of the person's 2 pages reported a load"))),
    }
}

fn errors(works: &[Work]) -> Option<String> {
    let first: Vec<&str> = works.iter().flat_map(|work| &work.errors).map(String::as_str).take(3).collect();
    (!first.is_empty()).then(|| first.join(" | "))
}

fn seated(ctx: &Ctx, run: &str, keyboard: &Keyboard) -> Result<(), String> {
    for _ in 0..3 {
        keyboard.click(900, 400);
        let mut person = Person::default();
        for _ in 0..3 {
            person.act(ctx, run, "typed", || keyboard.letter(b'a'));
            person.act(ctx, run, "shown", || keyboard.next_tab());
        }
        if person.lost == 0 {
            return Ok(());
        }
    }
    Err("the window does not take key events".into())
}

fn measure(ctx: &Ctx, agents: usize, table: &mut Table) -> Result<(), String> {
    let run = ctx.tag("person");
    let conditions = machine::conditions();
    let scenario = format!("agents_{agents}");
    let session = desk(ctx, &run)?;
    let mut keyboard = match Keyboard::open().and_then(|keyboard| seated(ctx, &run, &keyboard).map(|()| keyboard)) {
        Ok(keyboard) => Some(keyboard),
        Err(why) => {
            table.note(format!("no person at the keyboard: {why}"));
            None
        }
    };
    sleep_s(3);
    push_snapshot(table, &scenario, "start", &snapshot(&session), &conditions);
    let mut memory = Vec::new();
    let mut second = 0;
    let done = shift(ctx, &session, &run, agents, keyboard.as_mut(), || {
        second += 1;
        if second % 5 == 0 {
            memory.push(TreeSample::full(&session.members()));
        }
    });
    if !session.running() {
        return Err(give_up(session, "the browser ended while agents worked"));
    }
    push_shift(table, &scenario, &session, &done, &conditions);
    let peak = memory.iter().filter_map(TreeSample::memory).max().map(|bytes| bytes as f64);
    table.push(&scenario, Browser::Orbweave, "busy.peak.memory_bytes", peak, &conditions, Value::Null);
    let peak = memory.iter().filter_map(|sample| sample.memory_of("main")).max().map(|bytes| bytes as f64);
    table.push(&scenario, Browser::Orbweave, "busy.peak.main.memory_bytes", peak, &conditions, Value::Null);
    if let Some(errors) = errors(&done.works) {
        table.note(format!("{scenario}: {errors}"));
    }
    sleep_s(ctx.options.settle_s.unwrap_or(10));
    push_snapshot(table, &scenario, "after", &snapshot(&session), &conditions);
    idle(&session, &scenario, table, 10, &conditions);
    stop(session, table);
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let agents = ctx.options.agents.clone();
    let mut run = ctx.new_run(
        "busy",
        &[Browser::Orbweave],
        json!({
            "runs": runs,
            "agents": agents,
            "seconds": ctx.options.duration_s,
            "think_ms": ctx.options.think_ms,
            "kept_tabs": ctx.options.tabs,
            "errand": "tab_open, snapshot, navigate to form.html, fill, fill, click, text, tab_close",
            "transports": "agents take turns over MCP, the command line and HTTP",
            "person": "a letter every 120 ms, and Ctrl+Tab after ten letters, sent as X11 key events",
            "metrics": {
                "person.key_to_paint_ns": "key event sent to the frame that shows the letter",
                "person.switch_to_paint_ns": "Ctrl+Tab sent to the first frame of the other tab",
                "loop.longest_hold_ns": "longest stretch in which the main loop did not look for new events",
                "loop.over_16_ms_per_s": "stretches longer than 16 ms, per second",
                "loop.held_pct": "share of the time spent in stretches longer than 2 ms",
            },
        }),
    );
    let mut table = Table::default();
    for round in 0..runs {
        for count in &agents {
            eprintln!("busy: {count} agents run {}/{runs}", round + 1);
            let outcome = measure(ctx, *count, &mut table);
            report_failure(&mut run, &format!("{count} agents"), Browser::Orbweave, outcome);
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}

pub fn soak(ctx: &Ctx) -> Result<(), String> {
    let cycles = ctx.runs(60);
    let agents = ctx.options.agents.iter().copied().max().unwrap_or(20);
    let config =
        json!({ "cycles": cycles, "agents": agents, "seconds_per_cycle": ctx.options.duration_s, "think_ms": ctx.options.think_ms });
    let mut run = ctx.new_run("soak", &[Browser::Orbweave], config);
    let mut table = Table::default();
    let tag = ctx.tag("person");
    let conditions = json!({});
    let session = desk(ctx, &tag)?;
    let mut keyboard = Keyboard::open().and_then(|keyboard| seated(ctx, &tag, &keyboard).map(|()| keyboard)).ok();
    sleep_s(5);
    push_snapshot(&mut table, "soak", "start", &snapshot(&session), &conditions);
    for cycle in 0..cycles {
        let done = shift(ctx, &session, &tag, agents, keyboard.as_mut(), || {});
        if !session.running() {
            return Err(give_up(session, &format!("the browser ended in cycle {cycle}")));
        }
        push_shift(&mut table, "soak", &session, &done, &conditions);
        if let Some(errors) = errors(&done.works) {
            eprintln!("soak: cycle {}/{cycles}: {errors}", cycle + 1);
            table.note(format!("cycle {}: {errors}", cycle + 1));
        }
        sleep_s(ctx.options.settle_s.unwrap_or(5));
        let rest = snapshot(&session);
        eprintln!(
            "soak: cycle {}/{cycles}: {:.1} MiB, main {:.1} MiB, {:?} processes, {:?} threads, {:?} files",
            cycle + 1,
            rest.memory.unwrap_or(0.0) / 1_048_576.0,
            rest.main_memory.unwrap_or(0.0) / 1_048_576.0,
            rest.processes,
            rest.threads,
            rest.files
        );
        push_snapshot(&mut table, "soak", "after", &rest, &conditions);
    }
    stop(session, &mut table);
    table.write(&mut run);
    ctx.finish(&run)
}

pub fn rest(ctx: &Ctx) -> Result<(), String> {
    let runs = ctx.runs(3);
    let counts = ctx.options.tabs.clone().unwrap_or_else(|| vec![1, 20, 100]);
    let config = json!({ "runs": runs, "tabs": counts, "seconds": ctx.options.duration_s, "page": BLANK, "state": "every tab awake" });
    let mut run = ctx.new_run("rest", &[Browser::Orbweave], config);
    let mut table = Table::default();
    for round in 0..runs {
        for tabs in &counts {
            eprintln!("rest: {tabs} tabs run {}/{runs}", round + 1);
            let tag = ctx.tag("rest");
            let conditions = machine::conditions();
            let urls = (0..*tabs).map(|index| ctx.server.url(BLANK, &tag, index)).collect();
            let outcome = launch_loaded(ctx, Browser::Orbweave, &tag, urls, Some(settings()), Vec::new()).map(|(session, _)| {
                sleep_s(ctx.options.settle_s.unwrap_or(15));
                idle(&session, &format!("tabs_{tabs}"), &mut table, ctx.options.duration_s, &conditions);
                stop(session, &mut table);
            });
            report_failure(&mut run, &format!("{tabs} tabs"), Browser::Orbweave, outcome);
        }
    }
    table.write(&mut run);
    ctx.finish(&run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_call_turns_into_command_line_words() {
        let fill = json!({ "target": "css:#name", "value": "Ada Lovelace", "tab": "t4" });
        assert_eq!(words("fill", &fill), ["fill", "css:#name", "Ada Lovelace", "--tab", "t4"]);
        assert_eq!(words("tab_open", &json!({ "url": "http://127.0.0.1/" })), ["tab", "open", "http://127.0.0.1/"]);
        assert_eq!(words("tab_close", &json!({ "tab": "t4" })), ["tab", "close", "t4"]);
        assert_eq!(words("text", &json!({ "tab": "t4" })), ["text", "--tab", "t4"]);
    }
}
