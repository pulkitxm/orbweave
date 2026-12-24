use serde_json::{Map, Value, json};

use crate::command::CommandSpec;
use crate::registry::Registry;
use crate::shape::Shape;

pub const MAX_TOOL_NAME_LEN: usize = 48;

pub fn tool_name(id: &str) -> String {
    id.replace(['.', '-'], "_")
}

pub fn is_valid_tool_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= MAX_TOOL_NAME_LEN && first.is_ascii_lowercase() && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub fn annotations(spec: &CommandSpec) -> Value {
    json!({
        "title": spec.title,
        "readOnlyHint": spec.effects.read_only,
        "destructiveHint": spec.effects.destructive,
        "idempotentHint": spec.effects.idempotent,
        "openWorldHint": spec.effects.open_world,
    })
}

pub fn tool(spec: &CommandSpec) -> Value {
    let mut definition = Map::new();
    definition.insert("name".into(), json!(spec.tool_name()));
    definition.insert("title".into(), json!(spec.title));
    definition.insert("description".into(), json!(spec.description()));
    definition.insert("inputSchema".into(), spec.input_schema());
    if matches!(spec.output, Shape::Object(_)) {
        definition.insert("outputSchema".into(), spec.output_schema());
    }
    definition.insert("annotations".into(), annotations(spec));
    Value::Object(definition)
}

pub fn tools(registry: &Registry) -> Vec<Value> {
    registry.commands().filter(|spec| spec.surfaces.mcp).map(tool).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample;

    #[test]
    fn names_replace_dots_and_dashes() {
        assert_eq!(tool_name("tab.open"), "tab_open");
        assert_eq!(tool_name("page.dismiss-overlays"), "page_dismiss_overlays");
    }

    #[test]
    fn valid_names_are_short_lowercase_identifiers() {
        assert!(is_valid_tool_name("tab_open"));
        assert!(is_valid_tool_name(&"a".repeat(MAX_TOOL_NAME_LEN)));
        assert!(!is_valid_tool_name(&"a".repeat(MAX_TOOL_NAME_LEN + 1)));
        assert!(!is_valid_tool_name(""));
        assert!(!is_valid_tool_name("1tab"));
        assert!(!is_valid_tool_name("Tab_open"));
        assert!(!is_valid_tool_name("tab.open"));
    }

    #[test]
    fn tool_definition_has_every_part() {
        let registry = sample();
        let definition = tool(registry.get("tab.screenshot").unwrap());
        assert_eq!(definition["name"], json!("tab_screenshot"));
        assert_eq!(definition["title"], json!("Screenshot tab"));
        assert_eq!(
            definition["description"],
            json!(
                "Capture a tab, including hidden agent tabs, as an image. Use when you must check layout or visuals; read text with page.extract instead."
            )
        );
        assert_eq!(definition["inputSchema"]["type"], json!("object"));
        assert_eq!(definition["inputSchema"]["required"], json!(["tab_id"]));
        assert_eq!(
            definition["inputSchema"]["properties"]["quality"],
            json!({"type": "integer", "minimum": 1, "maximum": 100, "description": "JPEG quality"})
        );
        assert_eq!(definition["inputSchema"]["additionalProperties"], json!(false));
        assert_eq!(definition["outputSchema"]["required"], json!(["tab_id", "width", "height", "mime_type"]));
        assert_eq!(
            definition["annotations"],
            json!({
                "title": "Screenshot tab",
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })
        );
    }

    #[test]
    fn destructive_and_open_world_hints_follow_effects() {
        let registry = sample();
        let close = annotations(registry.get("tab.close").unwrap());
        assert_eq!(close["destructiveHint"], json!(true));
        assert_eq!(close["readOnlyHint"], json!(false));
        let open = annotations(registry.get("tab.open").unwrap());
        assert_eq!(open["openWorldHint"], json!(true));
    }

    #[test]
    fn non_object_outputs_have_no_output_schema() {
        let registry = sample();
        let mut spec = registry.get("space.list").unwrap().clone();
        spec.output = Shape::string();
        assert!(tool(&spec).get("outputSchema").is_none());
    }

    #[test]
    fn tools_cover_mcp_commands_in_id_order() {
        let registry = sample();
        let names: Vec<String> = tools(&registry).iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect();
        let expected: Vec<String> = registry.commands().filter(|spec| spec.surfaces.mcp).map(CommandSpec::tool_name).collect();
        assert_eq!(names, expected);
        assert_eq!(names.len(), registry.len());
    }

    #[test]
    fn empty_params_still_produce_an_object_schema() {
        let registry = sample();
        let definition = tool(registry.get("space.list").unwrap());
        assert_eq!(definition["inputSchema"], json!({"type": "object", "properties": {}, "additionalProperties": false}));
    }
}
