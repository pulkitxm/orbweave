mod args;
pub mod complete;
pub mod help;
mod words;

use std::fmt;

use serde_json::Value;

use crate::command::CommandSpec;
use crate::registry::Registry;
use crate::text::{clip, edit_distance};

pub use args::{JSON_ARGS_FLAG, PARAMS_FLAG, coerce};
pub use complete::{COMPLETE_COMMAND, COMPLETIONS_COMMAND, Shell, complete, script};
pub use words::split_words;

pub const HELP_COMMAND: &str = "help";

pub const RESERVED_WORDS: &[&str] = &[HELP_COMMAND, COMPLETIONS_COMMAND, COMPLETE_COMMAND, "mcp", "open", "version"];

pub const ALIASES: &[(&str, &[&str])] = &[
    ("open", &["tab", "open"]),
    ("snap", &["snapshot"]),
    ("close", &["tab", "close"]),
    ("tabs", &["tabs", "list"]),
    ("ask", &["ask", "human"]),
    ("events", &["events", "read"]),
];

pub fn expand_alias<S: AsRef<str>>(registry: &Registry, words: &[S]) -> Option<Vec<String>> {
    let first = words.first()?.as_ref();
    let (_, path) = ALIASES.iter().find(|(alias, _)| *alias == first)?;
    if registry.by_cli_path(words).is_some() {
        return None;
    }
    registry.by_cli_path(path).filter(|spec| spec.cli == *path)?;
    let mut expanded: Vec<String> = path.iter().map(|word| (*word).to_owned()).collect();
    expanded.extend(words[1..].iter().map(|word| word.as_ref().to_owned()));
    Some(expanded)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Invocation {
    Run { id: &'static str, args: Value },
    Print(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError {
    pub message: String,
    pub help_command: Option<String>,
}

impl UsageError {
    pub fn new(message: impl Into<String>, help_command: Option<String>) -> Self {
        UsageError { message: message.into(), help_command }
    }

    fn for_command(program: &str, spec: &CommandSpec, message: String) -> Self {
        UsageError::new(message, Some(format!("{program} {} --help", spec.cli_path())))
    }
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(command) = &self.help_command {
            write!(f, "\nRun '{command}' for usage.")?;
        }
        Ok(())
    }
}

impl std::error::Error for UsageError {}

pub fn parse<S: AsRef<str>>(registry: &Registry, argv: &[S]) -> Result<Invocation, UsageError> {
    let expanded = expand_alias(registry, argv);
    let words: Vec<&str> = match &expanded {
        Some(expanded) => expanded.iter().map(String::as_str).collect(),
        None => argv.iter().map(AsRef::as_ref).collect(),
    };
    let program = registry.program();
    if words.first() == Some(&HELP_COMMAND) {
        return help_topic(registry, &words[1..]);
    }
    if let Some(spec) = registry.by_cli_path(&words) {
        let rest = &words[spec.cli.len()..];
        if args::wants_help(rest) {
            return Ok(Invocation::Print(help::command(registry, spec)));
        }
        let args = args::parse_args(program, spec, rest)?;
        return Ok(Invocation::Run { id: spec.id, args });
    }
    match words.first().copied() {
        None | Some("-h" | "--help") => Ok(Invocation::Print(help::root(registry))),
        Some(COMPLETE_COMMAND) => Ok(Invocation::Print(complete_request(registry, &words[1..]))),
        Some(COMPLETIONS_COMMAND) => completions_script(program, &words[1..]),
        Some(_) => path_help(registry, &words),
    }
}

fn help_topic(registry: &Registry, words: &[&str]) -> Result<Invocation, UsageError> {
    if words.is_empty() {
        return Ok(Invocation::Print(help::root(registry)));
    }
    if let Some(spec) = registry.by_cli_path(words)
        && spec.cli.len() == words.len()
    {
        return Ok(Invocation::Print(help::command(registry, spec)));
    }
    topic_or_unknown(registry, words)
}

fn path_help(registry: &Registry, words: &[&str]) -> Result<Invocation, UsageError> {
    let path: Vec<&str> = words.iter().copied().take_while(|word| !word.starts_with('-')).collect();
    let rest = &words[path.len()..];
    if !path.is_empty() && registry.under_cli_prefix(&path).next().is_some() && !rest.is_empty() && !args::wants_help(rest) {
        return Err(UsageError::new(
            format!("{} needs a subcommand", path.join(" ")),
            Some(format!("{} {} --help", registry.program(), path.join(" "))),
        ));
    }
    topic_or_unknown(registry, &path)
}

fn topic_or_unknown(registry: &Registry, path: &[&str]) -> Result<Invocation, UsageError> {
    let topic = match path {
        [single] => help::group(registry, single).or_else(|| help::prefix(registry, path)),
        _ => help::prefix(registry, path),
    };
    topic.map(Invocation::Print).ok_or_else(|| unknown_command(registry, path))
}

fn unknown_command(registry: &Registry, path: &[&str]) -> UsageError {
    if path.is_empty() {
        return UsageError::new("expected a command before any flags", Some(format!("{} --help", registry.program())));
    }
    let typed = path.join(" ");
    let mut candidates: Vec<&[&str]> = registry.cli_commands().map(|spec| spec.cli).collect();
    let firsts: Vec<[&str; 1]> = registry.cli_commands().map(|spec| [spec.cli[0]]).collect();
    candidates.extend(firsts.iter().map(|first| first.as_slice()));
    let mut best: Option<(usize, String)> = None;
    for candidate in candidates {
        let wanted = candidate.join(" ");
        let compared = path[..candidate.len().min(path.len())].join(" ");
        let limit = (compared.chars().count() / 3).max(1);
        if compared.chars().count().abs_diff(wanted.chars().count()) > limit {
            continue;
        }
        let distance = edit_distance(&compared, &wanted);
        if distance > 0 && distance <= limit && best.as_ref().is_none_or(|(current, _)| distance < *current) {
            best = Some((distance, wanted));
        }
    }
    let hint = best.map(|(_, wanted)| format!(" (did you mean {wanted:?}?)")).unwrap_or_default();
    UsageError::new(format!("unknown command {:?}{hint}", clip(&typed)), Some(format!("{} --help", registry.program())))
}

fn complete_request(registry: &Registry, words: &[&str]) -> String {
    let mut current = "";
    let mut rest = words;
    if let Some(first) = rest.first()
        && let Some(value) = first.strip_prefix("--cur=")
    {
        current = value;
        rest = &rest[1..];
    }
    if rest.first() == Some(&"--") {
        rest = &rest[1..];
    }
    complete(registry, rest, current).join("\n")
}

fn completions_script(program: &str, words: &[&str]) -> Result<Invocation, UsageError> {
    let names: Vec<&str> = Shell::ALL.iter().map(|shell| shell.name()).collect();
    let wanted = words.first().copied().unwrap_or_default();
    match Shell::parse(wanted) {
        Some(shell) if words.len() == 1 => Ok(Invocation::Print(script(shell, program))),
        _ => Err(UsageError::new(format!("{COMPLETIONS_COMMAND} expects one of {}", names.join(", ")), Some(format!("{program} --help")))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sample::sample;

    fn printed(words: &[&str]) -> String {
        match parse(&sample(), words).unwrap() {
            Invocation::Print(text) => text,
            other => panic!("expected printed output, got {other:?}"),
        }
    }

    fn failed(words: &[&str]) -> UsageError {
        parse(&sample(), words).unwrap_err()
    }

    #[test]
    fn runs_a_command_with_normalized_args() {
        let invocation = parse(&sample(), &["tab", "open", "https://a.test"]).unwrap();
        assert_eq!(
            invocation,
            Invocation::Run { id: "tab.open", args: json!({"url": "https://a.test", "background": true, "wait_until": "load"}) }
        );
    }

    #[test]
    fn accepts_owned_strings() {
        let argv: Vec<String> = vec!["space".into(), "list".into()];
        assert!(matches!(parse(&sample(), &argv).unwrap(), Invocation::Run { id: "space.list", .. }));
    }

    #[test]
    fn root_help_for_no_words_and_help_flags() {
        let root = help::root(&sample());
        assert_eq!(printed(&[]), root);
        assert_eq!(printed(&["--help"]), root);
        assert_eq!(printed(&["-h"]), root);
        assert_eq!(printed(&["help"]), root);
    }

    #[test]
    fn command_help_by_flag_or_help_word() {
        let registry = sample();
        let expected = help::command(&registry, registry.get("tab.open").unwrap());
        assert_eq!(printed(&["tab", "open", "--help"]), expected);
        assert_eq!(printed(&["tab", "open", "https://a.test", "-h"]), expected);
        assert_eq!(printed(&["help", "tab", "open"]), expected);
    }

    #[test]
    fn group_help_for_a_bare_group_word() {
        let registry = sample();
        let expected = help::group(&registry, "tab").unwrap();
        assert_eq!(printed(&["tab"]), expected);
        assert_eq!(printed(&["tab", "--help"]), expected);
        assert_eq!(printed(&["help", "tab"]), expected);
    }

    #[test]
    fn group_without_subcommand_but_with_flags_is_an_error() {
        let error = failed(&["tab", "--limit", "3"]);
        assert_eq!(error.message, "tab needs a subcommand");
        assert_eq!(error.help_command.as_deref(), Some("orbweave tab --help"));
    }

    #[test]
    fn unknown_commands_get_suggestions() {
        assert_eq!(
            failed(&["tab", "opne", "https://a.test"]).message,
            "unknown command \"tab opne https://a.test\" (did you mean \"tab open\"?)"
        );
        assert_eq!(failed(&["tabb"]).message, "unknown command \"tabb\" (did you mean \"tab\"?)");
        assert_eq!(failed(&["zzzzzz"]).message, "unknown command \"zzzzzz\"");
        assert_eq!(failed(&["help", "tab", "opne"]).message, "unknown command \"tab opne\" (did you mean \"tab open\"?)");
    }

    #[test]
    fn flags_without_a_command_ask_for_one() {
        let error = failed(&["--bogus"]);
        assert_eq!(error.message, "expected a command before any flags");
        assert_eq!(error.help_command.as_deref(), Some("orbweave --help"));
    }

    #[test]
    fn usage_errors_point_at_help() {
        let error = failed(&["tab", "screenshot"]);
        assert_eq!(error.to_string(), "<tab-id> is required\nRun 'orbweave tab screenshot --help' for usage.");
    }

    #[test]
    fn aliases_expand_to_their_commands() {
        let invocation = parse(&sample(), &["open", "https://a.test"]).unwrap();
        assert!(matches!(invocation, Invocation::Run { id: "tab.open", .. }), "{invocation:?}");
        assert_eq!(expand_alias(&sample(), &["snap"]), None);
        assert_eq!(expand_alias(&sample(), &["tab", "open"]), None);
    }

    #[test]
    fn the_help_word_always_prints_help_even_with_a_help_command() {
        let mut registry = sample();
        let mut spec = registry.get("space.list").unwrap().clone();
        spec.id = "help";
        spec.cli = &["help"];
        registry.add(spec).unwrap();
        assert!(matches!(parse(&registry, &["help"]).unwrap(), Invocation::Print(_)));
        assert!(matches!(parse(&registry, &["help", "tab", "open"]).unwrap(), Invocation::Print(_)));
    }

    #[test]
    fn completion_requests_print_candidates() {
        assert_eq!(printed(&["__complete", "--cur=sc", "--", "tab"]), "screenshot");
        assert_eq!(printed(&["__complete", "--cur=j", "--", "tab", "screenshot", "t_1", "--format"]), "jpeg");
    }

    #[test]
    fn completion_scripts_by_shell_name() {
        assert!(printed(&["completions", "zsh"]).starts_with("#compdef orbweave"));
        assert!(printed(&["completions", "pwsh"]).contains("Register-ArgumentCompleter"));
        assert_eq!(failed(&["completions", "tcsh"]).message, "completions expects one of bash, zsh, fish, powershell");
    }
}
