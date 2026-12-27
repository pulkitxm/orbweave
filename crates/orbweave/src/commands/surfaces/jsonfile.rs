use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

const MAX_DEPTH: usize = 128;

impl Parser<'_> {
    fn skip(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> Result<(), String> {
        self.skip();
        if self.bytes.get(self.at) == Some(&byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", byte as char, self.at))
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.bytes.get(self.at).copied()
    }

    fn string(&mut self) -> Result<String, String> {
        self.skip();
        let start = self.at;
        if self.bytes.get(self.at) != Some(&b'"') {
            return Err(format!("expected a string at byte {start}"));
        }
        self.at += 1;
        while self.at < self.bytes.len() {
            match self.bytes[self.at] {
                b'\\' => self.at += 2,
                b'"' => {
                    self.at += 1;
                    let raw = std::str::from_utf8(&self.bytes[start..self.at]).map_err(|error| error.to_string())?;
                    return serde_json::from_str::<String>(raw).map_err(|error| error.to_string());
                }
                _ => self.at += 1,
            }
        }
        Err("unterminated string".into())
    }

    fn value(&mut self) -> Result<Json, String> {
        if self.depth == MAX_DEPTH {
            return Err(format!("nested too deeply at byte {}", self.at));
        }
        self.depth += 1;
        let value = self.read();
        self.depth -= 1;
        value
    }

    fn read(&mut self) -> Result<Json, String> {
        match self.peek() {
            Some(b'{') => {
                self.at += 1;
                let mut fields = Vec::new();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(Json::Object(fields));
                }
                loop {
                    let key = self.string()?;
                    self.eat(b':')?;
                    fields.push((key, self.value()?));
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(Json::Object(fields));
                        }
                        _ => return Err(format!("expected ',' or '}}' at byte {}", self.at)),
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Json::List(items));
                }
                loop {
                    items.push(self.value()?);
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(Json::List(items));
                        }
                        _ => return Err(format!("expected ',' or ']' at byte {}", self.at)),
                    }
                }
            }
            Some(b'"') => self.string().map(Json::Text),
            Some(_) => {
                let start = self.at;
                while self.at < self.bytes.len()
                    && !matches!(self.bytes[self.at], b',' | b'}' | b']')
                    && !self.bytes[self.at].is_ascii_whitespace()
                {
                    self.at += 1;
                }
                let word = std::str::from_utf8(&self.bytes[start..self.at]).map_err(|error| error.to_string())?;
                match word {
                    "null" => Ok(Json::Null),
                    "true" => Ok(Json::Bool(true)),
                    "false" => Ok(Json::Bool(false)),
                    number if serde_json::from_str::<serde_json::Number>(number).is_ok() => Ok(Json::Number(number.to_owned())),
                    other => Err(format!("unexpected {other:?} at byte {start}")),
                }
            }
            None => Err("unexpected end of input".into()),
        }
    }
}

pub fn parse(text: &str) -> Result<Json, String> {
    let mut parser = Parser { bytes: text.as_bytes(), at: 0, depth: 0 };
    let value = parser.value()?;
    parser.skip();
    if parser.at != parser.bytes.len() {
        return Err(format!("trailing text at byte {}", parser.at));
    }
    Ok(value)
}

impl Json {
    pub fn from_value(value: &Value) -> Json {
        match value {
            Value::Null => Json::Null,
            Value::Bool(flag) => Json::Bool(*flag),
            Value::Number(number) => Json::Number(number.to_string()),
            Value::String(text) => Json::Text(text.clone()),
            Value::Array(items) => Json::List(items.iter().map(Json::from_value).collect()),
            Value::Object(map) => Json::Object(map.iter().map(|(key, inner)| (key.clone(), Json::from_value(inner))).collect()),
        }
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn object_mut(&mut self, key: &str) -> Option<&mut Json> {
        let Json::Object(fields) = self else {
            return None;
        };
        if !fields.iter().any(|(name, _)| name == key) {
            fields.push((key.to_owned(), Json::Object(Vec::new())));
        }
        fields.iter_mut().find(|(name, _)| name == key).map(|(_, value)| value).filter(|value| matches!(value, Json::Object(_)))
    }

    pub fn insert(&mut self, key: &str, value: Json) -> bool {
        let Json::Object(fields) = self else {
            return false;
        };
        match fields.iter_mut().find(|(name, _)| name == key) {
            Some((_, existing)) => *existing = value,
            None => fields.push((key.to_owned(), value)),
        }
        true
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let Json::Object(fields) = self else {
            return false;
        };
        let before = fields.len();
        fields.retain(|(name, _)| name != key);
        before != fields.len()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = |depth: usize| "  ".repeat(depth);
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Json::Number(number) => out.push_str(number),
            Json::Text(text) => out.push_str(&Value::String(text.clone()).to_string()),
            Json::List(items) if items.is_empty() => out.push_str("[]"),
            Json::Object(fields) if fields.is_empty() => out.push_str("{}"),
            Json::List(items) => {
                out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    item.write(out, depth + 1);
                    out.push_str(if index + 1 < items.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push(']');
            }
            Json::Object(fields) => {
                out.push_str("{\n");
                for (index, (key, value)) in fields.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    out.push_str(&Value::String(key.clone()).to_string());
                    out.push_str(": ");
                    value.write(out, depth + 1);
                    out.push_str(if index + 1 < fields.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push('}');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parsing_keeps_key_order_and_round_trips() {
        let text = r#"{ "zeta": 1, "alpha": [true, null, "a\"b"], "mid": { "x": -1.5e3 } }"#;
        let parsed = parse(text).unwrap();
        let rendered = parsed.render();
        assert!(rendered.find("zeta").unwrap() < rendered.find("alpha").unwrap());
        let reparsed: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(reparsed, json!({ "zeta": 1, "alpha": [true, null, "a\"b"], "mid": { "x": -1.5e3 } }));
    }

    #[test]
    fn nested_objects_are_created_and_entries_replaced() {
        let mut doc = parse(r#"{"theme":"dark"}"#).unwrap();
        let servers = doc.object_mut("mcpServers").unwrap();
        servers.insert("orbweave", Json::from_value(&json!({ "command": "orbweave", "args": ["mcp"] })));
        assert_eq!(
            doc.get("mcpServers").and_then(|s| s.get("orbweave")).and_then(|o| o.get("command")),
            Some(&Json::Text("orbweave".into()))
        );
        assert!(doc.object_mut("mcpServers").unwrap().remove("orbweave"));
        assert!(doc.render().starts_with("{\n  \"theme\": \"dark\""));
    }

    #[test]
    fn comments_and_garbage_are_rejected() {
        assert!(parse("{ // comment\n }").is_err());
        assert!(parse(r#"{"a": 1} extra"#).is_err());
        assert!(parse(r#"{"a": }"#).is_err());
        assert!(parse(r#"{"a": "#).is_err());
    }
}
