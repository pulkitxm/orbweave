use serde_json::Value;

use crate::command::CommandSpec;
use crate::registry::Registry;
use crate::shape::Field;
use crate::text::{flag_name, sentence, wrap};

use super::JSON_ARGS_FLAG;
use super::complete::COMPLETIONS_COMMAND;

pub const WIDTH: usize = 100;

pub fn root(registry: &Registry) -> String {
    let program = registry.program();
    let mut out = format!("Usage: {program} <command> [arguments] [flags]\n");
    let width = path_width(registry.cli_commands());
    for section in registry.sections() {
        let commands: Vec<&CommandSpec> =
            section.commands.iter().copied().filter(|spec| spec.surfaces.cli && !spec.cli.is_empty()).collect();
        if commands.is_empty() {
            continue;
        }
        out.push('\n');
        out.push_str(&heading(section.title, section.summary));
        out.push_str(&command_table(&commands, width));
    }
    out.push('\n');
    out.push_str(&format!("Run '{program} <command> --help' for the arguments of a command.\n"));
    out.push_str(&format!("Run '{program} {COMPLETIONS_COMMAND} <bash|zsh|fish|powershell>' to set up shell completion.\n"));
    out
}

pub fn group(registry: &Registry, name: &str) -> Option<String> {
    let group = registry.group(name)?;
    let commands: Vec<&CommandSpec> = registry.in_group(name).filter(|spec| spec.surfaces.cli && !spec.cli.is_empty()).collect();
    if commands.is_empty() {
        return None;
    }
    let program = registry.program();
    let shared = shared_path(&commands);
    let mut out = heading(group.title, group.summary);
    out.push('\n');
    out.push_str(&format!("Usage: {program} {shared}<command> [arguments] [flags]\n\nCommands:\n"));
    out.push_str(&command_table(&commands, path_width(commands.iter().copied())));
    out.push_str(&format!("\nRun '{program} {shared}<command> --help' for the arguments of a command.\n"));
    Some(out)
}

pub fn prefix<S: AsRef<str>>(registry: &Registry, words: &[S]) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    let commands: Vec<&CommandSpec> = registry.under_cli_prefix(words).collect();
    if commands.is_empty() {
        return None;
    }
    let program = registry.program();
    let path: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
    let path = path.join(" ");
    let mut out = format!("Usage: {program} {path} <command> [arguments] [flags]\n\nCommands:\n");
    out.push_str(&command_table(&commands, path_width(commands.iter().copied())));
    out.push_str(&format!("\nRun '{program} {path} <command> --help' for the arguments of a command.\n"));
    Some(out)
}

pub fn usage(registry: &Registry, spec: &CommandSpec) -> String {
    let mut parts = vec![registry.program().to_string(), spec.cli_path()];
    for name in spec.positionals {
        let Some(field) = spec.param(name) else {
            continue;
        };
        let label = flag_name(field.name);
        let repeat = if field.shape.is_array() { "..." } else { "" };
        if field.required {
            parts.push(format!("<{label}>{repeat}"));
        } else {
            parts.push(format!("[{label}{repeat}]"));
        }
    }
    if spec.params.iter().any(|field| !spec.is_positional(field.name)) {
        parts.push("[flags]".into());
    }
    parts.join(" ")
}

pub fn command(registry: &Registry, spec: &CommandSpec) -> String {
    let mut out = String::new();
    out.push_str(spec.title);
    out.push_str("\n\nUsage: ");
    out.push_str(&usage(registry, spec));
    out.push_str("\n\n");
    for line in wrap(&spec.description(), 0, WIDTH) {
        out.push_str(&line);
        out.push('\n');
    }
    let positionals: Vec<&Field> = spec.positionals.iter().filter_map(|name| spec.param(name)).collect();
    if !positionals.is_empty() {
        out.push_str("\nArguments:\n");
        for field in positionals {
            let label = format!("<{}>", flag_name(field.name));
            push_entry(&mut out, &label, &describe_field(field));
        }
    }
    out.push_str("\nFlags:\n");
    for field in spec.params.iter().filter(|field| !spec.is_positional(field.name)) {
        push_entry(&mut out, &flag_label(field), &describe_field(field));
    }
    push_entry(&mut out, &format!("--{JSON_ARGS_FLAG} <json>"), "Pass arguments as one JSON object, as an MCP client would");
    push_entry(&mut out, "-h, --help", "Show this help");
    if !spec.examples.is_empty() {
        out.push_str("\nExamples:\n");
        for example in spec.examples {
            for line in wrap(example.summary, 2, WIDTH) {
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("    {} {}\n", registry.program(), example.cli));
        }
    }
    let mut facts = vec![format!("Permission: {}", spec.permission.as_str())];
    if spec.surfaces.mcp {
        facts.push(format!("MCP tool: {}", spec.tool_name()));
    }
    if let Some(shortcut) = spec.shortcut {
        facts.push(format!("Shortcut: {shortcut}"));
    }
    out.push('\n');
    out.push_str(&facts.join("  |  "));
    out.push('\n');
    out
}

fn heading(title: &str, summary: &str) -> String {
    let text = if summary.is_empty() { format!("{title}:") } else { format!("{title}: {summary}") };
    wrap(&text, 0, WIDTH).iter().map(|line| format!("{line}\n")).collect()
}

fn path_width<'a>(commands: impl Iterator<Item = &'a CommandSpec>) -> usize {
    commands.map(|spec| spec.cli_path().chars().count()).max().unwrap_or(0)
}

fn shared_path(commands: &[&CommandSpec]) -> String {
    let Some((first, rest)) = commands.split_first() else {
        return String::new();
    };
    let mut length = first.cli.len().saturating_sub(1);
    for spec in rest {
        length = length.min(first.cli.iter().zip(spec.cli).take_while(|(a, b)| a == b).count());
        length = length.min(spec.cli.len().saturating_sub(1));
    }
    first.cli[..length].iter().map(|word| format!("{word} ")).collect()
}

fn command_table(commands: &[&CommandSpec], width: usize) -> String {
    let mut out = String::new();
    for spec in commands {
        let indent = 2 + width + 2;
        let mut lines = wrap(&sentence(spec.summary), indent, WIDTH).into_iter();
        let first = lines.next().unwrap_or_default();
        out.push_str(&format!("  {:<width$}  {}\n", spec.cli_path(), first.trim_start()));
        for line in lines {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

fn flag_label(field: &Field) -> String {
    let name = flag_name(field.name);
    if field.shape.is_bool() {
        return format!("--[no-]{name}");
    }
    format!("--{name} <{}>", field.shape.value_label())
}

fn describe_field(field: &Field) -> String {
    let mut notes = Vec::new();
    if field.required {
        notes.push("required".to_string());
    }
    if let Some(default) = &field.default {
        notes.push(format!("default: {}", show_value(default)));
    }
    if let Some(constraint) = field.shape.constraint() {
        notes.push(constraint);
    }
    if field.shape.is_array() {
        notes.push("repeatable".into());
    }
    if notes.is_empty() { field.description.to_string() } else { format!("{} [{}]", field.description, notes.join(", ")) }
}

fn show_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn push_entry(out: &mut String, label: &str, description: &str) {
    out.push_str("  ");
    out.push_str(label);
    out.push('\n');
    for line in wrap(description, 6, WIDTH) {
        out.push_str(&line);
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample;

    #[test]
    fn root_lists_every_group_and_cli_command() {
        let registry = sample();
        let text = root(&registry);
        assert!(text.starts_with("Usage: orbweave <command> [arguments] [flags]\n"));
        for group in registry.groups() {
            assert!(text.contains(&format!("{}: {}", group.title, group.summary)), "{}", group.name);
        }
        for spec in registry.cli_commands() {
            assert!(text.contains(&spec.cli_path()), "{}", spec.id);
        }
        assert!(text.contains("orbweave completions <bash|zsh|fish|powershell>"));
        assert!(text.contains("\n  space list      List Spaces"));
        assert!(text.contains("\n  tab screenshot  Capture a tab"));
    }

    #[test]
    fn group_help_lists_only_its_commands() {
        let registry = sample();
        let text = group(&registry, "space").unwrap();
        assert!(text.starts_with("Spaces: Switch between and inspect Spaces\n"));
        assert!(text.contains("Usage: orbweave space <command> [arguments] [flags]\n"));
        assert!(text.contains("  space list    List Spaces with their ids and names.\n"));
        assert!(text.contains("space switch"));
        assert!(!text.contains("tab open"));
        assert!(group(&registry, "nothing").is_none());
    }

    #[test]
    fn prefix_help_lists_commands_below_the_path() {
        let registry = sample();
        let text = prefix(&registry, &["page"]).unwrap();
        assert!(text.starts_with("Usage: orbweave page <command>"));
        assert!(text.contains("page snapshot"));
        assert!(!text.contains("tab open"));
        assert!(prefix(&registry, &["nothing"]).is_none());
        assert!(prefix::<&str>(&registry, &[]).is_none());
    }

    #[test]
    fn usage_marks_required_optional_and_repeated_positionals() {
        let registry = sample();
        assert_eq!(usage(&registry, registry.get("tab.open").unwrap()), "orbweave tab open <url> [flags]");
        assert_eq!(usage(&registry, registry.get("tab.close").unwrap()), "orbweave tab close <tab-ids>...");
        assert_eq!(usage(&registry, registry.get("space.list").unwrap()), "orbweave space list");
        assert_eq!(usage(&registry, registry.get("page.fill").unwrap()), "orbweave page fill <target> <text> [flags]");
    }

    #[test]
    fn command_help_renders_every_part() {
        let registry = sample();
        let text = command(&registry, registry.get("tab.screenshot").unwrap());
        let expected_start = "Screenshot tab\n\nUsage: orbweave tab screenshot <tab-id> [flags]\n\n\
Capture a tab, including hidden agent tabs, as an image. Use when you must check layout or visuals;\n\
read text with page.extract instead.\n\nArguments:\n  <tab-id>\n      Tab to capture [required]\n";
        assert!(text.starts_with(expected_start), "{text}");
        assert!(text.contains("  --format <png|jpeg>\n      Encoded image format [default: png]\n"));
        assert!(text.contains("  --quality <integer>\n      JPEG quality [1 to 100]\n"));
        assert!(text.contains("  --[no-]full-page\n      Capture the whole scrollable page [default: false]\n"));
        assert!(text.contains("  --json-args <json>\n"));
        assert!(text.contains("  -h, --help\n"));
        assert!(text.contains("Examples:\n  Capture a background tab as a small JPEG\n    orbweave tab screenshot t_1 --format jpeg"));
        assert!(text.ends_with("Permission: read  |  MCP tool: tab_screenshot  |  Shortcut: Mod+Shift+2\n"));
    }

    #[test]
    fn arrays_are_marked_repeatable_with_their_default() {
        let registry = sample();
        let text = command(&registry, registry.get("backup.run").unwrap());
        assert!(text.contains("  --include <settings|spaces|history|cookies>\n"));
        assert!(text.contains("[default: [\"settings\",\"spaces\",\"history\"], repeatable]"));
    }

    #[test]
    fn long_group_summaries_wrap() {
        let mut registry = Registry::new("orbweave");
        let summary = "Words that keep going well past the right margin of an ordinary terminal so the heading must wrap onto more lines";
        registry.add_group(crate::command::Group { name: "tab", title: "Tabs", summary }).unwrap();
        registry.add(sample().get("tab.list").unwrap().clone()).unwrap();
        let text = group(&registry, "tab").unwrap();
        assert!(text.lines().all(|line| line.chars().count() <= WIDTH), "{text}");
        assert!(text.starts_with("Tabs: Words that keep going"));
        assert!(root(&registry).lines().all(|line| line.chars().count() <= WIDTH));
    }

    #[test]
    fn help_lines_fit_the_width() {
        let registry = sample();
        let mut texts = vec![root(&registry)];
        texts.extend(registry.commands().map(|spec| command(&registry, spec)));
        for text in texts {
            for line in text.lines() {
                assert!(line.chars().count() <= WIDTH, "{line}");
            }
        }
    }
}
