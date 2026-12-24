use super::{Backend, Job, Plan, SchedulerEnv, Step, path_text};
use crate::error::Result;

pub fn marker(name: &str) -> String {
    format!("# orbweave-backup:{name}")
}

pub fn shell_quote(arg: &str) -> String {
    if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:=@,+".contains(&b)) {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn job_line(job: &Job, env: &SchedulerEnv) -> String {
    let command: Vec<String> = job.command_line().iter().map(|a| shell_quote(a)).collect();
    let log = shell_quote(&path_text(&env.log_file(&job.name)));
    let line = format!("{} {} >> {} 2>&1", job.schedule.source(), command.join(" "), log);
    line.replace('%', "\\%")
}

pub fn without_job(existing: &str, name: &str) -> String {
    let marker = marker(name);
    let mut out = Vec::new();
    let mut skip_next = false;
    for line in existing.lines() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if line.trim_end() == marker {
            skip_next = true;
            continue;
        }
        out.push(line);
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

pub fn with_job(existing: &str, job: &Job, env: &SchedulerEnv) -> String {
    let mut text = without_job(existing, &job.name);
    text.push_str(&marker(&job.name));
    text.push('\n');
    text.push_str(&job_line(job, env));
    text.push('\n');
    text
}

fn write_step(content: String) -> Step {
    Step { argv: vec!["crontab".into(), "-".into()], allow_failure: false, stdin: Some(content) }
}

pub fn install_plan(job: &Job, env: &SchedulerEnv, existing: &str) -> Result<Plan> {
    Ok(Plan { backend: Backend::Crontab, writes: vec![], removes: vec![], steps: vec![write_step(with_job(existing, job, env))] })
}

pub fn uninstall_plan(name: &str, existing: &str) -> Plan {
    Plan { backend: Backend::Crontab, writes: vec![], removes: vec![], steps: vec![write_step(without_job(existing, name))] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::tests::{env, job};

    #[test]
    fn quoting_is_shell_safe() {
        assert_eq!(shell_quote("plain-arg"), "plain-arg");
        assert_eq!(shell_quote("has space"), "'has space'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn job_line_escapes_percent_and_quotes_paths() {
        let line = job_line(&job("30 2 * * *"), &env());
        assert!(line.starts_with(
            "30 2 * * * '/Applications/Orb Weave/orbweave' backup run --target 'folder:/backups/50\\% off' --schedule nightly >> "
        ));
        assert!(line.ends_with(" 2>&1"));
    }

    #[test]
    fn install_replaces_and_uninstall_removes_only_our_lines() {
        let existing = "MAILTO=me\n0 * * * * /usr/bin/true\n";
        let installed = with_job(existing, &job("30 2 * * *"), &env());
        assert!(installed.starts_with(existing));
        assert_eq!(installed.matches("# orbweave-backup:nightly").count(), 1);
        let again = with_job(&installed, &job("0 3 * * *"), &env());
        assert_eq!(again.matches("# orbweave-backup:nightly").count(), 1);
        assert!(again.contains("\n0 3 * * * ") && !again.contains("30 2 * * *"));
        assert_eq!(without_job(&again, "nightly"), existing);
        assert_eq!(without_job("", "nightly"), "");
        let plan = install_plan(&job("@daily"), &env(), existing).unwrap();
        assert_eq!(plan.steps[0].argv, ["crontab", "-"]);
        assert!(plan.steps[0].stdin.as_deref().unwrap().contains("# orbweave-backup:nightly"));
    }
}
