use super::{DayFilter, Job, LABEL_PREFIX, Plan, SchedulerEnv, Step, day_filters, path_text, restricted, xml_escape};
use crate::cron::Field;
use crate::error::{Error, Result};
use std::path::PathBuf;

pub const MAX_INTERVALS: usize = 2000;

pub fn label(name: &str) -> String {
    format!("{LABEL_PREFIX}.{name}")
}

pub fn plist_path(name: &str, env: &SchedulerEnv) -> PathBuf {
    env.home.join("Library").join("LaunchAgents").join(format!("{}.plist", label(name)))
}

pub type Interval = Vec<(&'static str, u32)>;

pub fn calendar_intervals(job: &Job) -> Result<Vec<Interval>> {
    let schedule = &job.schedule;
    let axis = |field: Field, key: &'static str| -> Vec<Option<(&'static str, u32)>> {
        restricted(schedule, field).map_or_else(|| vec![None], |values| values.into_iter().map(|v| Some((key, v))).collect())
    };
    let mut day_parts: Vec<Option<(&'static str, u32)>> = Vec::new();
    for filter in day_filters(schedule) {
        match filter {
            DayFilter::Every => day_parts.push(None),
            DayFilter::Days(days) => day_parts.extend(days.into_iter().map(|d| Some(("Day", d)))),
            DayFilter::Weekdays(days) => day_parts.extend(days.into_iter().map(|d| Some(("Weekday", d)))),
            DayFilter::DaysAndWeekdays(..) => {
                return Err(Error::Unsupported(format!(
                    "launchd cannot require both a day of month and a day of week ({}); list the days explicitly",
                    schedule.source()
                )));
            }
        }
    }
    let months = axis(Field::Month, "Month");
    let hours = axis(Field::Hour, "Hour");
    let minutes = axis(Field::Minute, "Minute");
    let count = months.len() * day_parts.len() * hours.len() * minutes.len();
    if count > MAX_INTERVALS {
        return Err(Error::Unsupported(format!("{} expands to {count} launchd intervals; simplify the schedule", schedule.source())));
    }
    let mut intervals = Vec::with_capacity(count);
    for month in &months {
        for day in &day_parts {
            for hour in &hours {
                for minute in &minutes {
                    intervals.push([month, day, hour, minute].into_iter().flatten().copied().collect());
                }
            }
        }
    }
    Ok(intervals)
}

pub fn plist(job: &Job, env: &SchedulerEnv) -> Result<String> {
    let intervals = calendar_intervals(job)?;
    let log = xml_escape(&path_text(&env.log_file(&job.name)));
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    out.push_str("<plist version=\"1.0\">\n<dict>\n");
    out.push_str(&format!("\t<key>Label</key>\n\t<string>{}</string>\n", xml_escape(&label(&job.name))));
    out.push_str("\t<key>ProgramArguments</key>\n\t<array>\n");
    for arg in job.command_line() {
        out.push_str(&format!("\t\t<string>{}</string>\n", xml_escape(&arg)));
    }
    out.push_str("\t</array>\n\t<key>StartCalendarInterval</key>\n\t<array>\n");
    for interval in intervals {
        out.push_str("\t\t<dict>\n");
        for (key, value) in interval {
            out.push_str(&format!("\t\t\t<key>{key}</key>\n\t\t\t<integer>{value}</integer>\n"));
        }
        out.push_str("\t\t</dict>\n");
    }
    out.push_str("\t</array>\n");
    out.push_str("\t<key>RunAtLoad</key>\n\t<false/>\n");
    out.push_str("\t<key>ProcessType</key>\n\t<string>Background</string>\n");
    out.push_str(&format!("\t<key>StandardOutPath</key>\n\t<string>{log}</string>\n"));
    out.push_str(&format!("\t<key>StandardErrorPath</key>\n\t<string>{log}</string>\n"));
    out.push_str("</dict>\n</plist>\n");
    Ok(out)
}

fn domain(env: &SchedulerEnv) -> String {
    format!("gui/{}", env.uid)
}

pub fn install_plan(job: &Job, env: &SchedulerEnv) -> Result<Plan> {
    let path = plist_path(&job.name, env);
    let path_str = path_text(&path);
    let service = format!("{}/{}", domain(env), label(&job.name));
    Ok(Plan {
        backend: super::Backend::Launchd,
        writes: vec![(path.clone(), plist(job, env)?.into_bytes())],
        removes: vec![],
        steps: vec![Step::tolerant(&["launchctl", "bootout", &service]), Step::run(&["launchctl", "bootstrap", &domain(env), &path_str])],
    })
}

pub fn uninstall_plan(name: &str, env: &SchedulerEnv) -> Plan {
    let service = format!("{}/{}", domain(env), label(name));
    Plan {
        backend: super::Backend::Launchd,
        writes: vec![],
        removes: vec![plist_path(name, env)],
        steps: vec![Step::tolerant(&["launchctl", "bootout", &service])],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::tests::{env, job};

    #[test]
    fn intervals_cover_lists_and_either_day_rule() {
        assert_eq!(calendar_intervals(&job("* * * * *")).unwrap(), vec![Vec::<(&str, u32)>::new()]);
        assert_eq!(calendar_intervals(&job("30 2 * * *")).unwrap(), vec![vec![("Hour", 2), ("Minute", 30)]]);
        let either = calendar_intervals(&job("0 9 1 * mon")).unwrap();
        assert_eq!(either, vec![vec![("Day", 1), ("Hour", 9), ("Minute", 0)], vec![("Weekday", 1), ("Hour", 9), ("Minute", 0)]]);
        assert_eq!(calendar_intervals(&job("*/15 * * * *")).unwrap().len(), 4);
        assert_eq!(
            calendar_intervals(&job("0 0 1 jan,jul *")).unwrap(),
            vec![vec![("Month", 1), ("Day", 1), ("Hour", 0), ("Minute", 0)], vec![("Month", 7), ("Day", 1), ("Hour", 0), ("Minute", 0)]]
        );
        assert!(calendar_intervals(&job("0 0 */2 * mon")).is_err());
        assert_eq!(calendar_intervals(&job("0 0 1-20 * 1-5")).unwrap().len(), 25);
    }

    #[test]
    fn plist_escapes_and_names_the_job() {
        let text = plist(&job("30 2 * * *"), &env()).unwrap();
        assert!(text.contains("<string>page.pulkit.orbweave.backup.nightly</string>"));
        assert!(text.contains("<string>/Applications/Orb Weave/orbweave</string>"));
        assert!(text.contains("<string>folder:/backups/50% off</string>"));
        assert!(text.contains("<key>Hour</key>\n\t\t\t<integer>2</integer>"));
        assert!(text.contains("backup-nightly.log</string>"));
        assert_eq!(plist_path("nightly", &env()), PathBuf::from("/home/me/Library/LaunchAgents/page.pulkit.orbweave.backup.nightly.plist"));
    }

    #[test]
    fn install_boots_out_then_bootstraps() {
        let plan = install_plan(&job("@daily"), &env()).unwrap();
        assert_eq!(plan.steps[0].argv, ["launchctl", "bootout", "gui/501/page.pulkit.orbweave.backup.nightly"]);
        assert!(plan.steps[0].allow_failure);
        assert_eq!(plan.steps[1].argv[..3], ["launchctl", "bootstrap", "gui/501"]);
        let undo = uninstall_plan("nightly", &env());
        assert_eq!(undo.removes, vec![plist_path("nightly", &env())]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn plist_passes_plutil_lint() {
        let dir = std::env::temp_dir().join(format!("ow-plist-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("job.plist");
        std::fs::write(&file, plist(&job("5,35 */6 1,15 * sat"), &env()).unwrap()).unwrap();
        let status = std::process::Command::new("plutil").arg("-lint").arg(&file).output().unwrap();
        assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stdout));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
