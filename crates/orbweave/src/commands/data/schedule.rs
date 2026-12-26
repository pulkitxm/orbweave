use std::time::Duration;

use orbweave_backup::cron::Schedule;
use orbweave_backup::schedule::{self as os_scheduler, Job};
use orbweave_core::{BackupPolicy, BackupSchedule};
use orbweave_platform::App;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::backup::{self, Parts, Request};
use super::jobs::background;
use super::{Spec, field, invalid, text};
use crate::browser::Browser;
use crate::browser::timers::TimerId;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Failure};

pub const SCHEDULER_ENV: &str = "ORBWEAVE_SCHEDULER";
pub const MAX_TICK: Duration = Duration::from_secs(3600);
const HOUR_MS: i64 = 3_600_000;
pub const MIN_GAP_MS: i64 = 60_000;
pub const QUIT_GRACE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Timers {
    tick: Option<TimerId>,
    checked_ms: i64,
    running: Vec<String>,
}

fn schedule_shape() -> Shape {
    Shape::object(vec![
        Field::required("id", "Schedule id", Shape::string()),
        Field::required("cron", "Five-field cron expression in local time", Shape::string()),
        Field::required("target", "Target id or spec", Shape::string()),
        Field::optional("osJob", "Name of the OS scheduler job", Shape::string()),
        Field::optional("nextRunMs", "Next run, in ms since the epoch", Shape::integer()),
        Field::optional("lastRunMs", "Last run, in ms since the epoch", Shape::integer()),
        Field::optional("lastBackup", "Bundle written by the last run", Shape::string()),
        Field::optional("lastError", "Error of the last run", Shape::string()),
    ])
}

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: "backup.schedule.list",
                title: "Backup schedules",
                summary: "List backup schedules with their next run, last run and last error",
                when_to_use: "Use to check that scheduled backups are running",
                group: "backup",
                cli: &["backup", "schedule", "list"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![
                    Field::required("schedules", "Schedules", Shape::array(schedule_shape())),
                    Field::required("auto", "Whether the interval backup is on", Shape::Bool),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "List schedules", args: "{}", cli: "backup schedule list" }],
            }
            .build(),
            list,
        )
        .with_text(list_lines),
        Command::new(
            Spec {
                id: "backup.schedule.set",
                title: "Set backup schedule",
                summary: "Add or change a cron backup schedule and install it as an OS scheduler job",
                when_to_use: "Use when the person wants backups at fixed times, even while the browser is closed",
                group: "backup",
                cli: &["backup", "schedule", "set"],
                positionals: &["cron"],
                params: vec![
                    Field::required("cron", "Five-field cron expression such as \"0 3 * * *\"", Shape::string()),
                    Field::optional("target", "Target id or spec; defaults to the default target", Shape::string()),
                    Field::optional("id", "Change this schedule instead of adding one", Shape::string()),
                ],
                output: schedule_shape(),
                permission: Permission::Sensitive,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[
                    Example {
                        summary: "Back up every night to iCloud Drive",
                        args: r#"{"cron":"0 3 * * *","target":"icloud"}"#,
                        cli: "backup schedule set \"0 3 * * *\" --target icloud",
                    },
                    Example {
                        summary: "Back up on weekday evenings",
                        args: r#"{"cron":"30 18 * * 1-5"}"#,
                        cli: "backup schedule set \"30 18 * * 1-5\"",
                    },
                ],
            }
            .build(),
            set,
        )
        .with_text(line),
        Command::new(
            Spec {
                id: "backup.schedule.remove",
                title: "Remove backup schedule",
                summary: "Remove a backup schedule and its OS scheduler job",
                when_to_use: "Use when a scheduled backup is no longer wanted",
                group: "backup",
                cli: &["backup", "schedule", "remove"],
                positionals: &["id"],
                params: vec![Field::required("id", "Schedule id", Shape::string())],
                output: Shape::object(vec![
                    Field::required("removed", "Schedule id removed", Shape::string()),
                    Field::optional("osJob", "OS job that was uninstalled", Shape::string()),
                ]),
                permission: Permission::Sensitive,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[Example { summary: "Remove schedule 1", args: r#"{"id":"1"}"#, cli: "backup schedule remove 1" }],
            }
            .build(),
            remove,
        )
        .with_text(|value| format!("ok removed schedule {}", field(value, "removed"))),
    ]
}

pub fn os_jobs_enabled() -> bool {
    std::env::var(SCHEDULER_ENV).map_or(true, |value| !matches!(value.as_str(), "off" | "0" | "false" | "no"))
}

pub fn job_name(id: &str) -> String {
    job_name_in(id, custom_data_dir().as_deref())
}

fn job_name_in(id: &str, data_dir: Option<&std::path::Path>) -> String {
    let base = format!("schedule-{}", id.to_ascii_lowercase());
    match data_dir {
        Some(dir) => format!("{base}-{}", dir_tag(dir)),
        None => base,
    }
}

pub fn custom_data_dir() -> Option<std::path::PathBuf> {
    let dir = orbweave_sys::paths::data_dir();
    (dir != orbweave_sys::paths::default_data_dir()).then_some(dir)
}

fn dir_tag(dir: &std::path::Path) -> String {
    orbweave_sys::hash::sha256(dir.to_string_lossy().as_bytes()).iter().take(4).map(|byte| format!("{byte:02x}")).collect()
}

pub fn describe(schedule: &BackupSchedule, now_ms: i64) -> Value {
    let next = Schedule::parse(&schedule.cron).ok().and_then(|parsed| parsed.next_run_ms(now_ms));
    json!({
        "id": schedule.id,
        "cron": schedule.cron,
        "target": schedule.target,
        "osJob": schedule.os_job,
        "nextRunMs": next,
        "lastRunMs": schedule.last_run_ms,
        "lastBackup": schedule.last_backup,
        "lastError": schedule.last_error,
    })
}

fn list(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let now = orbweave_sys::now_ms();
    let policy = &ctx.browser.settings.backup;
    let schedules: Vec<Value> = policy.schedules.iter().map(|schedule| describe(schedule, now)).collect();
    responder.ok(json!({ "schedules": schedules, "auto": policy.auto }));
}

fn set(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let cron = text(&args, "cron").unwrap_or_default().trim().to_owned();
    let parsed = match Schedule::parse(&cron) {
        Ok(parsed) => parsed,
        Err(error) => return responder.send(Err(invalid(error.to_string()))),
    };
    let policy = &ctx.browser.settings.backup;
    let target_name = text(&args, "target").map(str::to_owned);
    let target = match backup::resolve_target(policy, target_name.as_deref()) {
        Ok(target) => target,
        Err(failure) => return responder.send(Err(failure)),
    };
    let stored_target = target_name.unwrap_or_else(|| target.to_string());
    let id = match text(&args, "id") {
        Some(id) if policy.schedules.iter().any(|schedule| schedule.id == id) => id.to_owned(),
        Some(id) => return responder.fail(CommandError::not_found(format!("no backup schedule {id}")).with_hint("backup_schedule_list")),
        None => policy.next_schedule_id(),
    };
    let name = job_name(&id);
    let install = os_jobs_enabled();
    background(
        ctx.browser,
        "backup-schedule",
        move || -> Result<Option<String>, Failure> {
            if !install {
                return Ok(None);
            }
            let program = orbweave_sys::paths::current_exe().map_err(|e| Failure::Internal(e.to_string()))?;
            let job = Job::new(&name, program, target, parsed).map_err(|e| backup::backup_failure(&e))?.with_data_dir(custom_data_dir());
            os_scheduler::install(&job).map_err(|e| backup::backup_failure(&e))?;
            Ok(Some(name))
        },
        move |browser, _app, installed| {
            let os_job = match installed {
                Ok(os_job) => os_job,
                Err(failure) => return responder.send(Err(failure)),
            };
            let policy = &mut browser.settings.backup;
            let entry = match policy.schedules.iter_mut().find(|schedule| schedule.id == id) {
                Some(entry) => entry,
                None => {
                    policy.schedules.push(BackupSchedule { id: id.clone(), ..BackupSchedule::default() });
                    policy.schedules.last_mut().expect("just pushed")
                }
            };
            entry.cron = cron;
            entry.target = stored_target;
            entry.os_job = os_job;
            let answer = describe(entry, orbweave_sys::now_ms());
            reschedule(browser);
            browser.changed();
            responder.ok(answer);
        },
    );
}

fn remove(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let Some(schedule) = ctx.browser.settings.backup.schedules.iter().find(|schedule| schedule.id == id).cloned() else {
        return responder.fail(CommandError::not_found(format!("no backup schedule {id}")).with_hint("backup_schedule_list"));
    };
    let os_job = schedule.os_job.clone();
    background(
        ctx.browser,
        "backup-unschedule",
        move || -> Result<(), Failure> {
            if let Some(name) = &os_job {
                os_scheduler::uninstall(name).map_err(|e| backup::backup_failure(&e))?;
            }
            Ok(())
        },
        move |browser, _app, removed| {
            if let Err(failure) = removed {
                return responder.send(Err(failure));
            }
            browser.settings.backup.schedules.retain(|entry| entry.id != id);
            reschedule(browser);
            browser.changed();
            responder.ok(json!({ "removed": id, "osJob": schedule.os_job }));
        },
    );
}

pub fn due(policy: &BackupPolicy, checked_ms: i64, now_ms: i64) -> Vec<String> {
    let mut due: Vec<String> = policy
        .schedules
        .iter()
        .filter(|schedule| schedule.os_job.is_none())
        .filter(|schedule| {
            Schedule::parse(&schedule.cron).ok().and_then(|parsed| parsed.next_run_ms(checked_ms)).is_some_and(|next| next <= now_ms)
        })
        .map(|schedule| schedule.id.clone())
        .collect();
    if auto_due(policy, now_ms) {
        due.push(String::new());
    }
    due
}

pub fn auto_due(policy: &BackupPolicy, now_ms: i64) -> bool {
    policy.auto && policy.last_backup_ms.is_none_or(|last| last + i64::from(policy.interval_hours.max(1)) * HOUR_MS <= now_ms)
}

pub fn next_wake(policy: &BackupPolicy, now_ms: i64) -> Option<i64> {
    let cron = policy
        .schedules
        .iter()
        .filter(|schedule| schedule.os_job.is_none())
        .filter_map(|schedule| Schedule::parse(&schedule.cron).ok().and_then(|parsed| parsed.next_run_ms(now_ms)));
    let auto = policy.auto.then(|| policy.last_backup_ms.map_or(now_ms, |last| last + i64::from(policy.interval_hours.max(1)) * HOUR_MS));
    cron.chain(auto).min()
}

pub fn on_start(browser: &mut Browser, _app: &mut App) {
    browser.data.schedules.checked_ms = orbweave_sys::now_ms();
    reschedule(browser);
}

pub fn reschedule(browser: &mut Browser) {
    if let Some(tick) = browser.data.schedules.tick.take() {
        browser.timers.cancel(tick);
    }
    let now = orbweave_sys::now_ms();
    let Some(wake) = next_wake(&browser.settings.backup, now) else {
        return;
    };
    let delay = Duration::from_millis(wake.saturating_sub(now).max(1000) as u64).min(MAX_TICK);
    let tick = browser.timers.after(delay, Box::new(fire));
    browser.data.schedules.tick = Some(tick);
}

fn fire(browser: &mut Browser, app: &mut App) {
    browser.data.schedules.tick = None;
    let now = orbweave_sys::now_ms();
    let checked = std::mem::replace(&mut browser.data.schedules.checked_ms, now);
    for id in due(&browser.settings.backup, checked, now) {
        run_scheduled(browser, app, id);
    }
    reschedule(browser);
}

pub fn find_schedule(policy: &BackupPolicy, wanted: &str) -> Option<String> {
    policy
        .schedules
        .iter()
        .find(|schedule| schedule.id == wanted || schedule.os_job.as_deref() == Some(wanted) || job_name(&schedule.id) == wanted)
        .map(|schedule| schedule.id.clone())
}

pub fn is_scheduled_run(browser: &Browser, command: &str, args: &Value) -> bool {
    command == "backup.run" && text(args, "schedule").is_some_and(|wanted| find_schedule(&browser.settings.backup, wanted).is_some())
}

pub fn too_soon(last_run_ms: Option<i64>, now_ms: i64) -> Option<i64> {
    last_run_ms.map(|last| now_ms - last).filter(|since| (0..MIN_GAP_MS).contains(since))
}

pub fn run_on_request(browser: &mut Browser, app: &mut App, wanted: &str, responder: Responder) {
    let Some(id) = find_schedule(&browser.settings.backup, wanted) else {
        return responder.fail(CommandError::not_found(format!("no backup schedule {wanted}")).with_hint("backup_schedule_list"));
    };
    if browser.data.schedules.running.contains(&id) {
        return responder
            .fail(CommandError::new(ErrorCode::LeaseConflict, format!("schedule {id} is running now")).with_hint("backup_schedule_list"));
    }
    let last = browser.settings.backup.schedules.iter().find(|schedule| schedule.id == id).and_then(|schedule| schedule.last_run_ms);
    if let Some(since) = too_soon(last, orbweave_sys::now_ms()) {
        return responder.fail(
            CommandError::new(ErrorCode::ResourceLimit, format!("schedule {id} ran {}s ago", since / 1000))
                .with_hint("backup_schedule_list"),
        );
    }
    start_scheduled(
        browser,
        app,
        id,
        Box::new(move |browser, _app, outcome| {
            responder.send(outcome);
            quit_when_idle(browser);
        }),
    );
}

pub fn idle(browser: &Browser) -> bool {
    browser.options.agents_only
        && browser.windows.list.is_empty()
        && !browser.state.all_tabs().iter().any(|(_, tab)| browser.tabs.is_live(&tab.id))
        && browser.data.schedules.running.is_empty()
        && browser.data.jobs.pending() == 0
}

fn quit_when_idle(browser: &mut Browser) {
    if !idle(browser) {
        return;
    }
    browser.timers.after(
        QUIT_GRACE,
        Box::new(|browser, app| {
            if idle(browser) {
                browser.quit(app);
            }
        }),
    );
}

fn run_scheduled(browser: &mut Browser, app: &mut App, id: String) {
    if browser.data.schedules.running.contains(&id) {
        return;
    }
    start_scheduled(browser, app, id, Box::new(|_browser, _app, _outcome| {}));
}

fn start_scheduled(browser: &mut Browser, app: &mut App, id: String, then: backup::Finished) {
    let policy = &browser.settings.backup;
    let target_name = policy.schedules.iter().find(|schedule| schedule.id == id).map(|schedule| schedule.target.clone());
    let target = match backup::resolve_target(policy, target_name.as_deref()) {
        Ok(target) => target,
        Err(failure) => {
            record(browser, &id, Err(failure.clone()));
            return then(browser, app, Err(failure));
        }
    };
    let parts = Parts { sessions: policy.include_sessions, history: policy.include_history, site_data: false };
    browser.data.schedules.running.push(id.clone());
    let request = Request { target, space: None, parts, password: None, may_create_key: true };
    backup::start_backup(
        browser,
        app,
        request,
        Box::new(move |browser, app, outcome| {
            browser.data.schedules.running.retain(|running| *running != id);
            record(browser, &id, outcome.clone());
            then(browser, app, outcome);
        }),
    );
}

fn record(browser: &mut Browser, id: &str, outcome: Result<Value, Failure>) {
    let now = orbweave_sys::now_ms();
    if let Some(schedule) = browser.settings.backup.schedules.iter_mut().find(|schedule| schedule.id == id) {
        schedule.last_run_ms = Some(now);
        match &outcome {
            Ok(answer) => {
                schedule.last_backup = Some(field(answer, "name").to_owned());
                schedule.last_error = None;
            }
            Err(failure) => schedule.last_error = Some(failure.line()),
        }
    }
    if let Err(failure) = &outcome {
        browser.events.emit("backup.failed", json!({ "schedule": id, "error": failure.line() }));
    }
    browser.changed();
}

pub fn line(value: &Value) -> String {
    let mut out = format!("{:<3} {:<16} {}", field(value, "id"), field(value, "cron"), field(value, "target"));
    if let Some(next) = value.get("nextRunMs").and_then(Value::as_i64) {
        out.push_str(&format!("  next {}", backup::format_ms(next)));
    }
    if let Some(error) = value.get("lastError").and_then(Value::as_str) {
        out.push_str(&format!("  last error: {error}"));
    }
    out
}

pub fn list_lines(value: &Value) -> String {
    let schedules = value.get("schedules").and_then(Value::as_array).cloned().unwrap_or_default();
    if schedules.is_empty() {
        return "no backup schedules".into();
    }
    schedules.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, cron: &str, os_job: Option<&str>) -> BackupSchedule {
        BackupSchedule { id: id.into(), cron: cron.into(), target: "local".into(), os_job: os_job.map(str::to_owned), ..Default::default() }
    }

    #[test]
    fn only_schedules_without_an_os_job_run_inside_the_browser() {
        let mut policy = BackupPolicy::default();
        policy.schedules.push(entry("1", "* * * * *", None));
        policy.schedules.push(entry("2", "* * * * *", Some("schedule-2")));
        let now = 1_798_081_200_000;
        assert_eq!(due(&policy, now - 120_000, now), vec!["1".to_owned()]);
        assert!(due(&policy, now, now).is_empty());
    }

    #[test]
    fn the_interval_backup_runs_when_it_is_overdue() {
        let mut policy = BackupPolicy { auto: true, interval_hours: 24, ..BackupPolicy::default() };
        let now = 1_798_081_200_000;
        assert!(auto_due(&policy, now));
        policy.last_backup_ms = Some(now - HOUR_MS);
        assert!(!auto_due(&policy, now));
        assert_eq!(next_wake(&policy, now), Some(now + 23 * HOUR_MS));
        policy.auto = false;
        assert_eq!(next_wake(&policy, now), None);
    }

    #[test]
    fn os_jobs_name_their_schedule_by_id_or_job_name() {
        let mut policy = BackupPolicy::default();
        policy.schedules.push(entry("3", "0 3 * * *", Some("schedule-3")));
        assert_eq!(find_schedule(&policy, "3").as_deref(), Some("3"));
        assert_eq!(find_schedule(&policy, "schedule-3").as_deref(), Some("3"));
        assert_eq!(find_schedule(&policy, "4"), None);
    }

    #[test]
    fn a_schedule_is_not_run_again_within_a_minute() {
        let now = 1_798_081_200_000;
        assert_eq!(too_soon(Some(now - 5_000), now), Some(5_000));
        assert_eq!(too_soon(Some(now - MIN_GAP_MS), now), None);
        assert_eq!(too_soon(None, now), None);
        assert_eq!(too_soon(Some(now + 5_000), now), None);
    }

    #[test]
    fn job_names_are_valid_for_the_os_scheduler() {
        assert!(os_scheduler::validate_name(&job_name("12")).is_ok());
        assert_eq!(job_name_in("3", None), "schedule-3");
    }

    #[test]
    fn jobs_for_another_data_dir_get_their_own_name() {
        let work = job_name_in("3", Some(std::path::Path::new("/srv/orbweave/instances/work")));
        let ci = job_name_in("3", Some(std::path::Path::new("/srv/orbweave/instances/ci")));
        assert!(work.starts_with("schedule-3-") && work.len() == "schedule-3-".len() + 8, "{work}");
        assert_ne!(work, ci);
        assert!(os_scheduler::validate_name(&work).is_ok());
    }

    #[test]
    fn lines_show_the_next_run() {
        let value = describe(&entry("1", "0 3 * * *", None), 1_798_081_200_000);
        assert!(line(&value).starts_with("1   0 3 * * *        local  next "), "{}", line(&value));
        assert_eq!(list_lines(&json!({ "schedules": [] })), "no backup schedules");
    }
}
