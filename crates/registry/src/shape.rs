use serde_json::{Map, Value, json};

pub const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Bool,
    Int { min: Option<i64>, max: Option<i64> },
    Num { min: Option<f64>, max: Option<f64> },
    Str { min_len: Option<usize>, max_len: Option<usize>, format: Option<&'static str> },
    Enum(&'static [&'static str]),
    Array { items: Box<Shape>, min_items: Option<usize>, max_items: Option<usize> },
    Object(Vec<Field>),
    Map(Box<Shape>),
    Any,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub description: &'static str,
    pub shape: Shape,
    pub required: bool,
    pub default: Option<Value>,
}

impl Shape {
    pub const fn string() -> Self {
        Shape::Str { min_len: None, max_len: None, format: None }
    }

    pub const fn text(min_len: usize, max_len: usize) -> Self {
        Shape::Str { min_len: Some(min_len), max_len: Some(max_len), format: None }
    }

    pub const fn formatted(format: &'static str) -> Self {
        Shape::Str { min_len: None, max_len: None, format: Some(format) }
    }

    pub const fn integer() -> Self {
        Shape::Int { min: None, max: None }
    }

    pub const fn int_range(min: i64, max: i64) -> Self {
        Shape::Int { min: Some(min), max: Some(max) }
    }

    pub const fn int_min(min: i64) -> Self {
        Shape::Int { min: Some(min), max: None }
    }

    pub const fn number() -> Self {
        Shape::Num { min: None, max: None }
    }

    pub const fn num_range(min: f64, max: f64) -> Self {
        Shape::Num { min: Some(min), max: Some(max) }
    }

    pub const fn one_of(values: &'static [&'static str]) -> Self {
        Shape::Enum(values)
    }

    pub fn array(items: Shape) -> Self {
        Shape::Array { items: Box::new(items), min_items: None, max_items: None }
    }

    pub fn array_len(items: Shape, min_items: usize, max_items: Option<usize>) -> Self {
        Shape::Array { items: Box::new(items), min_items: Some(min_items), max_items }
    }

    pub fn object(fields: Vec<Field>) -> Self {
        Shape::Object(fields)
    }

    pub fn map(values: Shape) -> Self {
        Shape::Map(Box::new(values))
    }

    pub fn is_bool(&self) -> bool {
        matches!(self, Shape::Bool)
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Shape::Array { .. })
    }

    pub fn item_shape(&self) -> &Shape {
        match self {
            Shape::Array { items, .. } => items,
            other => other,
        }
    }

    pub fn fields(&self) -> &[Field] {
        match self {
            Shape::Object(fields) => fields,
            _ => &[],
        }
    }

    pub fn label(&self) -> String {
        match self {
            Shape::Bool => "boolean".into(),
            Shape::Int { .. } => "integer".into(),
            Shape::Num { .. } => "number".into(),
            Shape::Str { format: Some(format), .. } => format!("string ({format})"),
            Shape::Str { .. } => "string".into(),
            Shape::Enum(values) => format!("one of {}", values.join(", ")),
            Shape::Array { items, .. } => format!("list of {}", items.label()),
            Shape::Object(_) => "object".into(),
            Shape::Map(values) => format!("map of {}", values.label()),
            Shape::Any => "any JSON".into(),
        }
    }

    pub fn value_label(&self) -> String {
        match self.item_shape() {
            Shape::Bool => "boolean".into(),
            Shape::Int { .. } => "integer".into(),
            Shape::Num { .. } => "number".into(),
            Shape::Str { .. } => "string".into(),
            Shape::Enum(values) => values.join("|"),
            Shape::Array { .. } | Shape::Object(_) | Shape::Map(_) | Shape::Any => "json".into(),
        }
    }

    pub fn constraint(&self) -> Option<String> {
        match self {
            Shape::Int { min, max } => bounds(min.map(|v| v.to_string()), max.map(|v| v.to_string()), ""),
            Shape::Num { min, max } => bounds(min.map(|v| v.to_string()), max.map(|v| v.to_string()), ""),
            Shape::Str { min_len, max_len, .. } => bounds(min_len.map(|v| v.to_string()), max_len.map(|v| v.to_string()), " characters"),
            Shape::Array { min_items, max_items, items } => {
                bounds(min_items.map(|v| v.to_string()), max_items.map(|v| v.to_string()), " items")
                    .or_else(|| items.constraint().map(|inner| format!("each {inner}")))
            }
            _ => None,
        }
    }

    pub fn to_json_schema(&self) -> Value {
        let mut schema = Map::new();
        match self {
            Shape::Bool => {
                schema.insert("type".into(), json!("boolean"));
            }
            Shape::Int { min, max } => {
                schema.insert("type".into(), json!("integer"));
                insert_some(&mut schema, "minimum", min.map(Value::from));
                insert_some(&mut schema, "maximum", max.map(Value::from));
            }
            Shape::Num { min, max } => {
                schema.insert("type".into(), json!("number"));
                insert_some(&mut schema, "minimum", min.map(Value::from));
                insert_some(&mut schema, "maximum", max.map(Value::from));
            }
            Shape::Str { min_len, max_len, format } => {
                schema.insert("type".into(), json!("string"));
                insert_some(&mut schema, "minLength", min_len.map(Value::from));
                insert_some(&mut schema, "maxLength", max_len.map(Value::from));
                insert_some(&mut schema, "format", format.map(Value::from));
            }
            Shape::Enum(values) => {
                schema.insert("type".into(), json!("string"));
                schema.insert("enum".into(), json!(values));
            }
            Shape::Array { items, min_items, max_items } => {
                schema.insert("type".into(), json!("array"));
                schema.insert("items".into(), items.to_json_schema());
                insert_some(&mut schema, "minItems", min_items.map(Value::from));
                insert_some(&mut schema, "maxItems", max_items.map(Value::from));
            }
            Shape::Object(fields) => return object_schema(fields),
            Shape::Map(values) => {
                schema.insert("type".into(), json!("object"));
                schema.insert("additionalProperties".into(), values.to_json_schema());
            }
            Shape::Any => {}
        }
        Value::Object(schema)
    }

    pub fn to_json_schema_document(&self) -> Value {
        let mut document = Map::new();
        document.insert("$schema".into(), json!(JSON_SCHEMA_DIALECT));
        if let Value::Object(schema) = self.to_json_schema() {
            document.extend(schema);
        }
        Value::Object(document)
    }
}

impl Field {
    pub fn required(name: &'static str, description: &'static str, shape: Shape) -> Self {
        Field { name, description, shape, required: true, default: None }
    }

    pub fn optional(name: &'static str, description: &'static str, shape: Shape) -> Self {
        Field { name, description, shape, required: false, default: None }
    }

    pub fn with_default(mut self, value: Value) -> Self {
        self.required = false;
        self.default = Some(value);
        self
    }

    pub fn to_json_schema(&self) -> Value {
        let mut schema = match self.shape.to_json_schema() {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        if !self.description.is_empty() {
            schema.insert("description".into(), json!(self.description));
        }
        if let Some(default) = &self.default {
            schema.insert("default".into(), default.clone());
        }
        Value::Object(schema)
    }
}

pub fn object_schema(fields: &[Field]) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for field in fields {
        properties.insert(field.name.into(), field.to_json_schema());
        if field.required {
            required.push(json!(field.name));
        }
    }
    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert("required".into(), Value::Array(required));
    }
    schema.insert("additionalProperties".into(), json!(false));
    Value::Object(schema)
}

fn insert_some(schema: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        schema.insert(key.into(), value);
    }
}

fn bounds(min: Option<String>, max: Option<String>, unit: &str) -> Option<String> {
    match (min, max) {
        (Some(min), Some(max)) => Some(format!("{min} to {max}{unit}")),
        (Some(min), None) => Some(format!("at least {min}{unit}")),
        (None, Some(max)) => Some(format!("at most {max}{unit}")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars_map_to_2020_12_keywords() {
        assert_eq!(Shape::Bool.to_json_schema(), json!({"type": "boolean"}));
        assert_eq!(Shape::int_range(1, 100).to_json_schema(), json!({"type": "integer", "minimum": 1, "maximum": 100}));
        assert_eq!(Shape::num_range(0.0, 1.5).to_json_schema(), json!({"type": "number", "minimum": 0.0, "maximum": 1.5}));
        assert_eq!(Shape::text(1, 10).to_json_schema(), json!({"type": "string", "minLength": 1, "maxLength": 10}));
        assert_eq!(Shape::formatted("uri").to_json_schema(), json!({"type": "string", "format": "uri"}));
        assert_eq!(Shape::one_of(&["png", "jpeg"]).to_json_schema(), json!({"type": "string", "enum": ["png", "jpeg"]}));
        assert_eq!(Shape::Any.to_json_schema(), json!({}));
    }

    #[test]
    fn containers_nest_their_schemas() {
        assert_eq!(
            Shape::array_len(Shape::string(), 1, Some(20)).to_json_schema(),
            json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 20})
        );
        assert_eq!(Shape::map(Shape::string()).to_json_schema(), json!({"type": "object", "additionalProperties": {"type": "string"}}));
    }

    #[test]
    fn objects_list_required_fields_and_close_extra_keys() {
        let shape = Shape::object(vec![
            Field::required("url", "Address to open", Shape::formatted("uri")),
            Field::optional("background", "Keep focus", Shape::Bool).with_default(json!(true)),
            Field::optional("space", "Space id", Shape::string()),
        ]);
        assert_eq!(
            shape.to_json_schema(),
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "format": "uri", "description": "Address to open"},
                    "background": {"type": "boolean", "description": "Keep focus", "default": true},
                    "space": {"type": "string", "description": "Space id"}
                },
                "required": ["url"],
                "additionalProperties": false
            })
        );
    }

    #[test]
    fn objects_without_required_fields_omit_the_keyword() {
        let schema = Shape::object(vec![]).to_json_schema();
        assert_eq!(schema, json!({"type": "object", "properties": {}, "additionalProperties": false}));
    }

    #[test]
    fn documents_declare_the_dialect() {
        let document = Shape::Bool.to_json_schema_document();
        assert_eq!(document["$schema"], json!(JSON_SCHEMA_DIALECT));
        assert_eq!(document["type"], json!("boolean"));
    }

    #[test]
    fn default_makes_a_field_optional() {
        let field = Field::required("limit", "Maximum", Shape::integer()).with_default(json!(5));
        assert!(!field.required);
        assert_eq!(field.default, Some(json!(5)));
    }

    #[test]
    fn labels_and_constraints_read_naturally() {
        assert_eq!(Shape::one_of(&["a", "b"]).value_label(), "a|b");
        assert_eq!(Shape::array(Shape::one_of(&["a", "b"])).value_label(), "a|b");
        assert_eq!(Shape::array(Shape::string()).label(), "list of string");
        assert_eq!(Shape::map(Shape::integer()).label(), "map of integer");
        assert_eq!(Shape::int_range(1, 3).constraint().as_deref(), Some("1 to 3"));
        assert_eq!(Shape::int_min(0).constraint().as_deref(), Some("at least 0"));
        assert_eq!(Shape::text(1, 80).constraint().as_deref(), Some("1 to 80 characters"));
        assert_eq!(Shape::array(Shape::int_range(1, 9)).constraint().as_deref(), Some("each 1 to 9"));
        assert_eq!(Shape::string().constraint(), None);
    }
}
