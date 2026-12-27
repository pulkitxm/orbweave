use std::collections::HashSet;

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(i64),
    Wild,
    Descend(String),
}

fn parse(path: &str) -> Result<Vec<Step>, String> {
    let path = path.trim();
    let rest = path.strip_prefix('$').ok_or_else(|| format!("JSONPath {path:?} must start with $"))?;
    let chars: Vec<char> = rest.chars().collect();
    let mut steps = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '.' if chars.get(i + 1) == Some(&'.') => {
                i += 2;
                let start = i;
                while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if name.is_empty() {
                    return Err(format!("JSONPath {path:?} has an empty .. step"));
                }
                steps.push(Step::Descend(name));
            }
            '.' => {
                i += 1;
                let start = i;
                while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                match name.as_str() {
                    "" => return Err(format!("JSONPath {path:?} has an empty step")),
                    "*" => steps.push(Step::Wild),
                    _ => steps.push(Step::Key(name)),
                }
            }
            '[' => {
                let close = chars[i..].iter().position(|c| *c == ']').ok_or_else(|| format!("JSONPath {path:?} has an open ["))? + i;
                let inner: String = chars[i + 1..close].iter().collect();
                let inner = inner.trim();
                if inner == "*" {
                    steps.push(Step::Wild);
                } else if let Some(quoted) = inner
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
                    .or_else(|| inner.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
                {
                    steps.push(Step::Key(quoted.to_owned()));
                } else {
                    steps.push(Step::Index(inner.parse().map_err(|_| format!("JSONPath index {inner:?} is not a number"))?));
                }
                i = close + 1;
            }
            other => return Err(format!("JSONPath {path:?} has an unexpected {other:?}")),
        }
    }
    Ok(steps)
}

fn descend<'a>(value: &'a Value, name: &str, seen: &mut HashSet<*const Value>, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(found) = map.get(name)
                && seen.insert(found)
            {
                out.push(found);
            }
            for child in map.values() {
                descend(child, name, seen, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                descend(child, name, seen, out);
            }
        }
        _ => {}
    }
}

pub fn select(value: &Value, path: &str) -> Result<Vec<Value>, String> {
    let mut current = vec![value];
    for step in parse(path)? {
        let mut next = Vec::new();
        let mut seen = HashSet::new();
        for item in current {
            match (&step, item) {
                (Step::Key(key), Value::Object(map)) => next.extend(map.get(key)),
                (Step::Index(index), Value::Array(items)) => {
                    let len = items.len() as i64;
                    let at = if *index < 0 { len + index } else { *index };
                    if (0..len).contains(&at) {
                        next.push(&items[at as usize]);
                    }
                }
                (Step::Wild, Value::Array(items)) => next.extend(items),
                (Step::Wild, Value::Object(map)) => next.extend(map.values()),
                (Step::Descend(name), _) => descend(item, name, &mut seen, &mut next),
                _ => {}
            }
        }
        current = next;
    }
    Ok(current.into_iter().cloned().collect())
}

pub fn prune(value: &Value, path: &str) -> Result<Value, String> {
    let found = select(value, path)?;
    let wildcard = path.contains('*') || path.contains("..");
    Ok(if !wildcard && found.len() == 1 { found.into_iter().next().unwrap_or(Value::Null) } else { Value::Array(found) })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn selects_keys_indexes_wildcards_and_descendants() {
        let doc = json!({ "items": [{ "id": 1, "tags": ["a"] }, { "id": 2, "tags": [] }], "meta": { "id": 9 } });
        assert_eq!(prune(&doc, "$.items[*].id").unwrap(), json!([1, 2]));
        assert_eq!(prune(&doc, "$.items[0].id").unwrap(), json!(1));
        assert_eq!(prune(&doc, "$.items[-1].id").unwrap(), json!(2));
        assert_eq!(prune(&doc, "$['meta'].id").unwrap(), json!(9));
        assert_eq!(prune(&doc, "$..id").unwrap(), json!([1, 2, 9]));
        assert_eq!(prune(&doc, "$.missing").unwrap(), json!([]));
    }

    #[test]
    fn bad_paths_are_reported() {
        assert!(select(&json!({}), "items").is_err());
        assert!(select(&json!({}), "$.items[").is_err());
        assert!(select(&json!({}), "$.items[x]").is_err());
    }
}
