use serde_json::{Value, json};

use super::cosmetic::{Body, compile_list};

const UNSUPPORTED: &str = "scriptlet orbweave does not have";
const NOT_CSS: &str = "scripted rule without a site";

const NAMES: &[(&str, &[&str])] = &[
    ("set-constant", &["set"]),
    ("abort-on-property-read", &["aopr"]),
    ("abort-on-property-write", &["aopw"]),
    ("abort-current-script", &["acs", "acis", "abort-current-inline-script"]),
    ("prevent-setTimeout", &["nostif", "no-setTimeout-if", "setTimeout-defuser"]),
    ("prevent-setInterval", &["nosiif", "no-setInterval-if", "setInterval-defuser"]),
    ("prevent-addEventListener", &["aeld", "addEventListener-defuser"]),
    ("prevent-fetch", &["no-fetch-if"]),
    ("prevent-xhr", &["no-xhr-if"]),
    ("prevent-window-open", &["nowoif", "no-window-open-if", "window.open-defuser"]),
    ("json-prune", &[]),
    ("remove-attr", &["ra"]),
    ("remove-class", &["rc"]),
    ("remove-cookie", &["cookie-remover"]),
    ("set-cookie", &[]),
    ("set-local-storage-item", &[]),
];

const SNIPPETS: &[(&str, &str, usize)] = &[
    ("abort-on-property-read", "abort-on-property-read", 1),
    ("abort-on-property-write", "abort-on-property-write", 1),
    ("abort-current-inline-script", "abort-current-script", 2),
    ("override-property-read", "set-constant", 2),
    ("json-prune", "json-prune", 2),
    ("cookie-remover", "remove-cookie", 1),
    ("prevent-listener", "prevent-addEventListener", 2),
];

fn canonical(name: &str) -> Option<&'static str> {
    let name = name.strip_suffix(".js").unwrap_or(name);
    NAMES.iter().find(|(known, aliases)| *known == name || aliases.contains(&name)).map(|(known, _)| *known)
}

fn needed(name: &str) -> usize {
    match name {
        "set-constant" | "set-cookie" | "set-local-storage-item" => 2,
        "abort-on-property-read" | "abort-on-property-write" | "abort-current-script" | "json-prune" | "remove-attr" | "remove-class" => 1,
        _ => 0,
    }
}

fn arguments(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let last_close = ['"', '\''].map(|quote| last_close(text, quote));
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if chars.peek().is_some_and(|(_, next)| *next == ',' || Some(*next) == quote) => {
                current.extend(chars.next().map(|(_, next)| next));
            }
            '"' | '\'' if quote.is_none() && current.trim().is_empty() && last_close[usize::from(c == '\'')] > Some(at) => {
                quote = Some(c);
                current.clear();
            }
            c if quote == Some(c) => quote = None,
            ',' if quote.is_none() => out.push(std::mem::take(&mut current).trim().to_owned()),
            c => current.push(c),
        }
    }
    out.push(current.trim().to_owned());
    out
}

fn last_close(text: &str, quote: char) -> Option<usize> {
    let mut ends = true;
    for (at, c) in text.char_indices().rev() {
        if c == quote && ends {
            return Some(at);
        }
        ends = c == ',' || (ends && c.is_whitespace());
    }
    None
}

pub(super) fn key(call: &str) -> String {
    if call.trim().is_empty() {
        return "+js".to_owned();
    }
    let mut parts = arguments(call);
    if let Some(name) = canonical(&parts[0]) {
        parts[0] = name.to_owned();
    }
    format!("+js {}", parts.join("\n"))
}

pub(super) fn call(text: &str) -> Result<Body, &'static str> {
    let mut parts = arguments(text);
    parts[0] = canonical(&parts[0]).ok_or(UNSUPPORTED)?.to_owned();
    if parts.len() <= needed(&parts[0]) {
        return Err("scriptlet without its arguments");
    }
    Ok(Body::Script(vec![parts]))
}

fn words(text: &str) -> Vec<Vec<String>> {
    let (mut calls, mut parts, mut current) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut started) = (false, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                started = true;
                match chars.next() {
                    Some('n') => current.push('\n'),
                    Some('t') => current.push('\t'),
                    Some(next @ ('\'' | ' ' | ';' | '\\')) => current.push(next),
                    Some(next) => current.extend(['\\', next]),
                    None => current.push('\\'),
                }
            }
            '\'' => (quoted, started) = (!quoted, true),
            ' ' | ';' if !quoted => {
                if std::mem::take(&mut started) {
                    parts.push(std::mem::take(&mut current));
                }
                if c == ';' && !parts.is_empty() {
                    calls.push(std::mem::take(&mut parts));
                }
            }
            c => {
                started = true;
                current.push(c);
            }
        }
    }
    if started {
        parts.push(current);
    }
    if !parts.is_empty() {
        calls.push(parts);
    }
    calls
}

pub(super) fn snippets(text: &str, exception: bool) -> Result<Body, &'static str> {
    if exception {
        return Ok(Body::Script(Vec::new()));
    }
    let calls = words(text);
    if calls.is_empty() {
        return Err(NOT_CSS);
    }
    if calls.iter().all(|call| call[0].starts_with("hide-if-")) {
        let entries: Result<Vec<Vec<Value>>, _> = calls.iter().map(|call| hiding(call)).collect();
        return entries.map(|entries| Body::Scripted(entries.concat()));
    }
    let translate = |mut call: Vec<String>| {
        let (_, name, most) = SNIPPETS.iter().find(|(snippet, _, _)| *snippet == call[0]).ok_or(UNSUPPORTED)?;
        let given = call.len() - 1;
        if given < needed(name).max(1) || given > *most {
            return Err(UNSUPPORTED);
        }
        if *name == "set-constant" && call[2].is_empty() {
            "''".clone_into(&mut call[2]);
        }
        (*name).clone_into(&mut call[0]);
        Ok(call)
    };
    calls.into_iter().map(translate).collect::<Result<_, _>>().map(Body::Script)
}

fn hiding(call: &[String]) -> Result<Vec<Value>, &'static str> {
    let entry = |steps: Vec<Value>| json!({ "steps": steps, "act": Value::Null });
    match call {
        [name, expression] if name == "hide-if-matches-xpath" => Ok(vec![entry(vec![json!(["xpath", expression])])]),
        [name, needle, selector] if name == "hide-if-contains" => {
            let found = compile_list(selector, 0)?;
            Ok(found.into_iter().map(|steps| entry([steps, vec![json!(["text", needle])]].concat())).collect())
        }
        [name, needle, selector, inner] if name == "hide-if-contains" => {
            let (found, inner) = (compile_list(selector, 0)?, compile_list(inner, 1)?);
            let inner: Vec<Value> = inner.into_iter().map(|steps| json!([steps, vec![json!(["text", needle])]].concat())).collect();
            Ok(found.into_iter().map(|steps| entry([steps, vec![json!(["has", inner])]].concat())).collect())
        }
        _ => Err(UNSUPPORTED),
    }
}
