use super::{Backend, DayFilter, Job, Plan, SchedulerEnv, Step, UNIT_PREFIX, day_filters, restricted};
use crate::cron::Field;
use crate::error::Result;
use std::path::PathBuf;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

pub fn unit_name(name: &str) -> String {
    format!("{UNIT_PREFIX}-{name}")
}

pub fn unit_dir(env: &SchedulerEnv) -> PathBuf {
    env.config_home.join("systemd").join("user")
}

fn two_digits(values: Option<Vec<u32>>) -> String {
    values.map_or_else(|| "*".to_owned(), |v| v.iter().map(|n| format!("{n:02}")).collect::<Vec<_>>().join(","))
}

fn weekday_names(values: &[u32]) -> String {
    values.iter().map(|d| WEEKDAYS[*d as usize % 7]).collect::<Vec<_>>().join(",")
}

pub fn on_calendar(job: &Job) -> Vec<String> {
    let schedule = &job.schedule;
    let month = two_digits(restricted(schedule, Field::Month));
    let hour = two_digits(restricted(schedule, Field::Hour));
    let minute = two_digits(restricted(schedule, Field::Minute));
    day_filters(schedule)
        .into_iter()
        .map(|filter| {
            let (weekdays, days) = match filter {
                DayFilter::Every => (None, "*".to_owned()),
                DayFilter::Days(d) => (None, two_digits(Some(d))),
                DayFilter::Weekdays(w) => (Some(weekday_names(&w)), "*".to_owned()),
                DayFilter::DaysAndWeekdays(d, w) => (Some(weekday_names(&w)), two_digits(Some(d))),
            };
            let date = format!("*-{month}-{days} {hour}:{minute}:00");
            match weekdays {
                Some(w) => format!("{w} {date}"),
                None => date,
            }
        })
        .collect()
}

pub fn quote_exec_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            '$' => out.push_str("$$"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn service_unit(job: &Job) -> String {
    let exec: Vec<String> = job.command_line().iter().map(|a| quote_exec_arg(a)).collect();
    format!("[Unit]\nDescription=orbweave backup ({})\n\n[Service]\nType=oneshot\nExecStart={}\n", job.name, exec.join(" "))
}

pub fn timer_unit(job: &Job) -> String {
    let mut out = format!("[Unit]\nDescription=orbweave backup schedule ({})\n\n[Timer]\n", job.name);
    for line in on_calendar(job) {
        out.push_str(&format!("OnCalendar={line}\n"));
    }
    out.push_str("Persistent=true\n\n[Install]\nWantedBy=timers.target\n");
    out
}

pub fn install_plan(job: &Job, env: &SchedulerEnv) -> Result<Plan> {
    let unit = unit_name(&job.name);
    let dir = unit_dir(env);
    let timer = format!("{unit}.timer");
    Ok(Plan {
        backend: Backend::SystemdUser,
        writes: vec![
            (dir.join(format!("{unit}.service")), service_unit(job).into_bytes()),
            (dir.join(&timer), timer_unit(job).into_bytes()),
        ],
        removes: vec![],
        steps: vec![Step::run(&["systemctl", "--user", "daemon-reload"]), Step::run(&["systemctl", "--user", "enable", "--now", &timer])],
    })
}

pub fn uninstall_plan(name: &str, env: &SchedulerEnv) -> Plan {
    let unit = unit_name(name);
    let dir = unit_dir(env);
    let timer = format!("{unit}.timer");
    Plan {
        backend: Backend::SystemdUser,
        writes: vec![],
        removes: vec![dir.join(&timer), dir.join(format!("{unit}.service"))],
        steps: vec![
            Step::tolerant(&["systemctl", "--user", "disable", "--now", &timer]),
            Step::tolerant(&["systemctl", "--user", "daemon-reload"]),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::tests::{env, job};

    #[test]
    fn calendar_expressions() {
        assert_eq!(on_calendar(&job("30 2 * * *")), vec!["*-*-* 02:30:00"]);
        assert_eq!(on_calendar(&job("*/20 * * * *")), vec!["*-*-* *:00,20,40:00"]);
        assert_eq!(on_calendar(&job("0 9 * * mon-fri")), vec!["Mon,Tue,Wed,Thu,Fri *-*-* 09:00:00"]);
        assert_eq!(on_calendar(&job("0 0 1,15 jan *")), vec!["*-01-01,15 00:00:00"]);
        assert_eq!(on_calendar(&job("0 9 13 * fri")), vec!["*-*-13 09:00:00", "Fri *-*-* 09:00:00"]);
        assert_eq!(on_calendar(&job("0 9 */10 * sun")), vec!["Sun *-*-01,11,21,31 09:00:00"]);
    }

    #[test]
    fn units_quote_and_escape_the_command() {
        let service = service_unit(&job("@daily"));
        assert!(
            service.contains("ExecStart=\"/Applications/Orb Weave/orbweave\" \"backup\" \"run\" \"--target\" \"folder:/backups/50%% off\"")
        );
        assert_eq!(quote_exec_arg("a\"b\\c$d"), "\"a\\\"b\\\\c$$d\"");
        let timer = timer_unit(&job("0 9 13 * fri"));
        assert_eq!(timer.matches("OnCalendar=").count(), 2);
        assert!(timer.contains("Persistent=true"));
    }

    #[test]
    fn plans_enable_and_disable_the_timer() {
        let plan = install_plan(&job("@daily"), &env()).unwrap();
        assert_eq!(plan.writes.len(), 2);
        assert!(plan.writes[0].0.ends_with("systemd/user/orbweave-backup-nightly.service"));
        assert_eq!(plan.steps[1].argv, ["systemctl", "--user", "enable", "--now", "orbweave-backup-nightly.timer"]);
        let undo = uninstall_plan("nightly", &env());
        assert_eq!(undo.removes.len(), 2);
        assert!(undo.steps.iter().all(|s| s.allow_failure));
    }
}
