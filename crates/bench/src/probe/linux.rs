use std::fs;
use std::sync::OnceLock;

use super::{MARK_ENV, Proc, Usage};

#[derive(Debug, PartialEq, Eq)]
pub struct Stat {
    pub name: String,
    pub state: char,
    pub ppid: u32,
    pub cpu_ticks: u64,
    pub resident_pages: u64,
}

pub fn parse_stat(text: &str) -> Option<Stat> {
    let (open, close) = (text.find('(')?, text.rfind(')')?);
    let fields: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
    Some(Stat {
        name: text.get(open + 1..close)?.to_owned(),
        state: fields.first()?.chars().next()?,
        ppid: number(1)?.try_into().ok()?,
        cpu_ticks: number(11)? + number(12)?,
        resident_pages: number(21)?,
    })
}

pub fn parse_pss(rollup: &str) -> Option<u64> {
    let line = rollup.lines().find_map(|line| line.strip_prefix("Pss:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib * 1024)
}

pub fn parse_load(text: &str) -> Option<[f64; 3]> {
    let mut parts = text.split_whitespace().map(str::parse::<f64>);
    Some([parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?])
}

pub fn parse_cpu_ticks(text: &str) -> Option<[u64; 4]> {
    let line = text.lines().find_map(|line| line.strip_prefix("cpu "))?;
    let ticks = line.split_whitespace().map(str::parse).collect::<Result<Vec<u64>, _>>().ok()?;
    let at = |index: usize| ticks.get(index).copied().unwrap_or(0);
    Some([at(0) + at(1), at(2) + at(5) + at(6) + at(7), at(3) + at(4), 0])
}

pub fn process_type(cmdline: &str) -> Option<&str> {
    let rest = &cmdline[cmdline.find("--type=")? + "--type=".len()..];
    let end = rest.find([' ', '\0']).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|kind| !kind.is_empty())
}

pub fn has_mark(environ: &str, mark: &str) -> bool {
    environ.split('\0').any(|pair| pair.split_once('=') == Some((MARK_ENV, mark)))
}

fn read(pid: u32, file: &str) -> Option<String> {
    fs::read(format!("/proc/{pid}/{file}")).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn stat(pid: u32) -> Option<Stat> {
    parse_stat(&read(pid, "stat")?).filter(|stat| !matches!(stat.state, 'Z' | 'X'))
}

pub fn processes() -> Vec<Proc> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    let mut found: Vec<Proc> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| {
            let stat = stat(pid)?;
            let name = match read(pid, "cmdline").as_deref().and_then(process_type) {
                Some(kind) => format!("{} ({kind})", stat.name),
                None => stat.name,
            };
            Some(Proc { pid, ppid: stat.ppid, name })
        })
        .collect();
    found.sort_by_key(|p| p.pid);
    found
}

unsafe extern "C" {
    fn sysconf(name: i32) -> std::ffi::c_long;
}

const SC_CLK_TCK: i32 = 2;
const SC_PAGESIZE: i32 = 30;

fn units() -> Option<(u64, u64)> {
    static UNITS: OnceLock<Option<(u64, u64)>> = OnceLock::new();
    *UNITS.get_or_init(|| {
        let value = |name| u64::try_from(unsafe { sysconf(name) }).ok().filter(|v| *v > 0);
        Some((value(SC_CLK_TCK)?, value(SC_PAGESIZE)?))
    })
}

pub fn parse_switches(status: &str) -> Option<u64> {
    status.lines().find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))?.trim().parse().ok()
}

fn wakeups(pid: u32) -> Option<u64> {
    let threads = fs::read_dir(format!("/proc/{pid}/task")).ok()?;
    let statuses = threads.flatten().filter_map(|thread| fs::read_to_string(thread.path().join("status")).ok());
    Some(statuses.filter_map(|status| parse_switches(&status)).sum())
}

pub fn usage(pid: u32) -> Option<Usage> {
    let stat = stat(pid)?;
    let (ticks_per_second, page) = units()?;
    Some(Usage { resident: stat.resident_pages * page, cpu_ns: stat.cpu_ticks * 1_000_000_000 / ticks_per_second, wakeups: wakeups(pid) })
}

pub fn memory(pid: u32) -> Option<u64> {
    parse_pss(&read(pid, "smaps_rollup")?)
}

pub fn handles(pid: u32) -> Option<(u64, u64)> {
    let entries = |folder: &str| fs::read_dir(format!("/proc/{pid}/{folder}")).ok().map(|entries| entries.count() as u64);
    entries("task").zip(entries("fd"))
}

pub fn claimed(pid: u32, _root: u32, mark: &str) -> bool {
    read(pid, "environ").is_some_and(|environ| has_mark(&environ, mark))
}

pub fn running(pid: u32) -> bool {
    stat(pid).is_some()
}

pub fn load_average() -> Option<[f64; 3]> {
    parse_load(&fs::read_to_string("/proc/loadavg").ok()?)
}

pub fn cpu_ticks() -> Option<[u64; 4]> {
    parse_cpu_ticks(&fs::read_to_string("/proc/stat").ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_lines_survive_spaces_and_brackets_in_the_name() {
        let line = "42 (Isolated (Web) Co) S 7 1 1 0 -1 4194304 10 0 0 0 250 50 9 9 20 0 5 0 1234 99999 321 18446744073709551615 1";
        assert_eq!(
            parse_stat(line),
            Some(Stat { name: "Isolated (Web) Co".into(), state: 'S', ppid: 7, cpu_ticks: 300, resident_pages: 321 })
        );
        assert_eq!(parse_stat("42 (cut"), None);
        assert_eq!(parse_stat("42 (short) S 1"), None);
    }

    #[test]
    fn pss_is_read_in_bytes() {
        let rollup = "55d0-7ffd ---p 00000000 00:00 0 [rollup]\nRss:    9000 kB\nPss:                2048 kB\nPss_Dirty:  100 kB\n";
        assert_eq!(parse_pss(rollup), Some(2048 * 1024));
        assert_eq!(parse_pss("Pss_Dirty:  100 kB\n"), None);
        assert_eq!(parse_pss(""), None);
    }

    #[test]
    fn wakeups_are_the_voluntary_switches() {
        let status = "Name:\tx\nvoluntary_ctxt_switches:\t41\nnonvoluntary_ctxt_switches:\t7\n";
        assert_eq!(parse_switches(status), Some(41));
        assert_eq!(parse_switches("nonvoluntary_ctxt_switches:\t7\n"), None);
    }

    #[test]
    fn load_and_cpu_lines_are_parsed() {
        assert_eq!(parse_load("0.25 0.50 1.00 1/200 4242\n"), Some([0.25, 0.5, 1.0]));
        assert_eq!(parse_load("0.25"), None);
        let text = "cpu  10 1 5 80 4 1 1 2 0 0\ncpu0 1 1 1 1\n";
        assert_eq!(parse_cpu_ticks(text), Some([11, 9, 84, 0]));
        assert_eq!(parse_cpu_ticks("intr 5\n"), None);
    }

    #[test]
    fn chromium_process_types_come_from_the_command_line() {
        assert_eq!(process_type("/opt/chrome\0--type=gpu-process\0--x\0"), Some("gpu-process"));
        assert_eq!(process_type("/opt/chrome --type=renderer --lang=en"), Some("renderer"));
        assert_eq!(process_type("/opt/chrome\0--user-data-dir=/tmp/x\0"), None);
    }

    #[test]
    fn marks_match_whole_values() {
        let environ = "A=1\0ORBWEAVE_BENCH_MARK=run-1\0B=2\0";
        assert!(has_mark(environ, "run-1"));
        assert!(!has_mark(environ, "run-11"));
        assert!(!has_mark("", "run-1"));
    }
}
