use super::{Backend, DayFilter, Job, Plan, SchedulerEnv, Step, day_filters, path_text, restricted, xml_escape};
use crate::cron::Field;
use crate::error::{Error, Result};
use std::path::PathBuf;

pub const MAX_TRIGGERS: usize = 48;
const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

pub fn task_name(name: &str) -> String {
    format!("\\orbweave\\backup-{name}")
}

pub fn xml_path(name: &str, env: &SchedulerEnv) -> PathBuf {
    env.work_dir.join(format!("backup-{name}.xml"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub hour: u32,
    pub minute: u32,
    pub repeat_minutes: Option<u32>,
}

fn progression(values: &[u32], span: u32) -> Option<(u32, u32)> {
    let (&first, rest) = values.split_first()?;
    let step = rest.first().map_or(span, |second| second - first);
    if step == 0 || !span.is_multiple_of(step) || first >= step {
        return None;
    }
    let expected: Vec<u32> = (0..span / step).map(|i| first + i * step).collect();
    (expected == values).then_some((first, step))
}

pub fn starts(job: &Job) -> Result<Vec<Start>> {
    let minutes = job.schedule.set(Field::Minute).values();
    let hours = job.schedule.set(Field::Hour).values();
    let all_hours = restricted(&job.schedule, Field::Hour).is_none();
    if minutes.len() > 1
        && all_hours
        && let Some((first, step)) = progression(&minutes, 60)
    {
        return Ok(vec![Start { hour: 0, minute: first, repeat_minutes: Some(step) }]);
    }
    if minutes.len() == 1
        && hours.len() > 1
        && let Some((first, step)) = progression(&hours, 24)
    {
        return Ok(vec![Start { hour: first, minute: minutes[0], repeat_minutes: Some(step * 60) }]);
    }
    Ok(hours.iter().flat_map(|h| minutes.iter().map(move |m| Start { hour: *h, minute: *m, repeat_minutes: None })).collect())
}

fn schedule_xml(filter: &DayFilter, months: &Option<Vec<u32>>) -> Result<String> {
    let month_list = |list: &[u32]| list.iter().map(|m| format!("<{}/>", MONTHS[*m as usize - 1])).collect::<String>();
    let weekday_list = |list: &[u32]| list.iter().map(|d| format!("<{}/>", WEEKDAYS[*d as usize % 7])).collect::<String>();
    let all_months: Vec<u32> = (1..=12).collect();
    Ok(match (filter, months) {
        (DayFilter::Every, None) => "<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>".into(),
        (DayFilter::Every, Some(m)) => {
            let days: String = (1..=31).map(|d| format!("<Day>{d}</Day>")).collect();
            format!("<ScheduleByMonth><DaysOfMonth>{days}</DaysOfMonth><Months>{}</Months></ScheduleByMonth>", month_list(m))
        }
        (DayFilter::Days(days), m) => {
            let days: String = days.iter().map(|d| format!("<Day>{d}</Day>")).collect();
            format!(
                "<ScheduleByMonth><DaysOfMonth>{days}</DaysOfMonth><Months>{}</Months></ScheduleByMonth>",
                month_list(m.as_deref().unwrap_or(&all_months))
            )
        }
        (DayFilter::Weekdays(w), None) => {
            format!("<ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>{}</DaysOfWeek></ScheduleByWeek>", weekday_list(w))
        }
        (DayFilter::Weekdays(w), Some(m)) => format!(
            "<ScheduleByMonthDayOfWeek><Weeks><Week>1</Week><Week>2</Week><Week>3</Week><Week>4</Week><Week>Last</Week></Weeks><DaysOfWeek>{}</DaysOfWeek><Months>{}</Months></ScheduleByMonthDayOfWeek>",
            weekday_list(w),
            month_list(m)
        ),
        (DayFilter::DaysAndWeekdays(..), _) => {
            return Err(Error::Unsupported("Task Scheduler cannot require both a day of month and a day of week".into()));
        }
    })
}

pub fn triggers(job: &Job) -> Result<Vec<String>> {
    let months = restricted(&job.schedule, Field::Month);
    let filters = day_filters(&job.schedule);
    let starts = starts(job)?;
    let count = starts.len() * filters.len();
    if count > MAX_TRIGGERS {
        return Err(Error::Unsupported(format!(
            "{} needs {count} Task Scheduler triggers (the limit is {MAX_TRIGGERS}); use a step such as */15",
            job.schedule.source()
        )));
    }
    let mut out = Vec::with_capacity(count);
    for filter in &filters {
        let body = schedule_xml(filter, &months)?;
        for start in &starts {
            let repetition = start
                .repeat_minutes
                .map(|m| format!("<Repetition><Interval>PT{m}M</Interval><Duration>P1D</Duration><StopAtDurationEnd>false</StopAtDurationEnd></Repetition>"))
                .unwrap_or_default();
            out.push(format!(
                "<CalendarTrigger>{repetition}<StartBoundary>2000-01-01T{:02}:{:02}:00</StartBoundary><Enabled>true</Enabled>{body}</CalendarTrigger>",
                start.hour, start.minute
            ));
        }
    }
    Ok(out)
}

pub fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

pub fn task_xml(job: &Job) -> Result<String> {
    let triggers = triggers(job)?.join("");
    let arguments: Vec<String> = job.arguments().iter().map(|a| quote_windows_arg(a)).collect();
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\"><RegistrationInfo><Description>orbweave backup ({name})</Description></RegistrationInfo><Triggers>{triggers}</Triggers><Principals><Principal id=\"Author\"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT2H</ExecutionTimeLimit><Enabled>true</Enabled></Settings><Actions Context=\"Author\"><Exec><Command>{command}</Command><Arguments>{args}</Arguments></Exec></Actions></Task>\r\n",
        name = xml_escape(&job.name),
        command = xml_escape(&path_text(&job.program)),
        args = xml_escape(&arguments.join(" ")),
    ))
}

pub fn utf16_with_bom(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

pub fn install_plan(job: &Job, env: &SchedulerEnv) -> Result<Plan> {
    let path = xml_path(&job.name, env);
    let path_str = path_text(&path);
    let name = task_name(&job.name);
    Ok(Plan {
        backend: Backend::TaskScheduler,
        writes: vec![(path.clone(), utf16_with_bom(&task_xml(job)?))],
        removes: vec![],
        steps: vec![Step::run(&["schtasks", "/Create", "/TN", &name, "/XML", &path_str, "/F"])],
    })
}

pub fn uninstall_plan(name: &str, env: &SchedulerEnv) -> Plan {
    let task = task_name(name);
    Plan {
        backend: Backend::TaskScheduler,
        writes: vec![],
        removes: vec![xml_path(name, env)],
        steps: vec![Step::tolerant(&["schtasks", "/Delete", "/TN", &task, "/F"])],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::tests::{env, job};

    #[test]
    fn steps_become_repetitions() {
        assert_eq!(starts(&job("*/15 * * * *")).unwrap(), vec![Start { hour: 0, minute: 0, repeat_minutes: Some(15) }]);
        assert_eq!(starts(&job("5-59/10 * * * *")).unwrap(), vec![Start { hour: 0, minute: 5, repeat_minutes: Some(10) }]);
        assert_eq!(starts(&job("30 */6 * * *")).unwrap(), vec![Start { hour: 0, minute: 30, repeat_minutes: Some(360) }]);
        assert_eq!(starts(&job("0 9,17 * * *")).unwrap().len(), 2);
        assert_eq!(starts(&job("15 3 * * *")).unwrap(), vec![Start { hour: 3, minute: 15, repeat_minutes: None }]);
        assert_eq!(starts(&job("* * * * *")).unwrap(), vec![Start { hour: 0, minute: 0, repeat_minutes: Some(1) }]);
    }

    #[test]
    fn triggers_choose_the_right_schedule_kind() {
        let one = |e: &str| triggers(&job(e)).unwrap();
        assert!(one("0 3 * * *")[0].contains("<ScheduleByDay>"));
        assert!(one("0 3 * * mon,fri")[0].contains("<DaysOfWeek><Monday/><Friday/></DaysOfWeek>"));
        assert!(one("0 3 1 * *")[0].contains("<DaysOfMonth><Day>1</Day></DaysOfMonth><Months><January/>"));
        assert!(one("0 3 * jun sat")[0].contains("<ScheduleByMonthDayOfWeek>"));
        assert_eq!(one("0 9 13 * fri").len(), 2);
        assert!(one("*/5 * * * *")[0].contains("<Interval>PT5M</Interval>"));
        assert!(triggers(&job("0 0 */2 * mon")).is_err());
        assert!(triggers(&job("1,2,3,4,5,6,7 0-12 * * *")).is_err());
    }

    #[test]
    fn windows_arguments_are_quoted() {
        assert_eq!(quote_windows_arg("run"), "run");
        assert_eq!(quote_windows_arg("folder:C:\\My Backups\\"), "\"folder:C:\\My Backups\\\\\"");
        assert_eq!(quote_windows_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quote_windows_arg(""), "\"\"");
    }

    #[test]
    fn xml_is_utf16_and_escaped() {
        let xml = task_xml(&job("0 3 * * *")).unwrap();
        assert!(xml.contains("<Command>/Applications/Orb Weave/orbweave</Command>"));
        assert!(xml.contains("<Arguments>backup run --target &quot;folder:/backups/50% off&quot; --schedule nightly</Arguments>"));
        let bytes = utf16_with_bom(&xml);
        assert_eq!(&bytes[..4], &[0xFF, 0xFE, b'<', 0]);
        let plan = install_plan(&job("0 3 * * *"), &env()).unwrap();
        assert_eq!(plan.steps[0].argv[..4], ["schtasks", "/Create", "/TN", "\\orbweave\\backup-nightly"]);
        assert!(uninstall_plan("nightly", &env()).steps[0].allow_failure);
    }
}
