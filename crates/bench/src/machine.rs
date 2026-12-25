use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use crate::probe;

pub fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn sysctl(name: &str) -> Option<String> {
    output("/usr/sbin/sysctl", &["-n", name]).filter(|v| !v.is_empty())
}

pub fn plist_value(plist: &Path, key: &str) -> Option<String> {
    output("/usr/bin/plutil", &["-extract", key, "raw", &plist.display().to_string()])
}

pub fn webkit_version() -> Option<String> {
    plist_value(Path::new("/System/Library/Frameworks/WebKit.framework/Resources/Info.plist"), "CFBundleVersion")
}

pub fn app_version(app: &Path) -> Option<String> {
    plist_value(&app.join("Contents/Info.plist"), "CFBundleShortVersionString")
}

pub fn label(model: &str) -> String {
    let cleaned: String = model.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let trimmed = cleaned.trim_matches('-').to_owned();
    if trimmed.is_empty() { "unknown".into() } else { trimmed }
}

pub fn info() -> Value {
    let model = sysctl("hw.model").unwrap_or_else(|| "unknown".into());
    let ram = sysctl("hw.memsize").and_then(|v| v.parse::<u64>().ok());
    json!({
        "id": format!("dev-{}", label(&model)),
        "class": "shared development machine",
        "model": model,
        "cpu": sysctl("machdep.cpu.brand_string"),
        "cores": sysctl("hw.ncpu").and_then(|v| v.parse::<u32>().ok()),
        "performance_cores": sysctl("hw.perflevel0.physicalcpu").and_then(|v| v.parse::<u32>().ok()),
        "efficiency_cores": sysctl("hw.perflevel1.physicalcpu").and_then(|v| v.parse::<u32>().ok()),
        "ram_gb": ram.map(|bytes| bytes / (1 << 30)),
        "os": format!("macOS {} ({})", sysctl("kern.osproductversion").unwrap_or_default(), sysctl("kern.osversion").unwrap_or_default()),
        "engine": {"name": "WebKit", "version": webkit_version()},
        "power": power(),
        "thermal": thermal(),
    })
}

pub fn parse_power(text: &str) -> &'static str {
    if text.contains("'AC Power'") {
        "ac"
    } else if text.contains("'Battery Power'") {
        "battery"
    } else {
        "unknown"
    }
}

pub fn power() -> &'static str {
    output("/usr/bin/pmset", &["-g", "batt"]).map_or("unknown", |text| parse_power(&text))
}

pub fn parse_thermal(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    if lower.contains("cpu_speed_limit") && !lower.contains("cpu_speed_limit \t= 100") && !lower.contains("cpu_speed_limit = 100") {
        return "throttled";
    }
    if lower.contains("warning level") && !lower.contains("no thermal warning level") {
        return "warning";
    }
    "nominal"
}

pub fn thermal() -> &'static str {
    output("/usr/bin/pmset", &["-g", "therm"]).map_or("unknown", |text| parse_thermal(&text))
}

pub fn cpu_idle_over(window: Duration) -> Option<f64> {
    let before = probe::cpu_ticks()?;
    std::thread::sleep(window);
    probe::idle_pct(before, probe::cpu_ticks()?)
}

pub fn conditions() -> Value {
    let loads = probe::load_average();
    json!({
        "load_1m": loads.map(|l| round2(l[0])),
        "load_5m": loads.map(|l| round2(l[1])),
        "cpu_idle_pct": cpu_idle_over(Duration::from_millis(500)).map(round2),
        "thermal": thermal(),
    })
}

pub fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

pub const OTHER_BROWSERS: [&str; 8] = ["Safari", "Google Chrome", "Firefox", "Arc", "Microsoft Edge", "Orion", "Brave Browser", "orbweave"];

pub fn running_browsers(procs: &[probe::Proc]) -> Vec<String> {
    let mut names: Vec<String> = procs.iter().filter(|p| OTHER_BROWSERS.contains(&p.name.as_str())).map(|p| p.name.clone()).collect();
    names.sort();
    names.dedup();
    names
}

pub struct Preflight {
    pub passed: bool,
    pub value: Value,
}

pub fn preflight(strict: bool) -> Preflight {
    let procs = probe::processes();
    let loads = probe::load_average();
    let mut idle_samples = Vec::new();
    for _ in 0..(if strict { 10 } else { 2 }) {
        if let Some(idle) = cpu_idle_over(Duration::from_secs(1)) {
            idle_samples.push(round2(idle));
        }
    }
    let min_idle = idle_samples.iter().copied().fold(f64::INFINITY, f64::min);
    let browsers = running_browsers(&procs);
    let webkit = probe::webkit_helpers(&procs).len();
    let power = power();
    let thermal = thermal();
    let checks = vec![
        check("load_avg_1m_below_0.3", loads.is_some_and(|l| l[0] < 0.3), json!(loads.map(|l| round2(l[0])))),
        check("cpu_idle_above_97pct", !idle_samples.is_empty() && min_idle > 97.0, json!(idle_samples)),
        check("no_other_browsers", browsers.is_empty(), json!(browsers)),
        check("no_other_webkit_helpers", webkit == 0, json!(webkit)),
        check("ac_power", power == "ac", json!(power)),
        check("thermal_nominal", thermal == "nominal", json!(thermal)),
    ];
    let passed = checks.iter().all(|c| c["ok"] == true);
    let failed: Vec<String> = checks.iter().filter(|c| c["ok"] != true).filter_map(|c| c["name"].as_str().map(str::to_owned)).collect();
    Preflight {
        passed,
        value: json!({
            "mode": if strict { "strict" } else { "warn" },
            "passed": passed,
            "failed": failed,
            "load_avg_1m": loads.map(|l| round2(l[0])),
            "cpu_idle_pct": idle_samples,
            "blocked_processes": browsers,
            "other_webkit_helpers": webkit,
            "checks": checks,
        }),
    }
}

fn check(name: &str, ok: bool, value: Value) -> Value {
    json!({ "name": name, "ok": ok, "value": value })
}

pub fn git() -> Value {
    let sha = output("git", &["rev-parse", "--short=7", "HEAD"]);
    let branch = output("git", &["rev-parse", "--abbrev-ref", "HEAD"]);
    let dirty = output("git", &["status", "--porcelain", "--untracked-files=no"]).map(|s| !s.is_empty());
    json!({ "sha": sha, "branch": branch, "dirty": dirty })
}

pub fn tool_version(program: &str) -> Option<String> {
    output(program, &["--version"]).and_then(|text| text.lines().next().map(str::to_owned))
}

pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn iso_utc(epoch_secs: i64) -> String {
    let (year, month, day) = civil(epoch_secs.div_euclid(86_400));
    let rest = epoch_secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_formatted_in_utc() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_798_243_200), "2026-12-26T00:00:00Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_utc(1_798_200_000 + 3_723), "2026-12-25T13:02:03Z");
    }

    #[test]
    fn machine_labels_are_file_safe() {
        assert_eq!(label("Mac16,7"), "mac16-7");
        assert_eq!(label(""), "unknown");
    }

    #[test]
    fn pmset_output_is_read() {
        assert_eq!(parse_power("Now drawing from 'AC Power'\n -InternalBattery-0"), "ac");
        assert_eq!(parse_power("Now drawing from 'Battery Power'"), "battery");
        assert_eq!(parse_power(""), "unknown");
        let quiet = "Note: No thermal warning level has been recorded\nNote: No performance warning level has been recorded\n";
        assert_eq!(parse_thermal(quiet), "nominal");
        assert_eq!(parse_thermal("Thermal warning level: 2"), "warning");
        assert_eq!(parse_thermal("CPU_Speed_Limit \t= 70\n"), "throttled");
        assert_eq!(parse_thermal("CPU_Speed_Limit \t= 100\n"), "nominal");
    }

    #[test]
    fn running_browsers_are_named_once() {
        let p = |pid, name: &str| probe::Proc { pid, ppid: 1, name: name.into() };
        let procs = vec![p(1, "Google Chrome"), p(2, "Google Chrome"), p(3, "Finder"), p(4, "Safari")];
        assert_eq!(running_browsers(&procs), vec!["Google Chrome".to_string(), "Safari".to_string()]);
    }
}
