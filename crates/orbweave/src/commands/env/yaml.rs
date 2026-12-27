use serde_json::{Map, Number, Value};

struct Line {
    indent: usize,
    text: String,
    number: usize,
}

fn strip_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut previous = ' ';
    for (index, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single && previous != '\\' => in_double = !in_double,
            '#' if !in_single && !in_double && (index == 0 || previous == ' ') => return &line[..index],
            _ => {}
        }
        previous = ch;
    }
    line
}

fn lines(source: &str) -> Vec<Line> {
    source
        .lines()
        .enumerate()
        .filter_map(|(number, raw)| {
            let text = strip_comment(raw).trim_end();
            if text.trim().is_empty() || text.trim() == "---" {
                return None;
            }
            let indent = text.len() - text.trim_start().len();
            Some(Line { indent, text: text.trim_start().to_owned(), number: number + 1 })
        })
        .collect()
}

fn unquote_double(text: &str) -> Result<String, String> {
    serde_json::from_str::<String>(text).map_err(|error| format!("bad quoted string {text}: {error}"))
}

pub fn scalar(raw: &str) -> Result<Value, String> {
    let text = raw.trim();
    if text.starts_with('"') {
        return unquote_double(text).map(Value::String);
    }
    if let Some(inner) = text.strip_prefix('\'').and_then(|rest| rest.strip_suffix('\'')) {
        return Ok(Value::String(inner.replace("''", "'")));
    }
    if text.starts_with('[') || text.starts_with('{') {
        return serde_json::from_str(text).map_err(|error| format!("bad inline value {text}: {error}"));
    }
    Ok(match text {
        "" | "~" | "null" => Value::Null,
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => {
            if let Ok(number) = text.parse::<i64>() {
                Value::Number(number.into())
            } else if let Some(number) = text
                .parse::<f64>()
                .ok()
                .filter(|_| text.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == 'E' || c == '+'))
                .and_then(Number::from_f64)
            {
                Value::Number(number)
            } else {
                Value::String(text.to_owned())
            }
        }
    })
}

fn split_key(text: &str) -> Option<(String, &str)> {
    if text.starts_with('"') {
        let mut escaped = false;
        for (index, ch) in text.char_indices().skip(1) {
            match ch {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    let rest = text[index + 1..].trim_start();
                    let rest = rest.strip_prefix(':')?;
                    return Some((unquote_double(&text[..=index]).ok()?, rest));
                }
                _ => escaped = false,
            }
        }
        return None;
    }
    let at = text.find(": ").or_else(|| text.strip_suffix(':').map(|_| text.len() - 1))?;
    let key = text[..at].trim();
    if key.is_empty() || key.contains(' ') && !key.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '_' || c == '-') {
        return None;
    }
    Some((key.to_owned(), &text[at + 1..]))
}

const MAX_DEPTH: usize = 64;

struct Parser {
    lines: Vec<Line>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn block(&mut self, indent: usize) -> Result<Value, String> {
        let Some(first) = self.lines.get(self.at) else {
            return Ok(Value::Null);
        };
        if first.indent < indent {
            return Ok(Value::Null);
        }
        let indent = first.indent;
        if first.text == "-" || first.text.starts_with("- ") { self.sequence(indent) } else { self.mapping(indent) }
    }

    fn deeper(&mut self, read: fn(&mut Self, usize) -> Result<Value, String>, indent: usize) -> Result<Value, String> {
        if self.depth == MAX_DEPTH {
            return Err(format!("line {}: more than {MAX_DEPTH} levels", self.lines.get(self.at).map_or(0, |line| line.number)));
        }
        self.depth += 1;
        let value = read(self, indent);
        self.depth -= 1;
        value
    }

    fn sequence(&mut self, indent: usize) -> Result<Value, String> {
        let mut items = Vec::new();
        while let Some(line) = self.lines.get(self.at) {
            if line.indent != indent || !(line.text == "-" || line.text.starts_with("- ")) {
                if line.indent > indent {
                    return Err(format!("line {}: unexpected indentation", line.number));
                }
                break;
            }
            let rest = line.text[1..].trim_start().to_owned();
            let number = line.number;
            if rest.is_empty() {
                self.at += 1;
                items.push(self.deeper(Self::block, indent + 1)?);
            } else if split_key(&rest).is_some() {
                let child_indent = indent + 2;
                self.lines[self.at] = Line { indent: child_indent, text: rest, number };
                items.push(self.deeper(Self::mapping, child_indent)?);
            } else {
                self.at += 1;
                items.push(scalar(&rest).map_err(|error| format!("line {number}: {error}"))?);
            }
        }
        Ok(Value::Array(items))
    }

    fn mapping(&mut self, indent: usize) -> Result<Value, String> {
        let mut map = Map::new();
        while let Some(line) = self.lines.get(self.at) {
            if line.indent < indent {
                break;
            }
            if line.indent > indent {
                return Err(format!("line {}: unexpected indentation", line.number));
            }
            let number = line.number;
            let Some((key, rest)) = split_key(&line.text) else {
                return Err(format!("line {number}: expected key: value"));
            };
            let rest = rest.trim().to_owned();
            self.at += 1;
            let value = if rest.is_empty() {
                match self.lines.get(self.at) {
                    Some(next) if next.indent > indent || (next.indent == indent && (next.text == "-" || next.text.starts_with("- "))) => {
                        let indent = next.indent;
                        self.deeper(Self::block, indent)?
                    }
                    _ => Value::Null,
                }
            } else if rest == "|" || rest == ">" {
                let mut parts = Vec::new();
                while let Some(next) = self.lines.get(self.at).filter(|next| next.indent > indent) {
                    parts.push(next.text.clone());
                    self.at += 1;
                }
                Value::String(if rest == "|" { parts.join("\n") } else { parts.join(" ") })
            } else {
                scalar(&rest).map_err(|error| format!("line {number}: {error}"))?
            };
            map.insert(key, value);
        }
        Ok(Value::Object(map))
    }
}

pub fn parse(source: &str) -> Result<Value, String> {
    let mut parser = Parser { lines: lines(source), at: 0, depth: 0 };
    let value = parser.block(0)?;
    if let Some(line) = parser.lines.get(parser.at) {
        return Err(format!("line {}: unexpected content", line.number));
    }
    Ok(value)
}

fn plain_safe(text: &str) -> bool {
    !text.is_empty()
        && text.trim() == text
        && !matches!(text, "true" | "false" | "null" | "~" | "-")
        && text.parse::<f64>().is_err()
        && !text.starts_with(['-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`'])
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.ends_with(':')
        && !text.contains('\n')
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) if plain_safe(text) => text.clone(),
        Value::String(text) => serde_json::to_string(text).unwrap_or_default(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn key_text(key: &str) -> String {
    if key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') && !key.is_empty() {
        key.to_owned()
    } else {
        serde_json::to_string(key).unwrap_or_default()
    }
}

fn write(value: &Value, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                match child {
                    Value::Object(inner) if !inner.is_empty() => {
                        out.push_str(&format!("{pad}{}:\n", key_text(key)));
                        write(child, indent + 2, out);
                    }
                    Value::Array(items) if !items.is_empty() => {
                        out.push_str(&format!("{pad}{}:\n", key_text(key)));
                        write(child, indent, out);
                    }
                    Value::Object(_) => out.push_str(&format!("{pad}{}: {{}}\n", key_text(key))),
                    Value::Array(_) => out.push_str(&format!("{pad}{}: []\n", key_text(key))),
                    _ => out.push_str(&format!("{pad}{}: {}\n", key_text(key), scalar_text(child))),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::Object(map) if !map.is_empty() => {
                        let mut nested = String::new();
                        write(item, indent + 2, &mut nested);
                        let trimmed = nested.trim_start_matches(' ');
                        out.push_str(&format!("{pad}- {trimmed}"));
                    }
                    Value::Array(inner) if !inner.is_empty() => {
                        out.push_str(&format!("{pad}-\n"));
                        write(item, indent + 2, out);
                    }
                    _ => out.push_str(&format!("{pad}- {}\n", scalar_text(item))),
                }
            }
        }
        other => out.push_str(&format!("{pad}{}\n", scalar_text(other))),
    }
}

pub fn to_string(value: &Value) -> String {
    let mut out = String::new();
    write(value, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn macros_round_trip() {
        let value = json!({
            "name": "expense",
            "description": "File an expense: report",
            "params": [{ "name": "email", "default": "a@b.test" }, { "name": "password", "vault": true }],
            "steps": [
                { "tool": "navigate", "url": "https://a.test/new?x=1#top" },
                { "tool": "fill", "locators": ["label:Email", "css:input[name=\"email\"]"], "value": "{{email}}" },
                { "tool": "click", "locators": ["role:button \"Save\""] },
                { "tool": "set_checked", "checked": true, "locators": [] },
            ],
        });
        let text = to_string(&value);
        assert_eq!(parse(&text).unwrap(), value, "{text}");
    }

    #[test]
    fn hand_written_yaml_parses() {
        let source = "# a macro\nname: signup\nsteps:\n  - tool: click\n    locators:\n      - text:Sign up\n  - tool: fill\n    value: 'it''s'\n    locators: [\"label:Name\"]\nnotes: |\n  line one\n  line two\n";
        let value = parse(source).unwrap();
        assert_eq!(value["steps"][0]["locators"][0], "text:Sign up");
        assert_eq!(value["steps"][1]["value"], "it's");
        assert_eq!(value["steps"][1]["locators"][0], "label:Name");
        assert_eq!(value["notes"], "line one\nline two");
    }

    #[test]
    fn scalars_keep_their_types() {
        assert_eq!(scalar("42").unwrap(), json!(42));
        assert_eq!(scalar("1.5").unwrap(), json!(1.5));
        assert_eq!(scalar("true").unwrap(), json!(true));
        assert_eq!(scalar("~").unwrap(), Value::Null);
        assert_eq!(scalar("1.2.3").unwrap(), json!("1.2.3"));
        assert_eq!(scalar("\"a\\\"b\"").unwrap(), json!("a\"b"));
    }

    #[test]
    fn bad_indentation_is_reported() {
        assert!(parse("a: 1\n   b: 2\n").is_err());
        assert!(parse("just text\n").is_err());
    }

    #[test]
    fn too_many_levels_are_refused() {
        let nested = |levels: usize| (0..levels).map(|depth| format!("{}a:\n", " ".repeat(depth))).collect::<String>();
        assert!(parse(&nested(MAX_DEPTH)).is_ok());
        assert_eq!(parse(&nested(1500)).unwrap_err(), "line 66: more than 64 levels");
    }
}
