use serde_json::Value;

use crate::shape::{Field, Shape, object_schema};
use crate::text::sentence;
use crate::validate::{ValidationError, validate_fields};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Read,
    Interact,
    Navigate,
    Manage,
    Sensitive,
    Admin,
}

impl Permission {
    pub const ALL: [Permission; 6] =
        [Permission::Read, Permission::Interact, Permission::Navigate, Permission::Manage, Permission::Sensitive, Permission::Admin];

    pub const fn as_str(self) -> &'static str {
        match self {
            Permission::Read => "read",
            Permission::Interact => "interact",
            Permission::Navigate => "navigate",
            Permission::Manage => "manage",
            Permission::Sensitive => "sensitive",
            Permission::Admin => "admin",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|permission| permission.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effects {
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub open_world: bool,
}

impl Effects {
    pub const READ: Effects = Effects { read_only: true, destructive: false, idempotent: true, open_world: false };

    pub const WRITE: Effects = Effects { read_only: false, destructive: false, idempotent: false, open_world: false };

    pub fn labels(self) -> Vec<&'static str> {
        let mut labels = Vec::new();
        if self.read_only {
            labels.push("read-only");
        }
        if self.destructive {
            labels.push("destructive");
        }
        if self.idempotent {
            labels.push("idempotent");
        }
        if self.open_world {
            labels.push("open world");
        }
        labels
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Surfaces {
    pub menu: bool,
    pub palette: bool,
    pub cli: bool,
    pub mcp: bool,
    pub http: bool,
}

impl Surfaces {
    pub const ALL: Surfaces = Surfaces { menu: true, palette: true, cli: true, mcp: true, http: true };

    pub const AGENT: Surfaces = Surfaces { menu: false, palette: false, cli: true, mcp: true, http: true };

    pub const PALETTE_AND_AGENT: Surfaces = Surfaces { menu: false, palette: true, cli: true, mcp: true, http: true };

    pub const fn human(self) -> bool {
        self.menu || self.palette
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Example {
    pub summary: &'static str,
    pub args: &'static str,
    pub cli: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub name: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub when_to_use: &'static str,
    pub group: &'static str,
    pub cli: &'static [&'static str],
    pub positionals: &'static [&'static str],
    pub params: Vec<Field>,
    pub output: Shape,
    pub permission: Permission,
    pub effects: Effects,
    pub surfaces: Surfaces,
    pub shortcut: Option<&'static str>,
    pub examples: &'static [Example],
}

impl CommandSpec {
    pub fn tool_name(&self) -> String {
        crate::mcp::tool_name(self.id)
    }

    pub fn param(&self, name: &str) -> Option<&Field> {
        self.params.iter().find(|field| field.name == name)
    }

    pub fn is_positional(&self, name: &str) -> bool {
        self.positionals.contains(&name)
    }

    pub fn description(&self) -> String {
        [sentence(self.summary), sentence(self.when_to_use)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
    }

    pub fn input_schema(&self) -> Value {
        object_schema(&self.params)
    }

    pub fn output_schema(&self) -> Value {
        self.output.to_json_schema()
    }

    pub fn validate_args(&self, args: Value) -> Result<Value, ValidationError> {
        validate_fields(&self.params, args)
    }

    pub fn cli_path(&self) -> String {
        self.cli.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spec() -> CommandSpec {
        CommandSpec {
            id: "tab.open",
            title: "Open tab",
            summary: "Open a URL in a new tab",
            when_to_use: "Use when you need a page loaded.",
            group: "tab",
            cli: &["tab", "open"],
            positionals: &["url"],
            params: vec![
                Field::required("url", "Address", Shape::formatted("uri")),
                Field::optional("background", "Stay hidden", Shape::Bool).with_default(json!(true)),
            ],
            output: Shape::object(vec![Field::required("tab_id", "New tab", Shape::string())]),
            permission: Permission::Interact,
            effects: Effects::WRITE,
            surfaces: Surfaces::ALL,
            shortcut: Some("Mod+T"),
            examples: &[],
        }
    }

    #[test]
    fn permissions_are_ordered_and_named() {
        assert!(Permission::Read < Permission::Interact);
        assert!(Permission::Sensitive < Permission::Admin);
        for permission in Permission::ALL {
            assert_eq!(Permission::parse(permission.as_str()), Some(permission));
        }
        assert_eq!(Permission::parse("root"), None);
    }

    #[test]
    fn description_joins_summary_and_guidance_as_sentences() {
        assert_eq!(spec().description(), "Open a URL in a new tab. Use when you need a page loaded.");
    }

    #[test]
    fn spec_exposes_schemas_and_validation() {
        let spec = spec();
        assert_eq!(spec.tool_name(), "tab_open");
        assert_eq!(spec.cli_path(), "tab open");
        assert_eq!(spec.input_schema()["required"], json!(["url"]));
        assert_eq!(spec.output_schema()["required"], json!(["tab_id"]));
        assert_eq!(spec.validate_args(json!({"url": "https://a.test"})).unwrap(), json!({"url": "https://a.test", "background": true}));
        assert!(spec.is_positional("url"));
        assert!(spec.param("background").is_some());
        assert!(spec.param("missing").is_none());
    }

    #[test]
    fn effect_labels_list_the_set_hints() {
        assert_eq!(Effects::READ.labels(), vec!["read-only", "idempotent"]);
        assert!(Effects::WRITE.labels().is_empty());
    }

    #[test]
    fn human_surfaces_are_menu_or_palette() {
        assert!(Surfaces::ALL.human());
        assert!(!Surfaces::AGENT.human());
        assert!(Surfaces::PALETTE_AND_AGENT.human());
    }
}
