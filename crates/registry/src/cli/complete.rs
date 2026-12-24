use crate::command::CommandSpec;
use crate::registry::Registry;
use crate::shape::{Field, Shape};

use super::HELP_COMMAND;
use super::args::{flag_names, is_flag, lookup, takes_value};

pub const COMPLETE_COMMAND: &str = "__complete";
pub const COMPLETIONS_COMMAND: &str = "completions";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    PowerShell,
}

impl Shell {
    pub const ALL: [Shell; 4] = [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::PowerShell];

    pub const fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
            Shell::PowerShell => "powershell",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "pwsh" => Some(Shell::PowerShell),
            other => Self::ALL.into_iter().find(|shell| shell.name() == other),
        }
    }
}

const BASH: &str = r#"_FUNCTION() {
  local IFS=$'\n'
  COMPREPLY=($(PROGRAM __complete "--cur=${COMP_WORDS[COMP_CWORD]}" -- "${COMP_WORDS[@]:1:COMP_CWORD-1}" 2>/dev/null))
}
complete -o default -F _FUNCTION PROGRAM
"#;

const ZSH: &str = r#"#compdef PROGRAM
_FUNCTION() {
  local -a candidates
  candidates=(${(f)"$(PROGRAM __complete "--cur=${words[CURRENT]}" -- "${(@)words[2,CURRENT-1]}" 2>/dev/null)"})
  compadd -a candidates
}
if [[ "$funcstack[1]" = "_FUNCTION" ]]; then _FUNCTION "$@"; else compdef _FUNCTION PROGRAM; fi
"#;

const FISH: &str = r#"complete -c PROGRAM -f -a '(PROGRAM __complete "--cur="(commandline -ct) -- (commandline -opc)[2..-1] 2>/dev/null)'
"#;

const POWERSHELL: &str = r#"Register-ArgumentCompleter -Native -CommandName PROGRAM -ScriptBlock {
  param($wordToComplete, $commandAst, $cursorPosition)
  $prior = @($commandAst.CommandElements | Select-Object -Skip 1 | Where-Object { $_.Extent.EndOffset -lt $cursorPosition } | ForEach-Object { $_.ToString() })
  PROGRAM __complete "--cur=$wordToComplete" -- @prior 2>$null | ForEach-Object {
    [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
  }
}
"#;

pub fn script(shell: Shell, program: &str) -> String {
    let template = match shell {
        Shell::Bash => BASH,
        Shell::Zsh => ZSH,
        Shell::Fish => FISH,
        Shell::PowerShell => POWERSHELL,
    };
    let function: String = program.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    template.replace("_FUNCTION", &format!("_{function}")).replace("PROGRAM", program)
}

pub fn complete<S: AsRef<str>>(registry: &Registry, prior: &[S], current: &str) -> Vec<String> {
    let prior: Vec<&str> = prior.iter().map(AsRef::as_ref).collect();
    if let Some(spec) = registry.by_cli_path(&prior) {
        return complete_arguments(spec, &prior[spec.cli.len()..], current);
    }
    let mut options: Vec<String> = match prior.as_slice() {
        [HELP_COMMAND, rest @ ..] => next_words(registry, rest),
        [COMPLETIONS_COMMAND] => Shell::ALL.iter().map(|shell| shell.name().to_string()).collect(),
        [] => {
            let mut words = next_words(registry, &[]);
            words.push(HELP_COMMAND.into());
            words.push(COMPLETIONS_COMMAND.into());
            words
        }
        path => next_words(registry, path),
    };
    options.sort();
    options.dedup();
    keep_prefixed(options, current)
}

fn next_words(registry: &Registry, prefix: &[&str]) -> Vec<String> {
    registry.under_cli_prefix(prefix).map(|spec| spec.cli[prefix.len()].to_string()).collect()
}

fn complete_arguments(spec: &CommandSpec, rest: &[&str], current: &str) -> Vec<String> {
    if let Some(body) = current.strip_prefix("--")
        && let Some((name, partial)) = body.split_once('=')
    {
        return match lookup(spec, name) {
            Some((field, false)) => {
                keep_prefixed(values_for(field), partial).into_iter().map(|value| format!("--{name}={value}")).collect()
            }
            _ => Vec::new(),
        };
    }
    if let Some(last) = rest.last()
        && takes_value(spec, last)
    {
        return match lookup(spec, last.trim_start_matches('-')) {
            Some((field, false)) => keep_prefixed(values_for(field), current),
            _ => Vec::new(),
        };
    }
    if current.starts_with('-') {
        return keep_prefixed(unused_flags(spec, rest), current);
    }
    match next_positional(spec, rest) {
        Some(field) => keep_prefixed(values_for(field), current),
        None if current.is_empty() => unused_flags(spec, rest),
        None => Vec::new(),
    }
}

fn values_for(field: &Field) -> Vec<String> {
    match field.shape.item_shape() {
        Shape::Enum(values) => values.iter().map(|value| value.to_string()).collect(),
        Shape::Bool => vec!["true".into(), "false".into()],
        _ => Vec::new(),
    }
}

fn unused_flags(spec: &CommandSpec, rest: &[&str]) -> Vec<String> {
    let used: Vec<&str> =
        rest.iter().filter_map(|word| word.strip_prefix("--")).map(|body| body.split_once('=').map_or(body, |(name, _)| name)).collect();
    flag_names(spec)
        .into_iter()
        .filter(|name| {
            let repeatable = matches!(lookup(spec, name), Some((field, _)) if field.shape.is_array());
            repeatable || !used.iter().any(|seen| same_field(spec, seen, name))
        })
        .map(|name| format!("--{name}"))
        .collect()
}

fn same_field(spec: &CommandSpec, left: &str, right: &str) -> bool {
    match (lookup(spec, left), lookup(spec, right)) {
        (Some((a, _)), Some((b, _))) => a.name == b.name,
        _ => left == right,
    }
}

fn next_positional<'a>(spec: &'a CommandSpec, rest: &[&str]) -> Option<&'a Field> {
    let mut count = 0;
    let mut index = 0;
    let mut flags_done = false;
    while index < rest.len() {
        let word = rest[index];
        index += 1;
        if !flags_done && word == "--" {
            flags_done = true;
        } else if !flags_done && is_flag(word) {
            if takes_value(spec, word) {
                index += 1;
            }
        } else {
            count += 1;
        }
    }
    let fields: Vec<&Field> = spec.positionals.iter().filter_map(|name| spec.param(name)).collect();
    match fields.get(count) {
        Some(field) => Some(field),
        None => fields.last().copied().filter(|field| field.shape.is_array()),
    }
}

fn keep_prefixed(options: Vec<String>, current: &str) -> Vec<String> {
    options.into_iter().filter(|option| option.starts_with(current)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample;

    fn options(prior: &[&str], current: &str) -> Vec<String> {
        complete(&sample(), prior, current)
    }

    #[test]
    fn first_words_include_groups_and_builtins() {
        let words = options(&[], "");
        for expected in ["tab", "page", "space", "history", "backup", "settings", "help", "completions"] {
            assert!(words.contains(&expected.to_string()), "{expected}");
        }
        assert_eq!(options(&[], "pa"), vec!["page"]);
    }

    #[test]
    fn subcommands_follow_the_typed_path() {
        assert_eq!(options(&["tab"], "c"), vec!["close"]);
        assert_eq!(options(&["tab"], ""), vec!["close", "focus", "list", "open", "screenshot"]);
        assert_eq!(options(&["help", "space"], ""), vec!["list", "switch"]);
        assert!(options(&["nothing"], "").is_empty());
    }

    #[test]
    fn shells_after_the_completions_builtin() {
        assert_eq!(options(&["completions"], "p"), vec!["powershell"]);
    }

    #[test]
    fn flags_of_the_matched_command() {
        let flags = options(&["tab", "screenshot", "t_1"], "--f");
        assert_eq!(flags, vec!["--format", "--full-page"]);
        let flags = options(&["tab", "screenshot", "t_1", "--format", "png"], "--");
        assert!(!flags.contains(&"--format".to_string()));
        assert!(flags.contains(&"--no-full-page".to_string()));
        assert!(flags.contains(&"--json-args".to_string()));
        assert!(flags.contains(&"--help".to_string()));
    }

    #[test]
    fn repeatable_flags_stay_offered() {
        let flags = options(&["backup", "run", "--include", "settings"], "--in");
        assert_eq!(flags, vec!["--include"]);
    }

    #[test]
    fn negated_flags_count_as_used() {
        let flags = options(&["tab", "screenshot", "t_1", "--no-full-page"], "--");
        assert!(!flags.contains(&"--full-page".to_string()));
    }

    #[test]
    fn enum_values_after_a_flag_or_inline() {
        assert_eq!(options(&["tab", "screenshot", "t_1", "--format"], "j"), vec!["jpeg"]);
        assert_eq!(options(&["tab", "screenshot", "t_1"], "--format=p"), vec!["--format=png"]);
        assert!(options(&["tab", "screenshot", "t_1", "--quality"], "").is_empty());
        assert_eq!(options(&["backup", "run", "--include"], "c"), vec!["cookies"]);
    }

    #[test]
    fn positional_slots_and_trailing_flags() {
        assert!(options(&["tab", "open"], "").is_empty());
        let flags = options(&["tab", "open", "https://a.test"], "");
        assert!(flags.contains(&"--background".to_string()));
        assert!(options(&["tab", "open", "https://a.test"], "x").is_empty());
    }

    #[test]
    fn scripts_call_back_into_the_program() {
        for shell in Shell::ALL {
            let text = script(shell, "orbweave");
            assert!(text.contains("orbweave __complete"), "{shell:?}");
            assert!(text.contains("--cur="), "{shell:?}");
            assert!(!text.contains("PROGRAM"), "{shell:?}");
            assert!(!text.contains("FUNCTION"), "{shell:?}");
        }
        assert!(script(Shell::Bash, "orbweave").contains("complete -o default -F _orbweave orbweave"));
        assert!(script(Shell::Zsh, "orbweave").starts_with("#compdef orbweave\n"));
        assert!(script(Shell::Zsh, "orbweave").contains("candidates=(${(f)\"$(orbweave __complete "));
        assert!(script(Shell::Fish, "orbweave").starts_with("complete -c orbweave -f"));
        assert!(script(Shell::PowerShell, "orbweave").contains("-CommandName orbweave"));
        assert!(script(Shell::Bash, "orb-weave").contains("_orb_weave()"));
    }

    #[test]
    fn shell_names_round_trip() {
        for shell in Shell::ALL {
            assert_eq!(Shell::parse(shell.name()), Some(shell));
        }
        assert_eq!(Shell::parse("pwsh"), Some(Shell::PowerShell));
        assert_eq!(Shell::parse("tcsh"), None);
    }
}
