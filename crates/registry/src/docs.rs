use serde_json::Value;

use crate::cli::help::usage;
use crate::command::CommandSpec;
use crate::registry::{Registry, Section};
use crate::shape::{Field, Shape};
use crate::text::sentence;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillDoc<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub overview: &'a str,
    pub tips: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frontmatter<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub license: &'a str,
    pub compatibility: &'a str,
    pub version: &'a str,
}

pub fn frontmatter(meta: &Frontmatter<'_>) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("name: {}\n", meta.name));
    out.push_str(&format!("description: {}\n", yaml_string(meta.description)));
    if !meta.license.is_empty() {
        out.push_str(&format!("license: {}\n", meta.license));
    }
    if !meta.compatibility.is_empty() {
        out.push_str(&format!("compatibility: {}\n", yaml_string(meta.compatibility)));
    }
    if !meta.version.is_empty() {
        out.push_str(&format!("metadata:\n  version: {}\n", yaml_string(meta.version)));
    }
    out.push_str("---\n");
    out
}

pub fn decision_guide(registry: &Registry, level: &str) -> String {
    let mut out = String::new();
    for section in agent_sections(registry) {
        out.push_str(&format!("{level} {}\n\n", section.title));
        for spec in &section.commands {
            out.push_str(&format!("- {}: `{}` or `{}`\n", clause(spec.when_to_use), handle(spec), usage(registry, spec)));
        }
        out.push('\n');
    }
    out
}

pub fn skill(registry: &Registry, doc: &SkillDoc<'_>) -> String {
    let mut out = frontmatter(&Frontmatter { name: doc.name, description: doc.description, ..Frontmatter::default() });
    out.push('\n');
    out.push_str(&format!("# {}\n\n", doc.name));
    if !doc.overview.trim().is_empty() {
        out.push_str(doc.overview.trim());
        out.push_str("\n\n");
    }
    out.push_str("## Decision guide\n\n");
    out.push_str(&decision_guide(registry, "###"));
    if !doc.tips.trim().is_empty() {
        out.push_str("## Fast and token-efficient use\n\n");
        out.push_str(doc.tips.trim());
        out.push_str("\n\n");
    }
    out.push_str("## Tool reference\n\n");
    out.push_str(&reference_body(registry, "###"));
    out.trim_end().to_string() + "\n"
}

pub fn reference(registry: &Registry) -> String {
    let mut out = format!("# {} command reference\n\n", registry.program());
    out.push_str(&reference_body(registry, "##"));
    out.trim_end().to_string() + "\n"
}

fn agent_sections(registry: &Registry) -> Vec<Section<'_>> {
    let mut sections = registry.sections();
    for section in &mut sections {
        section.commands.retain(|spec| spec.surfaces.mcp || spec.surfaces.cli);
    }
    sections.retain(|section| !section.commands.is_empty());
    sections
}

fn reference_body(registry: &Registry, level: &str) -> String {
    let mut out = String::new();
    for section in agent_sections(registry) {
        out.push_str(&format!("{level} {}\n\n", section.title));
        if !section.summary.is_empty() {
            out.push_str(&sentence(section.summary));
            out.push_str("\n\n");
        }
        for spec in &section.commands {
            out.push_str(&command_reference(registry, spec, level));
        }
    }
    out
}

fn command_reference(registry: &Registry, spec: &CommandSpec, level: &str) -> String {
    let mut out = format!("{level}# `{}`: {}\n\n", handle(spec), spec.title);
    out.push_str(&spec.description());
    out.push_str("\n\n");
    if spec.surfaces.cli {
        out.push_str(&format!("- CLI: `{}`\n", usage(registry, spec)));
    }
    let effects = spec.effects.labels();
    let effects = if effects.is_empty() { "changes state".to_string() } else { effects.join(", ") };
    out.push_str(&format!("- Permission: {}; effects: {effects}\n", spec.permission.as_str()));
    if let Some(shortcut) = spec.shortcut {
        out.push_str(&format!("- Shortcut: {shortcut}\n"));
    }
    out.push('\n');
    if !spec.params.is_empty() {
        out.push_str("| Parameter | Type | Required | Description |\n|---|---|---|---|\n");
        for field in &spec.params {
            out.push_str(&format!(
                "| `{}` | {} | {} | {} |\n",
                field.name,
                cell(&field.shape.label()),
                cell(&requirement(field)),
                cell(&field_description(field))
            ));
        }
        out.push('\n');
    }
    if let Some(returns) = returns(&spec.output) {
        out.push_str(&format!("Returns: {returns}.\n\n"));
    }
    if !spec.examples.is_empty() {
        out.push_str("Examples:\n\n");
        for example in spec.examples {
            out.push_str(&format!(
                "- {}: `{} {}`, arguments `{}`\n",
                clause(example.summary),
                registry.program(),
                example.cli,
                compact_json(example.args)
            ));
        }
        out.push('\n');
    }
    out
}

fn handle(spec: &CommandSpec) -> String {
    if spec.surfaces.mcp { spec.tool_name() } else { spec.id.to_string() }
}

fn requirement(field: &Field) -> String {
    match (&field.required, &field.default) {
        (true, _) => "yes".into(),
        (false, Some(default)) => format!("no, default `{}`", default),
        (false, None) => "no".into(),
    }
}

fn field_description(field: &Field) -> String {
    match field.shape.constraint() {
        Some(constraint) => format!("{} ({constraint})", field.description),
        None => field.description.to_string(),
    }
}

fn returns(shape: &Shape) -> Option<String> {
    match shape {
        Shape::Object(fields) if fields.is_empty() => None,
        Shape::Object(fields) => {
            Some(fields.iter().map(|field| format!("`{}` ({})", field.name, nested_label(&field.shape))).collect::<Vec<_>>().join(", "))
        }
        other => Some(other.label()),
    }
}

fn nested_label(shape: &Shape) -> String {
    match shape {
        Shape::Array { items, .. } => match items.as_ref() {
            Shape::Object(fields) => format!("list of {}", field_names(fields)),
            other => format!("list of {}", other.label()),
        },
        Shape::Object(fields) => format!("object with {}", field_names(fields)),
        other => other.label(),
    }
}

fn field_names(fields: &[Field]) -> String {
    let names: Vec<&str> = fields.iter().map(|field| field.name).collect();
    format!("{{{}}}", names.join(", "))
}

fn compact_json(raw: &str) -> String {
    serde_json::from_str::<Value>(raw).map(|value| value.to_string()).unwrap_or_else(|_| raw.to_string())
}

fn clause(text: &str) -> &str {
    text.trim().trim_end_matches('.')
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn yaml_string(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample;

    const DOC: SkillDoc<'static> = SkillDoc {
        name: "orbweave",
        description: "Drive the user's orbweave browser in background tabs. Use for any \"web\" task.",
        overview: "You control the user's real browser through hidden agent tabs.",
        tips: "- Read, do not look: prefer page_extract over screenshots.\n- Batch known steps.",
    };

    #[test]
    fn frontmatter_comes_first_and_escapes_quotes() {
        let text = skill(&sample(), &DOC);
        assert!(text.starts_with(
            "---\nname: orbweave\ndescription: \"Drive the user's orbweave browser in background tabs. Use for any \\\"web\\\" task.\"\n---\n\n# orbweave\n"
        ));
    }

    #[test]
    fn sections_appear_in_order() {
        let text = skill(&sample(), &DOC);
        let guide = text.find("## Decision guide").unwrap();
        let tips = text.find("## Fast and token-efficient use").unwrap();
        let reference = text.find("## Tool reference").unwrap();
        assert!(guide < tips && tips < reference);
        assert!(text.contains("prefer page_extract over screenshots"));
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"));
    }

    #[test]
    fn decision_guide_groups_commands_by_task() {
        let text = skill(&sample(), &DOC);
        let guide = &text[text.find("## Decision guide").unwrap()..text.find("## Fast").unwrap()];
        assert!(guide.contains("### Tabs\n\n"));
        assert!(guide.contains("- Use when a task needs a page that is not open yet: `tab_open` or `orbweave tab open <url> [flags]`\n"));
        assert!(guide.find("### Tabs").unwrap() < guide.find("### Pages").unwrap());
    }

    #[test]
    fn reference_documents_every_agent_command() {
        let registry = sample();
        let text = skill(&registry, &DOC);
        for spec in registry.commands() {
            assert!(text.contains(&format!("#### `{}`: {}", spec.tool_name(), spec.title)), "{}", spec.id);
        }
    }

    #[test]
    fn reference_entry_has_table_returns_and_examples() {
        let registry = sample();
        let text = reference(&registry);
        assert!(text.starts_with("# orbweave command reference\n\n## Tabs\n\nOpen, find, capture and close tabs.\n"));
        assert!(text.contains("- CLI: `orbweave tab screenshot <tab-id> [flags]`\n"));
        assert!(text.contains("- Permission: read; effects: read-only, idempotent\n"));
        assert!(text.contains("- Shortcut: Mod+Shift+2\n"));
        assert!(text.contains("| `format` | one of png, jpeg | no, default `\"png\"` | Encoded image format |\n"));
        assert!(text.contains("| `quality` | integer | no | JPEG quality (1 to 100) |\n"));
        assert!(text.contains("Returns: `tab_id` (string), `width` (integer), `height` (integer), `mime_type` (string).\n"));
        assert!(text.contains(
            "- Capture a background tab as a small JPEG: `orbweave tab screenshot t_1 --format jpeg --quality 80 --max-width=1024`, arguments `{\"format\":\"jpeg\",\"max_width\":1024,\"quality\":80,\"tab_id\":\"t_1\"}`\n"
        ));
    }

    #[test]
    fn nested_outputs_name_their_fields() {
        let text = reference(&sample());
        assert!(text.contains("Returns: `tabs` (list of {id, title, url, sleeping}).\n"));
    }

    #[test]
    fn write_commands_say_they_change_state() {
        let text = reference(&sample());
        assert!(text.contains("- Permission: interact; effects: changes state\n"));
    }

    #[test]
    fn frontmatter_carries_the_portable_fields() {
        let text = frontmatter(&Frontmatter {
            name: "orbweave",
            description: "Drive the browser",
            license: "MIT",
            compatibility: "Requires orbweave",
            version: "0.1.0",
        });
        assert_eq!(
            text,
            "---\nname: orbweave\ndescription: \"Drive the browser\"\nlicense: MIT\ncompatibility: \"Requires orbweave\"\nmetadata:\n  version: \"0.1.0\"\n---\n"
        );
    }

    #[test]
    fn empty_tips_drop_the_section() {
        let doc = SkillDoc { tips: "  ", ..DOC };
        assert!(!skill(&sample(), &doc).contains("## Fast and token-efficient use"));
    }

    #[test]
    fn table_cells_escape_pipes() {
        assert_eq!(cell("a|b\nc"), "a\\|b c");
    }
}
