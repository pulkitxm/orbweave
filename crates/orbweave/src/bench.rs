use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::command::Responder;
use crate::role::Environment;

pub const LOG_ENV: &str = "ORBWEAVE_BENCH_LOG";
pub const EXIT_AFTER_ENV: &str = "ORBWEAVE_BENCH_EXIT_AFTER";
pub const SLEEP_AFTER_ENV: &str = "ORBWEAVE_BENCH_TAB_SLEEP_AFTER_S";
pub const LOG_FLAG: &str = "--bench-log";
pub const EXIT_AFTER_FLAG: &str = "--bench-exit-after";

const HELD_FROM: Duration = Duration::from_millis(2);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub log: Option<String>,
    pub exit_after: Option<String>,
    pub sleep_after_s: Option<u64>,
}

struct Bench {
    file: Mutex<File>,
    exit_after: Option<String>,
    sleep_after_s: Option<u64>,
    commands: AtomicU64,
}

static BENCH: OnceLock<Bench> = OnceLock::new();

pub fn take_flags(args: Vec<String>) -> (Vec<String>, Config) {
    let mut config = Config::default();
    let mut kept = Vec::with_capacity(args.len());
    let mut words = args.into_iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            LOG_FLAG => config.log = words.next(),
            EXIT_AFTER_FLAG => config.exit_after = words.next(),
            _ => match word.split_once('=') {
                Some((LOG_FLAG, path)) => config.log = Some(path.to_owned()),
                Some((EXIT_AFTER_FLAG, milestone)) => config.exit_after = Some(milestone.to_owned()),
                _ => kept.push(word),
            },
        }
    }
    (kept, config)
}

pub fn resolve(flags: Config, env: &dyn Environment) -> Config {
    let log = flags.log.or_else(|| env.var(LOG_ENV));
    let exit_after = flags.exit_after.or_else(|| env.var(EXIT_AFTER_ENV));
    let sleep_after_s = env.var(SLEEP_AFTER_ENV).and_then(|value| value.trim().parse::<u64>().ok()).filter(|s| *s > 0);
    Config { log, exit_after, sleep_after_s }
}

pub fn start(config: Config, main_entered_ns: u64) {
    let Some(path) = config.log.as_deref() else {
        return;
    };
    let file = match OpenOptions::new().create(true).append(true).open(path) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("orbweave: cannot open the bench log {path}: {error}");
            return;
        }
    };
    let bench =
        Bench { file: Mutex::new(file), exit_after: config.exit_after, sleep_after_s: config.sleep_after_s, commands: AtomicU64::new(0) };
    if BENCH.set(bench).is_err() {
        return;
    }
    if let Some(started) = orbweave_sys::clock::process_start_ns() {
        write(&line("process_start", started, json!({ "src": "os", "pid": std::process::id() })));
    }
    write(&line("main_entered", main_entered_ns, Value::Null));
    mark_with("bench_config", || {
        json!({
            "sleep_after_s": config.sleep_after_s,
            "update_checks": false,
            "backups": false,
            "telemetry": "none",
        })
    });
}

pub fn enabled() -> bool {
    BENCH.get().is_some()
}

pub fn tab_sleep_after_s() -> Option<u64> {
    BENCH.get().and_then(|bench| bench.sleep_after_s)
}

pub fn mark(ev: &str) {
    if BENCH.get().is_some() {
        record(ev, Value::Null);
    }
}

pub fn loop_ready() {
    mark("event_loop_ready");
    orbweave_platform::watch_main_loop(loop_held);
}

fn loop_held(held: Duration) {
    if held >= HELD_FROM {
        mark_with("loop_held", || json!({ "held_ns": u64::try_from(held.as_nanos()).unwrap_or(u64::MAX) }));
    }
}

pub fn mark_with(ev: &str, fields: impl FnOnce() -> Value) {
    if BENCH.get().is_some() {
        record(ev, fields());
    }
}

pub fn command(cmd: &str, responder: Responder) -> Responder {
    let Some(bench) = BENCH.get() else {
        return responder;
    };
    let seq = bench.commands.fetch_add(1, Ordering::Relaxed) + 1;
    let cmd = cmd.to_owned();
    record("command_received", json!({ "seq": seq, "cmd": cmd }));
    Responder::new(move |outcome| {
        let ok = outcome.is_ok();
        record("command_replied", json!({ "seq": seq, "cmd": cmd, "ok": ok }));
        responder.send(outcome);
    })
}

fn record(ev: &str, fields: Value) {
    write(&line(ev, orbweave_sys::clock::monotonic_ns(), fields));
    if let Some(bench) = BENCH.get()
        && bench.exit_after.as_deref() == Some(ev)
    {
        std::process::exit(0);
    }
}

pub fn line(ev: &str, t_ns: u64, fields: Value) -> String {
    let mut object = Map::new();
    object.insert("ev".into(), Value::from(ev));
    object.insert("t_ns".into(), Value::from(t_ns));
    if let Value::Object(extra) = fields {
        for (key, value) in extra {
            object.entry(key).or_insert(value);
        }
    }
    let mut text = Value::Object(object).to_string();
    text.push('\n');
    text
}

fn write(text: &str) {
    if let Some(bench) = BENCH.get()
        && let Ok(mut file) = bench.file.lock()
    {
        let _ = file.write_all(text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct Vars(HashMap<&'static str, &'static str>);

    impl Environment for Vars {
        fn var(&self, key: &str) -> Option<String> {
            self.0.get(key).map(|value| (*value).to_owned())
        }

        fn interactive(&self) -> bool {
            false
        }
    }

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn bench_flags_are_taken_out_of_the_arguments() {
        let (rest, config) = take_flags(words("--hidden --bench-log /tmp/b.jsonl http://127.0.0.1:9/a --bench-exit-after nav_finished"));
        assert_eq!(rest, words("--hidden http://127.0.0.1:9/a"));
        assert_eq!(config.log.as_deref(), Some("/tmp/b.jsonl"));
        assert_eq!(config.exit_after.as_deref(), Some("nav_finished"));
        let (rest, config) = take_flags(words("tabs list --bench-log=/tmp/x.jsonl"));
        assert_eq!(rest, words("tabs list"));
        assert_eq!(config.log.as_deref(), Some("/tmp/x.jsonl"));
    }

    #[test]
    fn the_environment_fills_what_the_flags_leave_out() {
        let env = Vars(HashMap::from([(LOG_ENV, "/tmp/env.jsonl"), (SLEEP_AFTER_ENV, "5"), (EXIT_AFTER_ENV, "chrome_ready")]));
        let config = resolve(Config::default(), &env);
        assert_eq!(config, Config { log: Some("/tmp/env.jsonl".into()), exit_after: Some("chrome_ready".into()), sleep_after_s: Some(5) });
        let flags = Config { log: Some("/tmp/flag.jsonl".into()), ..Config::default() };
        assert_eq!(resolve(flags, &env).log.as_deref(), Some("/tmp/flag.jsonl"));
        let off = resolve(Config::default(), &Vars(HashMap::from([(SLEEP_AFTER_ENV, "soon")])));
        assert_eq!(off, Config::default());
    }

    #[test]
    fn a_line_is_one_json_object_with_the_event_first() {
        let text = line("tab_created", 42, json!({ "tab": "t1", "ev": "ignored" }));
        assert!(text.ends_with('\n'));
        let value: Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value, json!({ "ev": "tab_created", "t_ns": 42, "tab": "t1" }));
        assert_eq!(line("idle", 7, Value::Null), "{\"ev\":\"idle\",\"t_ns\":7}\n");
    }

    #[test]
    fn marks_cost_nothing_and_commands_pass_through_when_bench_mode_is_off() {
        assert!(!enabled());
        let mut built = false;
        mark_with("never", || {
            built = true;
            Value::Null
        });
        assert!(!built);
        let replied = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = replied.clone();
        command("tab.open", Responder::new(move |outcome| seen.set(outcome.is_ok()))).ok(json!({}));
        assert!(replied.get());
    }
}
