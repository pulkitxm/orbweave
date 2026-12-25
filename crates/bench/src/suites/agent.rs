use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

use super::{launch, sleep_s, wait_loaded};
use crate::browsers::{Browser, Session, command_spans};
use crate::report::{Metric, Run};
use crate::{Ctx, machine};

const FILL_VALUE: &str = "Ada Lovelace Testing";

struct Mcp {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next: u64,
}

impl Mcp {
    fn start(ctx: &Ctx, session: &Session) -> Result<(Mcp, u64), String> {
        let start = orbweave_sys::time::monotonic_ns();
        let mut child = Command::new(&ctx.setup.app)
            .args(["--no-launch", "mcp", "--profile", "full"])
            .env("ORBWEAVE_DATA_DIR", session.profile.join("data"))
            .env("ORBWEAVE_AGENT", "bench-mcp")
            .env("ORBWEAVE_KEYCHAIN_SERVICE", "orbweave-bench")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start orbweave mcp: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut mcp = Mcp { child, stdin, lines, next: 0 };
        let params = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "orbweave-bench", "version": env!("CARGO_PKG_VERSION")}});
        mcp.request("initialize", params)?;
        let initialized = orbweave_sys::time::monotonic_ns() - start;
        mcp.notify("notifications/initialized")?;
        Ok((mcp, initialized))
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "method": method})).map_err(|e| e.to_string())
    }

    fn request(&mut self, method: &str, params: Value) -> Result<(u64, Value), String> {
        self.next += 1;
        let id = self.next;
        let start = orbweave_sys::time::monotonic_ns();
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).map_err(|e| e.to_string())?;
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(60)).map_err(|_| format!("no reply to {method}"))?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            if message["id"] == id {
                let spent = orbweave_sys::time::monotonic_ns() - start;
                if let Some(error) = message.get("error") {
                    return Err(format!("{method}: {error}"));
                }
                return Ok((spent, message["result"].clone()));
            }
        }
    }

    fn tool(&mut self, name: &str, arguments: Value) -> (u64, Result<Value, String>) {
        match self.request("tools/call", json!({"name": name, "arguments": arguments})) {
            Ok((spent, result)) if result["isError"] == true => {
                (spent, Err(result["content"][0]["text"].as_str().unwrap_or("tool error").to_owned()))
            }
            Ok((spent, result)) => (spent, Ok(result["structuredContent"].clone())),
            Err(error) => (0, Err(error)),
        }
    }

    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Default)]
struct Series {
    samples: Vec<f64>,
    conditions: Vec<Value>,
    errors: Vec<String>,
}

type Table = BTreeMap<(String, String), Series>;

fn record(table: &mut Table, scenario: &str, name: &str, spent: u64, outcome: &Result<Value, String>, conditions: &Value) {
    let entry = table.entry((scenario.to_owned(), name.to_owned())).or_default();
    match outcome {
        Ok(_) => {
            entry.samples.push(spent as f64);
            entry.conditions.push(conditions.clone());
        }
        Err(error) => entry.errors.push(error.clone()),
    }
}

struct Step {
    name: &'static str,
    tool: &'static str,
    cli: Vec<String>,
    mcp: Value,
}

fn steps(tab: &str, url: &str, shot: &str) -> Vec<Step> {
    let s = |v: &[&str]| v.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    vec![
        Step { name: "navigate", tool: "navigate", cli: s(&["navigate", url, "--tab", tab]), mcp: json!({"url": url, "tab": tab}) },
        Step { name: "text", tool: "text", cli: s(&["text", "--tab", tab]), mcp: json!({"tab": tab}) },
        Step {
            name: "fill",
            tool: "fill",
            cli: s(&["fill", "css:#name", FILL_VALUE, "--tab", tab]),
            mcp: json!({"target": "css:#name", "value": FILL_VALUE, "tab": tab}),
        },
        Step {
            name: "click",
            tool: "click",
            cli: s(&["click", "css:#send", "--tab", tab]),
            mcp: json!({"target": "css:#send", "tab": tab}),
        },
        Step {
            name: "fill_settle_none",
            tool: "fill",
            cli: s(&["fill", "css:#name", FILL_VALUE, "--tab", tab, "--settle", "none"]),
            mcp: json!({"target": "css:#name", "value": FILL_VALUE, "tab": tab, "settle": "none"}),
        },
        Step {
            name: "click_settle_none",
            tool: "click",
            cli: s(&["click", "css:#send", "--tab", tab, "--settle", "none"]),
            mcp: json!({"target": "css:#send", "tab": tab, "settle": "none"}),
        },
        Step {
            name: "screenshot",
            tool: "screenshot",
            cli: s(&["screenshot", "--tab", tab, "--output", shot]),
            mcp: json!({"tab": tab, "output": shot}),
        },
        Step { name: "tabs_list", tool: "tabs_list", cli: s(&["tabs", "list"]), mcp: json!({}) },
    ]
}

fn cli_round(ctx: &Ctx, session: &Session, i: usize, table: &mut Table, keep: bool) {
    let conditions = machine::conditions();
    let scenario = if keep { "cli" } else { "warmup" };
    let url = ctx.server.url("form.html", "agent", i);
    let (spent, opened) = ctx.setup.cli(session, "bench-cli", &["tab".into(), "open".into(), url.clone()]);
    record(table, scenario, "tab_open", spent, &opened, &conditions);
    let Some(tab) = opened.ok().and_then(|v| v["tab"].as_str().map(str::to_owned)) else { return };
    let shot = ctx.setup.work.join(format!("cli-{i}.jpg")).display().to_string();
    let next = ctx.server.url("form.html", "agent", 10_000 + i);
    for step in steps(&tab, &next, &shot) {
        let (spent, outcome) = ctx.setup.cli(session, "bench-cli", &step.cli);
        record(table, scenario, step.name, spent, &outcome, &conditions);
    }
    let (spent, closed) = ctx.setup.cli(session, "bench-cli", &["tab".into(), "close".into(), tab]);
    record(table, scenario, "tab_close", spent, &closed, &conditions);
}

fn mcp_round(ctx: &Ctx, mcp: &mut Mcp, i: usize, table: &mut Table, keep: bool) {
    let conditions = machine::conditions();
    let scenario = if keep { "mcp_stdio" } else { "warmup" };
    let url = ctx.server.url("form.html", "agent", 20_000 + i);
    let (spent, opened) = mcp.tool("tab_open", json!({"url": url}));
    record(table, scenario, "tab_open", spent, &opened, &conditions);
    let Some(tab) = opened.ok().and_then(|v| v["tab"].as_str().map(str::to_owned)) else { return };
    let shot = ctx.setup.work.join(format!("mcp-{i}.jpg")).display().to_string();
    let next = ctx.server.url("form.html", "agent", 30_000 + i);
    for step in steps(&tab, &next, &shot) {
        let (spent, outcome) = mcp.tool(step.tool, step.mcp);
        record(table, scenario, step.name, spent, &outcome, &conditions);
    }
    let (spent, closed) = mcp.tool("tab_close", json!({"tab": tab}));
    record(table, scenario, "tab_close", spent, &closed, &conditions);
}

fn flow(ctx: &Ctx, session: &Session, agent: &str, url: String) -> Result<(), String> {
    let (_, opened) = ctx.setup.cli(session, agent, &["tab".into(), "open".into(), url]);
    let tab = opened?["tab"].as_str().map(str::to_owned).ok_or("no tab id")?;
    ctx.setup.cli(session, agent, &["text".into(), "--tab".into(), tab.clone()]).1?;
    ctx.setup.cli(session, agent, &["tab".into(), "close".into(), tab]).1?;
    Ok(())
}

fn parallel(ctx: &Ctx, session: &Session, rep: usize, table: &mut Table) {
    let conditions = machine::conditions();
    let flows: Vec<String> = (0..5).map(|k| ctx.server.url(ctx.page(k), "agentpar", rep * 10 + k)).collect();
    let start = orbweave_sys::time::monotonic_ns();
    let sequential: Result<(), String> =
        flows.iter().enumerate().try_for_each(|(k, url)| flow(ctx, session, &format!("bench-seq-{k}"), url.clone()));
    let seq_ns = orbweave_sys::time::monotonic_ns() - start;
    record(table, "parallel", "seq5_wall", seq_ns, &sequential.map(|_| Value::Null), &conditions);
    let urls: Vec<String> = (0..5).map(|k| ctx.server.url(ctx.page(k), "agentpar", rep * 10 + 5 + k)).collect();
    let start = orbweave_sys::time::monotonic_ns();
    let outcomes: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let handles: Vec<_> =
            urls.into_iter().enumerate().map(|(k, url)| scope.spawn(move || flow(ctx, session, &format!("bench-par-{k}"), url))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("flow panicked".into()))).collect()
    });
    let par_ns = orbweave_sys::time::monotonic_ns() - start;
    let joined: Result<Value, String> = outcomes.into_iter().collect::<Result<Vec<_>, _>>().map(|_| Value::Null);
    record(table, "parallel", "par5_wall", par_ns, &joined, &conditions);
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    if !ctx.has(Browser::Orbweave) {
        return Err("the agent suite needs orbweave in --browsers".into());
    }
    let runs = ctx.runs(20);
    let warmup = ctx.warmup(3);
    let par_reps = (runs / 4).max(3);
    let mut run = Run::new(
        "agent",
        ctx.machine.clone(),
        ctx.preflight.clone(),
        ctx.config(json!({
            "runs": runs,
            "warmup": warmup,
            "parallel_reps": par_reps,
            "page": "form.html from the local corpus (background agent tab)",
            "transports": {
                "cli": "one orbweave --json process per command, wall time from spawn to exit",
                "mcp_stdio": "one persistent orbweave mcp --profile full session, JSON-RPC round trip measured in the harness",
                "internal": "command_received to command_replied in the bench log, grouped by command id across both transports (fill and click mix settle auto and settle none)",
            },
            "parallel": "5 flows of tab open, text, tab close through the CLI, one after another (seq5) or on 5 threads at once (par5)",
            "fill_value_chars": FILL_VALUE.len(),
        })),
    );
    run.browsers = ctx.browser_info().into_iter().filter(|b| b["id"] == "orbweave").collect();
    let tag = ctx.tag("agent");
    let session = launch(ctx, Browser::Orbweave, vec![ctx.server.url("blank-ntp.html", &tag, 0)], None, Vec::new())?;
    wait_loaded(ctx, &tag, 1);
    sleep_s(2);
    let mut table = Table::new();
    let mut startups = Vec::new();
    let mut lists = Vec::new();
    let mut startup_conditions = Vec::new();
    for i in 0..(warmup + runs.min(10)) {
        let conditions = machine::conditions();
        let (mut mcp, init) = Mcp::start(ctx, &session)?;
        let listed = mcp.request("tools/list", json!({}));
        mcp.stop();
        if i >= warmup {
            startups.push(init as f64);
            startup_conditions.push(conditions);
            if let Ok((spent, _)) = listed {
                lists.push(spent as f64);
            }
        }
    }
    for i in 0..(warmup + runs) {
        eprintln!("agent: cli round {}/{}", i + 1, warmup + runs);
        cli_round(ctx, &session, i, &mut table, i >= warmup);
    }
    let (mut mcp, _) = Mcp::start(ctx, &session)?;
    for i in 0..(warmup + runs) {
        eprintln!("agent: mcp round {}/{}", i + 1, warmup + runs);
        mcp_round(ctx, &mut mcp, i, &mut table, i >= warmup);
    }
    mcp.stop();
    for rep in 0..par_reps {
        eprintln!("agent: parallel rep {}/{par_reps}", rep + 1);
        parallel(ctx, &session, rep, &mut table);
    }
    let events = session.log_events();
    let stop = session.stop();
    let mut internal: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for (cmd, spent) in command_spans(&events) {
        internal.entry(cmd).or_default().push(spent as f64);
    }
    run.add(
        Metric { metric: "agent.mcp.initialize_ns", scenario: "mcp_startup", browser: "orbweave", unit: "ns", smaller_is_better: true },
        &startups,
        &startup_conditions,
        json!({"flags": ["spawn of orbweave mcp to the initialize reply, browser already running"]}),
    );
    run.add(
        Metric { metric: "agent.mcp.tools_list_ns", scenario: "mcp_startup", browser: "orbweave", unit: "ns", smaller_is_better: true },
        &lists,
        &startup_conditions,
        json!({}),
    );
    for ((scenario, name), series) in &table {
        if scenario == "warmup" {
            continue;
        }
        let metric = format!("agent.{scenario}.{name}");
        let errors = series.errors.len();
        run.add(
            Metric { metric: &metric, scenario, browser: "orbweave", unit: "ns", smaller_is_better: true },
            &series.samples,
            &series.conditions,
            json!({"errors": errors, "error_examples": series.errors.iter().take(3).collect::<Vec<_>>()}),
        );
    }
    let seq = table.get(&("parallel".to_string(), "seq5_wall".to_string())).map(|s| s.samples.clone()).unwrap_or_default();
    let par = table.get(&("parallel".to_string(), "par5_wall".to_string())).map(|s| s.samples.clone()).unwrap_or_default();
    let speedups: Vec<f64> = seq.iter().zip(par.iter()).filter(|(_, p)| **p > 0.0).map(|(s, p)| s / p).collect();
    run.add(
        Metric { metric: "agent.parallel.speedup_5", scenario: "parallel", browser: "orbweave", unit: "ratio", smaller_is_better: false },
        &speedups,
        &[],
        json!({"flags": ["sequential wall time divided by parallel wall time, same rep"]}),
    );
    for (cmd, samples) in &internal {
        let metric = format!("agent.internal.{cmd}");
        run.add(
            Metric { metric: &metric, scenario: "internal", browser: "orbweave", unit: "ns", smaller_is_better: true },
            samples,
            &[],
            json!({}),
        );
    }
    run.notes.push(format!("browser stop: {stop}"));
    for (tool, why) in [
        ("playwright-mcp", "not installed on this machine; adapter not built yet"),
        ("agent-browser", "not installed on this machine; adapter not built yet"),
        ("chrome-devtools-mcp", "not installed on this machine; adapter not built yet"),
    ] {
        run.skip("agent latency", tool, why);
    }
    run.skip("snapshot tokens, coverage and task suites", "all", "not implemented in this harness yet");
    ctx.finish(&run).map(|_| ())
}
