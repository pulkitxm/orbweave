use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

use crate::cli::help::{WIDTH, command as command_help, group as group_help, root as root_help};
use crate::cli::{Invocation, JSON_ARGS_FLAG, RESERVED_WORDS, parse, split_words};
use crate::command::CommandSpec;
use crate::mcp::{MAX_TOOL_NAME_LEN, is_valid_tool_name};
use crate::registry::Registry;
use crate::shape::{Field, Shape};
use crate::text::flag_name;
use crate::validate::validate;

const FORBIDDEN_DASH: char = '\u{2014}';
const RESERVED_FLAGS: &[&str] = &["help", "h", JSON_ARGS_FLAG];
const MODIFIERS: &[&str] = &["Mod", "Cmd", "Ctrl", "Alt", "Shift"];
const NAMED_KEYS: &[&str] =
    &["Enter", "Escape", "Tab", "Space", "Backspace", "Delete", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub subject: String,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.subject, self.message)
    }
}

struct Report {
    problems: Vec<Problem>,
}

impl Report {
    fn add(&mut self, subject: &str, message: impl Into<String>) {
        self.problems.push(Problem { subject: subject.to_string(), message: message.into() });
    }
}

pub fn check(registry: &Registry) -> Vec<Problem> {
    let mut report = Report { problems: Vec::new() };
    for group in registry.groups() {
        for (label, text) in [("name", group.name), ("title", group.title), ("summary", group.summary)] {
            if text.trim().is_empty() {
                report.add(group.name, format!("group {label} is empty"));
            }
            if text.contains(FORBIDDEN_DASH) {
                report.add(group.name, format!("group {label} contains an em-dash"));
            }
        }
    }
    for spec in registry.commands() {
        check_text(&mut report, registry, spec);
        check_surfaces(&mut report, spec);
        check_params(&mut report, spec);
        check_positionals(&mut report, spec);
        check_output(&mut report, spec);
        check_examples(&mut report, registry, spec);
        check_help(&mut report, registry, spec);
        if let Some(shortcut) = spec.shortcut
            && let Err(message) = parse_shortcut(shortcut)
        {
            report.add(spec.id, message);
        }
    }
    check_collisions(&mut report, registry);
    check_overview_help(&mut report, registry);
    report.problems
}

fn is_word(text: &str, extra: char) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == extra || c == '_')
}

fn is_param_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase()) && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn check_text(report: &mut Report, registry: &Registry, spec: &CommandSpec) {
    let segments: Vec<&str> = spec.id.split('.').collect();
    if !segments.iter().all(|segment| is_word(segment, '-')) {
        report.add(spec.id, "id must be dotted lowercase words such as tab.open or snapshot");
    }
    for (label, text) in [("title", spec.title), ("summary", spec.summary), ("when_to_use", spec.when_to_use), ("group", spec.group)] {
        if text.trim().is_empty() {
            report.add(spec.id, format!("{label} is empty"));
        }
    }
    if !spec.group.is_empty() && registry.group(spec.group).is_none() {
        report.add(spec.id, format!("group {} is not registered", spec.group));
    }
    let mut texts = vec![spec.id, spec.title, spec.summary, spec.when_to_use, spec.group];
    texts.extend(spec.cli.iter().copied());
    texts.extend(spec.params.iter().map(|field| field.description));
    for example in spec.examples {
        texts.extend([example.summary, example.args, example.cli]);
    }
    if texts.iter().any(|text| text.contains(FORBIDDEN_DASH)) {
        report.add(spec.id, "text contains an em-dash");
    }
}

fn check_surfaces(report: &mut Report, spec: &CommandSpec) {
    if spec.cli.is_empty() {
        report.add(spec.id, "has no CLI path");
    } else if !spec.cli.iter().all(|word| is_word(word, '-')) {
        report.add(spec.id, "CLI path words must be lowercase words");
    } else if RESERVED_WORDS.contains(&spec.cli[0]) {
        report.add(spec.id, format!("CLI path {} starts with the reserved word {}", spec.cli_path(), spec.cli[0]));
    }
    if !spec.surfaces.cli {
        report.add(spec.id, "is not on the CLI surface");
    }
    if !spec.surfaces.mcp {
        report.add(spec.id, "has no MCP tool");
    }
    let name = spec.tool_name();
    if name.len() > MAX_TOOL_NAME_LEN {
        report.add(spec.id, format!("tool name {name} is longer than {MAX_TOOL_NAME_LEN} characters"));
    } else if !is_valid_tool_name(&name) {
        report.add(spec.id, format!("tool name {name} is not a lowercase identifier"));
    }
    if spec.effects.read_only && spec.effects.destructive {
        report.add(spec.id, "cannot be both read-only and destructive");
    }
}

fn check_params(report: &mut Report, spec: &CommandSpec) {
    let mut seen: Vec<String> = Vec::new();
    for field in &spec.params {
        if !is_param_name(field.name) {
            report.add(spec.id, format!("parameter {} must be camelCase or snake_case", field.name));
        }
        let flag = flag_name(field.name);
        if seen.contains(&flag) {
            report.add(spec.id, format!("parameter {} is declared twice", field.name));
        }
        seen.push(flag.clone());
        if RESERVED_FLAGS.contains(&flag.as_str()) {
            report.add(spec.id, format!("parameter {} collides with the built-in --{flag}", field.name));
        }
        check_field(report, spec.id, field);
    }
    for field in &spec.params {
        if let Some(positive) = field.name.strip_prefix("no_")
            && spec.param(positive).is_some_and(|other| other.shape.is_bool())
        {
            report.add(spec.id, format!("parameter {} collides with --no-{}", field.name, flag_name(positive)));
        }
    }
}

fn check_field(report: &mut Report, id: &str, field: &Field) {
    if field.description.trim().is_empty() {
        report.add(id, format!("parameter {} has no description", field.name));
    }
    if field.required && field.default.is_some() {
        report.add(id, format!("parameter {} is required and has a default", field.name));
    }
    if let Some(default) = &field.default
        && let Err(error) = validate(&field.shape, default.clone())
    {
        report.add(id, format!("default of {} is invalid: {error}", field.name));
    }
    for nested in nested_fields(&field.shape) {
        check_field(report, id, nested);
    }
}

fn nested_fields(shape: &Shape) -> &[Field] {
    match shape {
        Shape::Object(fields) => fields,
        Shape::Array { items, .. } | Shape::Map(items) => nested_fields(items),
        _ => &[],
    }
}

fn check_positionals(report: &mut Report, spec: &CommandSpec) {
    let mut optional_seen = false;
    for (index, name) in spec.positionals.iter().enumerate() {
        if spec.positionals[..index].contains(name) {
            report.add(spec.id, format!("positional {name} is listed twice"));
        }
        let Some(field) = spec.param(name) else {
            report.add(spec.id, format!("positional {name} is not a parameter"));
            continue;
        };
        if field.shape.is_bool() {
            report.add(spec.id, format!("positional {name} is a boolean; make it a flag"));
        }
        if field.shape.is_array() && index + 1 != spec.positionals.len() {
            report.add(spec.id, format!("positional {name} is a list and must come last"));
        }
        if field.required && optional_seen {
            report.add(spec.id, format!("required positional {name} follows an optional one"));
        }
        optional_seen |= !field.required;
    }
}

fn check_output(report: &mut Report, spec: &CommandSpec) {
    if !matches!(spec.output, Shape::Object(_)) {
        report.add(spec.id, "output must be an object so it has an MCP outputSchema");
    }
}

fn check_examples(report: &mut Report, registry: &Registry, spec: &CommandSpec) {
    if spec.examples.is_empty() {
        report.add(spec.id, "has no example");
    }
    for example in spec.examples {
        let label = example.summary;
        if label.trim().is_empty() {
            report.add(spec.id, "an example has no summary");
        }
        let expected = match serde_json::from_str::<Value>(example.args) {
            Ok(value) => match spec.validate_args(value) {
                Ok(normalized) => Some(normalized),
                Err(error) => {
                    report.add(spec.id, format!("example {label:?} has invalid arguments: {error}"));
                    None
                }
            },
            Err(error) => {
                report.add(spec.id, format!("example {label:?} arguments are not JSON: {error}"));
                None
            }
        };
        let words = match split_words(example.cli) {
            Ok(words) => words,
            Err(error) => {
                report.add(spec.id, format!("example {label:?} CLI line does not split: {error}"));
                continue;
            }
        };
        match parse(registry, &words) {
            Ok(Invocation::Run { id, args }) if id == spec.id => {
                if let Some(expected) = expected
                    && expected != args
                {
                    report.add(spec.id, format!("example {label:?} CLI line gives {args} but the arguments give {expected}"));
                }
            }
            Ok(Invocation::Run { id, .. }) => {
                report.add(spec.id, format!("example {label:?} CLI line runs {id}"));
            }
            Ok(Invocation::Print(_)) => {
                report.add(spec.id, format!("example {label:?} CLI line prints help"));
            }
            Err(error) => {
                report.add(spec.id, format!("example {label:?} CLI line fails: {}", error.message));
            }
        }
    }
}

fn check_help(report: &mut Report, registry: &Registry, spec: &CommandSpec) {
    let text = command_help(registry, spec);
    if let Some(line) = text.lines().find(|line| line.chars().count() > WIDTH) {
        report.add(spec.id, format!("help has a line wider than {WIDTH} columns: {line}"));
    }
}

fn check_overview_help(report: &mut Report, registry: &Registry) {
    let mut pages = vec![("root help".to_string(), root_help(registry))];
    for group in registry.groups() {
        if let Some(text) = group_help(registry, group.name) {
            pages.push((group.name.to_string(), text));
        }
    }
    for (subject, text) in pages {
        if let Some(line) = text.lines().find(|line| line.chars().count() > WIDTH) {
            report.add(&subject, format!("help has a line wider than {WIDTH} columns: {line}"));
        }
    }
}

fn check_collisions(report: &mut Report, registry: &Registry) {
    let mut tools: BTreeMap<String, &str> = BTreeMap::new();
    let mut paths: BTreeMap<String, &str> = BTreeMap::new();
    let mut chords: BTreeMap<String, &str> = BTreeMap::new();
    for spec in registry.commands() {
        if let Some(other) = tools.insert(spec.tool_name(), spec.id) {
            report.add(spec.id, format!("tool name {} is also used by {other}", spec.tool_name()));
        }
        if !spec.cli.is_empty()
            && let Some(other) = paths.insert(spec.cli_path(), spec.id)
        {
            report.add(spec.id, format!("CLI path {} is also used by {other}", spec.cli_path()));
        }
        if let Some(shortcut) = spec.shortcut
            && let Ok((modifiers, key)) = parse_shortcut(shortcut)
        {
            for (platform, command_key) in [("macOS", "Cmd"), ("Windows and Linux", "Ctrl")] {
                let chord = resolve_chord(&modifiers, &key, command_key);
                if let Some(other) = chords.insert(format!("{platform}:{chord}"), spec.id) {
                    report.add(spec.id, format!("shortcut {shortcut} is also used by {other} on {platform}"));
                }
            }
        }
    }
    for spec in registry.commands() {
        for other in registry.commands() {
            if other.id != spec.id
                && !spec.cli.is_empty()
                && other.cli.len() > spec.cli.len()
                && other.cli.starts_with(spec.cli)
                && !nested_action(spec, other)
            {
                report.add(spec.id, format!("CLI path {} is a prefix of {}", spec.cli_path(), other.cli_path()));
            }
        }
    }
}

fn nested_action(spec: &CommandSpec, other: &CommandSpec) -> bool {
    !spec.positionals.is_empty() && other.id.strip_prefix(spec.id).is_some_and(|rest| rest.starts_with('.'))
}

fn parse_shortcut(shortcut: &str) -> Result<(Vec<String>, String), String> {
    let parts: Vec<&str> = shortcut.split('+').collect();
    let Some((key, modifiers)) = parts.split_last() else {
        return Err(format!("shortcut {shortcut:?} is empty"));
    };
    for modifier in modifiers {
        if !MODIFIERS.contains(modifier) {
            return Err(format!("shortcut {shortcut:?} has unknown modifier {modifier:?}; use {}", MODIFIERS.join(", ")));
        }
    }
    let single = key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_graphic());
    let function = key.strip_prefix('F').and_then(|number| number.parse::<u8>().ok()).is_some_and(|number| (1..=24).contains(&number));
    if !(single || function || NAMED_KEYS.contains(key)) {
        return Err(format!("shortcut {shortcut:?} has unknown key {key:?}"));
    }
    Ok((modifiers.iter().map(|m| m.to_string()).collect(), key.to_ascii_uppercase()))
}

fn resolve_chord(modifiers: &[String], key: &str, command_key: &str) -> String {
    let mut resolved: Vec<&str> =
        modifiers.iter().map(|modifier| if modifier == "Mod" { command_key } else { modifier.as_str() }).collect();
    resolved.sort_unstable();
    resolved.dedup();
    resolved.push(key);
    resolved.join("+")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::command::{Effects, Example, Surfaces};
    use crate::sample::sample;

    fn problems_after(change: impl FnOnce(&mut CommandSpec)) -> Vec<String> {
        let mut registry = sample();
        let mut spec = registry.get("tab.screenshot").unwrap().clone();
        spec.id = "tab.capture";
        spec.cli = &["tab", "capture"];
        spec.shortcut = None;
        spec.examples = &[Example { summary: "Capture", args: r#"{"tab_id":"t_1"}"#, cli: "tab capture t_1" }];
        change(&mut spec);
        registry.add(spec).unwrap();
        check(&registry).into_iter().map(|problem| problem.to_string()).collect()
    }

    fn has(problems: &[String], needle: &str) -> bool {
        problems.iter().any(|problem| problem.contains(needle))
    }

    #[test]
    fn sample_registry_is_consistent() {
        let problems = check(&sample());
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn a_valid_extra_command_adds_no_problems() {
        assert!(problems_after(|_| {}).is_empty());
    }

    #[test]
    fn missing_text_and_examples() {
        let problems = problems_after(|spec| {
            spec.when_to_use = "";
            spec.summary = " ";
            spec.examples = &[];
        });
        assert!(has(&problems, "tab.capture: when_to_use is empty"));
        assert!(has(&problems, "tab.capture: summary is empty"));
        assert!(has(&problems, "tab.capture: has no example"));
    }

    #[test]
    fn single_word_ids_and_camel_case_parameters_are_allowed() {
        let problems = problems_after(|spec| {
            spec.id = "capture";
            spec.params.push(Field::optional("waitUntil", "x", Shape::string()));
        });
        assert!(!problems.iter().any(|p| p.contains("id must be")), "{problems:?}");
        assert!(!problems.iter().any(|p| p.contains("waitUntil")), "{problems:?}");
    }

    #[test]
    fn bad_ids_and_unregistered_groups() {
        let problems = problems_after(|spec| {
            spec.id = "Capture";
            spec.group = "media";
        });
        assert!(has(&problems, "Capture: id must be dotted lowercase words"));
        assert!(has(&problems, "group media is not registered"));
        assert!(has(&problems, "tool name Capture is not a lowercase identifier"));
    }

    #[test]
    fn missing_surfaces() {
        let problems = problems_after(|spec| {
            spec.surfaces = Surfaces { mcp: false, ..Surfaces::AGENT };
        });
        assert!(has(&problems, "tab.capture: has no MCP tool"));
        let problems = problems_after(|spec| {
            spec.cli = &[];
            spec.surfaces = Surfaces { cli: false, ..Surfaces::AGENT };
        });
        assert!(has(&problems, "tab.capture: has no CLI path"));
        assert!(has(&problems, "tab.capture: is not on the CLI surface"));
    }

    #[test]
    fn long_tool_names() {
        let problems = problems_after(|spec| {
            spec.id = "tab.capture_every_pixel_of_the_page_including_the_hidden_parts";
            spec.cli = &["tab", "capture-everything"];
        });
        assert!(has(&problems, "is longer than 48 characters"));
    }

    #[test]
    fn colliding_tool_names_paths_and_prefixes() {
        let problems = problems_after(|spec| {
            spec.id = "tab-open.x";
            spec.cli = &["tab", "open"];
        });
        assert!(!has(&problems, "tool name tab_open_x is also used"));
        assert!(has(&problems, "CLI path tab open is also used by"));
        let problems = problems_after(|spec| spec.cli = &["tab"]);
        assert!(has(&problems, "CLI path tab is a prefix of tab close"));
        let mut nested = sample();
        let mut parent = nested.get("tab.screenshot").unwrap().clone();
        parent.id = "tab.screenshot.reset";
        parent.cli = &["tab", "screenshot", "reset"];
        parent.shortcut = None;
        parent.examples = &[Example { summary: "Reset", args: r#"{"tab_id":"t_1"}"#, cli: "tab screenshot reset t_1" }];
        nested.add(parent).unwrap();
        let problems: Vec<String> = check(&nested).into_iter().map(|problem| problem.to_string()).collect();
        assert!(!has(&problems, "is a prefix of"), "{problems:#?}");
        let mut registry = sample();
        let mut spec = registry.get("tab.open").unwrap().clone();
        spec.id = "tab_open.x";
        registry.add(spec.clone()).unwrap();
        spec.id = "tab.open_x";
        spec.cli = &["tab", "open-x"];
        spec.examples = &[];
        registry.add(spec).unwrap();
        let problems: Vec<String> = check(&registry).iter().map(Problem::to_string).collect();
        assert!(has(&problems, "tool name tab_open_x is also used by"));
    }

    #[test]
    fn parameter_problems() {
        let problems = problems_after(|spec| {
            spec.params.push(Field::optional("Bad", "x", Shape::string()));
            spec.params.push(Field::optional("help", "x", Shape::string()));
            spec.params.push(Field::optional("format", "again", Shape::string()));
            spec.params.push(Field::optional("silent", "", Shape::Bool));
            spec.params.push(Field::optional("level", "Level", Shape::int_range(1, 3)).with_default(json!(9)));
            let mut both = Field::required("both", "Both", Shape::string());
            both.default = Some(json!("x"));
            spec.params.push(both);
            spec.params.push(Field::optional("no_full_page", "Clash", Shape::string()));
        });
        assert!(has(&problems, "parameter Bad must be camelCase or snake_case"));
        assert!(has(&problems, "parameter help collides with the built-in --help"));
        assert!(has(&problems, "parameter format is declared twice"));
        assert!(has(&problems, "parameter silent has no description"));
        assert!(has(&problems, "default of level is invalid: value must be at most 3, got 9"));
        assert!(has(&problems, "parameter both is required and has a default"));
        assert!(has(&problems, "parameter no_full_page collides with --no-full-page"));
    }

    #[test]
    fn nested_fields_are_checked() {
        let problems = problems_after(|spec| {
            spec.params.push(Field::optional(
                "steps",
                "Steps",
                Shape::array(Shape::object(vec![Field::required("ref", "", Shape::string())])),
            ));
        });
        assert!(has(&problems, "parameter ref has no description"));
    }

    #[test]
    fn positional_problems() {
        let problems = problems_after(|spec| {
            spec.params.push(Field::optional("pages", "Pages", Shape::array(Shape::string())));
            spec.params.push(Field::required("label", "Label", Shape::string()));
            spec.positionals = &["missing", "full_page", "pages", "tab_id", "tab_id", "label"];
        });
        assert!(has(&problems, "positional missing is not a parameter"));
        assert!(has(&problems, "positional full_page is a boolean"));
        assert!(has(&problems, "positional pages is a list and must come last"));
        assert!(has(&problems, "positional tab_id is listed twice"));
        assert!(has(&problems, "required positional tab_id follows an optional one"));
    }

    #[test]
    fn outputs_must_be_objects() {
        let problems = problems_after(|spec| spec.output = Shape::string());
        assert!(has(&problems, "output must be an object"));
    }

    #[test]
    fn contradictory_effects() {
        let problems = problems_after(|spec| {
            spec.effects = Effects { destructive: true, ..Effects::READ };
        });
        assert!(has(&problems, "cannot be both read-only and destructive"));
    }

    #[test]
    fn examples_must_agree_with_their_cli_line() {
        let problems = problems_after(|spec| {
            spec.examples = &[
                Example { summary: "Mismatch", args: r#"{"tab_id":"t_1","format":"jpeg"}"#, cli: "tab capture t_1" },
                Example { summary: "Not JSON", args: "{tab}", cli: "tab capture t_1" },
                Example { summary: "Invalid", args: r#"{"tab_id":"t_1","quality":0}"#, cli: "tab capture t_1 --quality 0" },
                Example { summary: "Other command", args: r#"{"tab_id":"t_1"}"#, cli: "tab focus t_1" },
                Example { summary: "Unbalanced", args: r#"{"tab_id":"t_1"}"#, cli: "tab capture 't_1" },
                Example { summary: "Help", args: r#"{"tab_id":"t_1"}"#, cli: "tab capture --help" },
            ];
        });
        assert!(has(&problems, "example \"Mismatch\" CLI line gives"));
        assert!(has(&problems, "example \"Not JSON\" arguments are not JSON"));
        assert!(has(&problems, "example \"Invalid\" has invalid arguments: /quality must be at least 1"));
        assert!(has(&problems, "example \"Invalid\" CLI line fails: --quality must be at least 1"));
        assert!(has(&problems, "example \"Other command\" CLI line runs tab.focus"));
        assert!(has(&problems, "example \"Unbalanced\" CLI line does not split"));
        assert!(has(&problems, "example \"Help\" CLI line prints help"));
    }

    #[test]
    fn em_dashes_are_rejected() {
        let problems = problems_after(|spec| spec.summary = "Capture \u{2014} quickly");
        assert!(has(&problems, "tab.capture: text contains an em-dash"));
    }

    #[test]
    fn wide_help_lines_are_reported() {
        let problems = problems_after(|spec| {
            spec.examples = &[Example {
                summary: "Long",
                args: r#"{"tab_id":"t_0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"}"#,
                cli: "tab capture t_0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
            }];
        });
        assert!(has(&problems, "help has a line wider than 100 columns"));
    }

    #[test]
    fn reserved_words_cannot_start_a_cli_path() {
        let paths: [&'static [&'static str]; 5] = [&["help"], &["completions"], &["mcp", "serve"], &["open"], &["version"]];
        for path in paths {
            let problems = problems_after(|spec| spec.cli = path);
            assert!(has(&problems, &format!("starts with the reserved word {}", path[0])), "{path:?}: {problems:#?}");
        }
    }

    #[test]
    fn wide_overview_lines_are_reported() {
        let mut registry = sample();
        registry.add_group(crate::command::Group { name: "media", title: "Media", summary: "a" }).unwrap();
        let mut spec = registry.get("tab.list").unwrap().clone();
        spec.id = "media.list";
        spec.group = "media";
        spec.cli = &["media", "list-every-recording-and-every-screenshot-the-agent-ever-captured-in-any-space-and-any-window"];
        spec.examples = &[];
        registry.add(spec).unwrap();
        let problems: Vec<String> = check(&registry).iter().map(Problem::to_string).collect();
        assert!(has(&problems, "root help: help has a line wider than 100 columns"), "{problems:#?}");
        assert!(has(&problems, "media: help has a line wider than 100 columns"), "{problems:#?}");
    }

    #[test]
    fn shortcut_format_and_conflicts() {
        let problems = problems_after(|spec| spec.shortcut = Some("Hyper+K"));
        assert!(has(&problems, "unknown modifier \"Hyper\""));
        let problems = problems_after(|spec| spec.shortcut = Some("Mod+Banana"));
        assert!(has(&problems, "unknown key \"Banana\""));
        let problems = problems_after(|spec| spec.shortcut = Some("Cmd+t"));
        assert!(has(&problems, "tab.open: shortcut Mod+T is also used by tab.capture on macOS"));
        assert!(!has(&problems, "on Windows and Linux"));
        let problems = problems_after(|spec| spec.shortcut = Some("Ctrl+Shift+F12"));
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn group_text_is_checked() {
        let mut registry = sample();
        registry.add_group(crate::command::Group { name: "media", title: "", summary: "Audio \u{2014} video" }).unwrap();
        let problems: Vec<String> = check(&registry).iter().map(Problem::to_string).collect();
        assert!(has(&problems, "media: group title is empty"));
        assert!(has(&problems, "media: group summary contains an em-dash"));
    }

    #[test]
    fn chords_resolve_mod_per_platform() {
        let (modifiers, key) = parse_shortcut("Shift+Mod+t").unwrap();
        assert_eq!(resolve_chord(&modifiers, &key, "Cmd"), "Cmd+Shift+T");
        assert_eq!(resolve_chord(&modifiers, &key, "Ctrl"), "Ctrl+Shift+T");
    }
}
