pub mod crontab;
pub mod launchd;
pub mod systemd;
pub mod task_scheduler;

use crate::cron::{Field, Schedule};
use crate::error::{Error, Result};
use crate::targets::Target;
use orbweave_sys::process::command;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub const LABEL_PREFIX: &str = "page.pulkit.orbweave.backup";
pub const UNIT_PREFIX: &str = "orbweave-backup";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub program: PathBuf,
    pub target: Target,
    pub schedule: Schedule,
    pub data_dir: Option<PathBuf>,
}

impl Job {
    pub fn new(name: &str, program: impl Into<PathBuf>, target: Target, schedule: Schedule) -> Result<Self> {
        validate_name(name)?;
        let program = program.into();
        if !program.is_absolute() {
            return Err(Error::Schedule(format!("program path {} must be absolute", program.display())));
        }
        Ok(Job { name: name.to_owned(), program, target, schedule, data_dir: None })
    }

    pub fn with_data_dir(mut self, data_dir: Option<PathBuf>) -> Self {
        self.data_dir = data_dir;
        self
    }

    pub fn arguments(&self) -> Vec<String> {
        let mut argv = Vec::new();
        if let Some(dir) = &self.data_dir {
            argv.extend(["--data-dir".to_owned(), dir.to_string_lossy().into_owned()]);
        }
        argv.extend(["backup".into(), "run".into(), "--target".into(), self.target.to_string(), "--schedule".into(), self.name.clone()]);
        argv
    }

    pub fn command_line(&self) -> Vec<String> {
        let mut argv = vec![self.program.to_string_lossy().into_owned()];
        argv.extend(self.arguments());
        argv
    }
}

pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 64
        || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || name.starts_with('-')
    {
        return Err(Error::Schedule(format!("schedule name {name:?} must be 1-64 lowercase letters, digits or dashes")));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Launchd,
    SystemdUser,
    Crontab,
    TaskScheduler,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub argv: Vec<String>,
    pub allow_failure: bool,
    pub stdin: Option<String>,
}

impl Step {
    pub fn run(argv: &[&str]) -> Self {
        Step { argv: argv.iter().map(|a| (*a).to_owned()).collect(), allow_failure: false, stdin: None }
    }

    pub fn tolerant(argv: &[&str]) -> Self {
        Step { allow_failure: true, ..Step::run(argv) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub backend: Backend,
    pub writes: Vec<(PathBuf, Vec<u8>)>,
    pub removes: Vec<PathBuf>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerEnv {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub log_dir: PathBuf,
    pub work_dir: PathBuf,
    pub uid: u32,
}

#[cfg(unix)]
unsafe extern "C" {
    fn getuid() -> u32;
}

fn current_uid() -> u32 {
    #[cfg(unix)]
    return unsafe { getuid() };
    #[cfg(not(unix))]
    return 0;
}

impl SchedulerEnv {
    pub fn current() -> Self {
        let home = orbweave_sys::paths::home_dir();
        let config_home =
            std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        let data = orbweave_sys::paths::data_dir();
        SchedulerEnv { home, config_home, log_dir: data.join("logs"), work_dir: data.join("schedules"), uid: current_uid() }
    }

    pub fn log_file(&self, name: &str) -> PathBuf {
        self.log_dir.join(format!("backup-{name}.log"))
    }
}

pub fn restricted(schedule: &Schedule, field: Field) -> Option<Vec<u32>> {
    let set = schedule.set(field);
    if set.is_full(field) { None } else { Some(set.values()) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayFilter {
    Every,
    Days(Vec<u32>),
    Weekdays(Vec<u32>),
    DaysAndWeekdays(Vec<u32>, Vec<u32>),
}

pub fn day_filters(schedule: &Schedule) -> Vec<DayFilter> {
    let days = restricted(schedule, Field::Day);
    let weekdays = restricted(schedule, Field::Weekday);
    if schedule.day_or_weekday() {
        return match (days, weekdays) {
            (Some(d), Some(w)) => vec![DayFilter::Days(d), DayFilter::Weekdays(w)],
            _ => vec![DayFilter::Every],
        };
    }
    vec![match (days, weekdays) {
        (None, None) => DayFilter::Every,
        (Some(d), None) => DayFilter::Days(d),
        (None, Some(w)) => DayFilter::Weekdays(w),
        (Some(d), Some(w)) => DayFilter::DaysAndWeekdays(d, w),
    }]
}

fn command_exists(program: &str, args: &[&str]) -> bool {
    command(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn default_backend() -> Backend {
    if cfg!(target_os = "macos") {
        Backend::Launchd
    } else if cfg!(target_os = "windows") {
        Backend::TaskScheduler
    } else if command_exists("systemctl", &["--user", "show-environment"]) {
        Backend::SystemdUser
    } else {
        Backend::Crontab
    }
}

pub fn plan_install(job: &Job, backend: Backend, env: &SchedulerEnv, existing_crontab: &str) -> Result<Plan> {
    match backend {
        Backend::Launchd => launchd::install_plan(job, env),
        Backend::SystemdUser => systemd::install_plan(job, env),
        Backend::Crontab => crontab::install_plan(job, env, existing_crontab),
        Backend::TaskScheduler => task_scheduler::install_plan(job, env),
    }
}

pub fn plan_uninstall(name: &str, backend: Backend, env: &SchedulerEnv, existing_crontab: &str) -> Result<Plan> {
    validate_name(name)?;
    Ok(match backend {
        Backend::Launchd => launchd::uninstall_plan(name, env),
        Backend::SystemdUser => systemd::uninstall_plan(name, env),
        Backend::Crontab => crontab::uninstall_plan(name, existing_crontab),
        Backend::TaskScheduler => task_scheduler::uninstall_plan(name, env),
    })
}

fn run_step(step: &Step) -> Result<()> {
    let (program, args) = step.argv.split_first().ok_or_else(|| Error::Schedule("empty command".into()))?;
    let mut command = command(program);
    command.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    command.stdin(if step.stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = command.spawn().map_err(|e| Error::Schedule(format!("could not start {program}: {e}")))?;
    if let (Some(input), Some(mut pipe)) = (&step.stdin, child.stdin.take()) {
        pipe.write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() && !step.allow_failure {
        return Err(Error::Schedule(format!("`{}` failed: {}", step.argv.join(" "), String::from_utf8_lossy(&output.stderr).trim())));
    }
    Ok(())
}

pub fn apply(plan: &Plan) -> Result<()> {
    for (path, bytes) in &plan.writes {
        orbweave_sys::paths::write_atomic(path, bytes)?;
    }
    for path in &plan.removes {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    for step in &plan.steps {
        run_step(step)?;
    }
    Ok(())
}

fn read_crontab(backend: Backend) -> String {
    if backend != Backend::Crontab {
        return String::new();
    }
    command("crontab")
        .arg("-l")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

pub fn install(job: &Job) -> Result<Backend> {
    let backend = default_backend();
    let env = SchedulerEnv::current();
    std::fs::create_dir_all(&env.log_dir)?;
    let plan = plan_install(job, backend, &env, &read_crontab(backend))?;
    apply(&plan)?;
    Ok(backend)
}

pub fn uninstall(name: &str) -> Result<Backend> {
    let backend = default_backend();
    let env = SchedulerEnv::current();
    let plan = plan_uninstall(name, backend, &env, &read_crontab(backend))?;
    apply(&plan)?;
    Ok(backend)
}

pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn env() -> SchedulerEnv {
        SchedulerEnv {
            home: PathBuf::from("/home/me"),
            config_home: PathBuf::from("/home/me/.config"),
            log_dir: PathBuf::from("/data/logs"),
            work_dir: PathBuf::from("/data/schedules"),
            uid: 501,
        }
    }

    pub fn job(expr: &str) -> Job {
        Job {
            name: "nightly".into(),
            program: PathBuf::from("/Applications/Orb Weave/orbweave"),
            target: Target::parse("folder:/backups/50% off").unwrap(),
            schedule: Schedule::parse(expr).unwrap(),
            data_dir: None,
        }
    }

    #[test]
    fn job_names_and_program_paths_are_checked() {
        let schedule = Schedule::parse("@daily").unwrap();
        assert!(Job::new("Nightly", "/bin/x", Target::Local, schedule.clone()).is_err());
        assert!(Job::new("a b", "/bin/x", Target::Local, schedule.clone()).is_err());
        assert!(Job::new("ok-1", "relative/x", Target::Local, schedule.clone()).is_err());
        assert_eq!(job("@daily").arguments(), vec!["backup", "run", "--target", "folder:/backups/50% off", "--schedule", "nightly"]);
        let elsewhere = job("@daily").with_data_dir(Some(PathBuf::from("/srv/orbweave/instances/work")));
        assert_eq!(
            elsewhere.arguments(),
            vec![
                "--data-dir",
                "/srv/orbweave/instances/work",
                "backup",
                "run",
                "--target",
                "folder:/backups/50% off",
                "--schedule",
                "nightly"
            ]
        );
    }

    #[test]
    fn day_filters_follow_cron_semantics() {
        let filters = |e: &str| day_filters(&Schedule::parse(e).unwrap());
        assert_eq!(filters("0 0 * * *"), vec![DayFilter::Every]);
        assert_eq!(filters("0 0 1,15 * *"), vec![DayFilter::Days(vec![1, 15])]);
        assert_eq!(filters("0 0 * * 1-5"), vec![DayFilter::Weekdays(vec![1, 2, 3, 4, 5])]);
        assert_eq!(filters("0 0 13 * 5"), vec![DayFilter::Days(vec![13]), DayFilter::Weekdays(vec![5])]);
        assert_eq!(filters("0 0 */10 * 1"), vec![DayFilter::DaysAndWeekdays(vec![1, 11, 21, 31], vec![1])]);
        assert_eq!(filters("0 0 1-31 * 1"), vec![DayFilter::Every]);
    }

    #[test]
    fn uninstall_plans_validate_names() {
        assert!(plan_uninstall("Bad Name", Backend::Launchd, &env(), "").is_err());
    }

    #[test]
    fn apply_writes_files_and_runs_steps() {
        let dir = std::env::temp_dir().join(format!("ow-apply-{}", orbweave_sys::random_u64()));
        let file = dir.join("x/unit.txt");
        let stale = dir.join("stale.txt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&stale, "old").unwrap();
        let echo = if cfg!(windows) { Step::tolerant(&["cmd", "/C", "exit", "0"]) } else { Step::run(&["sh", "-c", "exit 0"]) };
        let plan = Plan {
            backend: Backend::Crontab,
            writes: vec![(file.clone(), b"hello".to_vec())],
            removes: vec![stale.clone(), dir.join("missing")],
            steps: vec![echo],
        };
        apply(&plan).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"hello");
        assert!(!stale.exists());
        let failing =
            Plan { backend: Backend::Crontab, writes: vec![], removes: vec![], steps: vec![Step::run(&["orbweave-no-such-program-xyz"])] };
        assert!(apply(&failing).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
