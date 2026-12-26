use serde_json::{Value, json};

use super::sites::Sites;

const STYLE_RULE: &str = "added styles that load or escape";
const BAD_SELECTOR: &str = "selector the engine does not know";
const EVERYWHERE: &str = "scripted rule without a site";
const MAX_DEPTH: usize = 6;

const PLAIN: &[&str] = &[
    "active",
    "any-link",
    "checked",
    "default",
    "disabled",
    "empty",
    "enabled",
    "first-child",
    "first-of-type",
    "focus",
    "focus-visible",
    "focus-within",
    "hover",
    "in-range",
    "indeterminate",
    "invalid",
    "last-child",
    "last-of-type",
    "link",
    "only-child",
    "only-of-type",
    "optional",
    "out-of-range",
    "placeholder-shown",
    "read-only",
    "read-write",
    "required",
    "root",
    "target",
    "valid",
    "visited",
];
const COUNTED: &[&str] = &["nth-child", "nth-last-child", "nth-last-of-type", "nth-of-type"];
const NESTED: &[&str] = &["has", "is", "not", "where"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Body {
    Hide(String),
    Scripted(Vec<Value>),
    Script(Vec<Vec<String>>),
}

#[derive(Clone, Debug)]
pub(super) struct Rule {
    pub sites: Sites,
    pub exception: bool,
    pub key: String,
    pub body: Body,
}

struct Marker<'a> {
    sites: &'a str,
    marker: &'a str,
    body: &'a str,
}

fn find_marker(line: &str) -> Option<Marker<'_>> {
    for (at, _) in line.match_indices('#') {
        let rest = &line[at + 1..];
        let length = rest.bytes().take_while(|byte| matches!(byte, b'@' | b'?' | b'$' | b'%')).count();
        let closed = length <= 3 && rest.as_bytes().get(length) == Some(&b'#');
        if closed && names_sites(&line[..at]) {
            return Some(Marker { sites: &line[..at], marker: &rest[..length], body: rest[length + 1..].trim() });
        }
    }
    let at = line.find("$$")?;
    let tag = line[at + 2..].starts_with(|c: char| c.is_ascii_alphabetic());
    (tag && names_sites(&line[..at])).then(|| Marker { sites: &line[..at], marker: "$$", body: &line[at + 2..] })
}

fn names_sites(text: &str) -> bool {
    text.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | ',' | '~' | '-' | '*' | '_' | ' '))
}

pub(super) fn parse(line: &str) -> Option<Result<Rule, &'static str>> {
    find_marker(line).map(|marker| read(&marker))
}

fn read(marker: &Marker<'_>) -> Result<Rule, &'static str> {
    let exception = marker.marker.starts_with('@');
    let kind = marker.marker.trim_start_matches('@');
    let sites = if marker.sites.trim() == "*" { Sites::default() } else { Sites::parse(marker.sites, ',')? };
    let made = |key: String, body: Body| Ok(Rule { sites: sites.clone(), exception, key, body });
    match kind {
        "" | "?" => {}
        "$" if !marker.body.ends_with('}') => {
            let steps = super::scriptlet::snippets(marker.body, exception)?;
            return finish(made(format!("snippet {}", marker.body), steps)?);
        }
        "$" | "$?" | "?$" => {}
        "%" | "$$" => return Err(if kind == "%" { "scripts written for another blocker" } else { "rewritten pages" }),
        _ => return Err("unknown rule"),
    }
    if let Some(call) = marker.body.strip_prefix("+js(").and_then(|rest| rest.strip_suffix(')')) {
        let body = if exception { Body::Script(Vec::new()) } else { super::scriptlet::call(call)? };
        return finish(made(super::scriptlet::key(call), body)?);
    }
    if marker.body.starts_with('^') {
        return Err("rewritten pages");
    }
    let (selector, action) = split_action(marker.body)?;
    let compiled = compile_list(selector, 0)?;
    let native: Option<Vec<&str>> = compiled.iter().map(|steps| native(steps)).collect();
    let body = match native.filter(|_| action.is_none()) {
        Some(parts) => Body::Hide(parts.join(", ")),
        None => Body::Scripted(
            compiled.into_iter().map(|steps| json!({ "steps": steps, "act": action.clone().unwrap_or(Value::Null) })).collect(),
        ),
    };
    let key = match &body {
        Body::Hide(selector) => selector.clone(),
        _ => marker.body.to_owned(),
    };
    finish(made(key, body)?)
}

fn finish(rule: Rule) -> Result<Rule, &'static str> {
    let scripted = !matches!(rule.body, Body::Hide(_));
    if scripted && !rule.exception && rule.sites.inside.is_empty() {
        return Err(EVERYWHERE);
    }
    if rule.exception && !rule.sites.outside.is_empty() {
        return Err("exception that leaves sites out");
    }
    Ok(rule)
}

fn split_action(body: &str) -> Result<(&str, Option<Value>), &'static str> {
    if let Some(selector) = body.strip_suffix(":remove()") {
        return Ok((selector, Some(json!("remove"))));
    }
    if let Some(inside) = body.strip_suffix('}') {
        let (selector, style) = inside.split_once('{').ok_or(BAD_SELECTOR)?;
        let style = style.trim();
        if style.replace(' ', "").trim_end_matches(';') == "remove:true" {
            return Ok((selector.trim(), Some(json!("remove"))));
        }
        return Ok((selector.trim(), Some(added_style(style)?)));
    }
    if let Some((selector, style)) = body.strip_suffix(')').and_then(|body| body.rsplit_once(":style(")) {
        return Ok((selector, Some(added_style(style)?)));
    }
    Ok((body, None))
}

fn added_style(style: &str) -> Result<Value, &'static str> {
    let lower = style.to_ascii_lowercase();
    let unsafe_text = ["url", "image", "@", "\\", "/*", "{", "}", "expression", "<"].iter().any(|text| lower.contains(text));
    if unsafe_text || !style.contains(':') {
        return Err(STYLE_RULE);
    }
    Ok(json!({ "style": style.trim() }))
}

fn native(steps: &[Value]) -> Option<&str> {
    match steps {
        [step] if step[0] == "css" => step[1].as_str(),
        _ => None,
    }
}

pub(super) fn compile_list(selector: &str, depth: usize) -> Result<Vec<Vec<Value>>, &'static str> {
    if depth > MAX_DEPTH {
        return Err(BAD_SELECTOR);
    }
    split_commas(selector)?.into_iter().map(|part| compile(part.trim(), depth)).collect()
}

fn skip_string(bytes: &[u8], at: usize) -> Option<usize> {
    let quote = bytes[at];
    let mut at = at + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            byte if byte == quote => return Some(at),
            _ => {}
        }
        at += 1;
    }
    None
}

fn closing(bytes: &[u8], open: usize, quotes: bool) -> Option<usize> {
    let (mut depth, mut at) = (0usize, open);
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'"' | b'\'' if quotes => at = skip_string(bytes, at)?,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn split_commas(selector: &str) -> Result<Vec<&str>, &'static str> {
    let bytes = selector.as_bytes();
    let (mut parts, mut start, mut at) = (Vec::new(), 0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'"' | b'\'' => at = skip_string(bytes, at).ok_or(BAD_SELECTOR)?,
            b'[' => at = bracket(bytes, at).ok_or(BAD_SELECTOR)?,
            b'(' => at = argument_end(selector, at).ok_or(BAD_SELECTOR)?,
            b',' => {
                parts.push(&selector[start..at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&selector[start..]);
    Ok(parts)
}

fn bracket(bytes: &[u8], open: usize) -> Option<usize> {
    let mut at = open + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'"' | b'\'' => at = skip_string(bytes, at)?,
            b'[' => return None,
            b']' => return Some(at),
            _ => {}
        }
        at += 1;
    }
    None
}

fn argument_end(selector: &str, open: usize) -> Option<usize> {
    let bytes = selector.as_bytes();
    let start = selector[..open].rfind(':').map_or(0, |at| at + 1);
    let free_text = matches!(&selector[start..open], "has-text" | "-abp-contains" | "contains");
    closing(bytes, open, !free_text)
}

fn attribute(text: &str) -> bool {
    let inner = &text[1..text.len() - 1];
    let name_end = inner.find(['=', '~', '|', '^', '$', '*']).unwrap_or(inner.len());
    let name = inner[..name_end].trim();
    let named = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '\\' | ':'))
        && name.replace("\\:", "").find(':').is_none();
    let rest = &inner[name_end..];
    if rest.is_empty() {
        return named;
    }
    let Some(value) = rest.strip_prefix('=').or_else(|| rest.get(1..).and_then(|rest| rest.strip_prefix('='))) else {
        return false;
    };
    let value = value.trim();
    let quoted = value.starts_with(['"', '\'']);
    if quoted {
        let end = skip_string(value.as_bytes(), 0);
        return named && end.is_some_and(|end| matches!(value[end + 1..].trim(), "" | "i" | "s" | "I" | "S"));
    }
    let (value, flag) = value.split_once(' ').unwrap_or((value, ""));
    named && identifier(value) && matches!(flag.trim(), "" | "i" | "s")
}

fn identifier(text: &str) -> bool {
    let bare = text.strip_prefix('-').unwrap_or(text);
    !bare.is_empty() && !bare.starts_with(|c: char| c.is_ascii_digit()) && {
        let mut escaped = false;
        bare.chars().all(|c| {
            let fine = escaped || c.is_alphanumeric() || !c.is_ascii() || matches!(c, '-' | '_' | '\\');
            escaped = c == '\\' && !escaped;
            fine
        }) && !escaped
    }
}

fn counted(argument: &str) -> bool {
    let argument = argument.trim();
    let formula = argument.replace(' ', "");
    if matches!(formula.as_str(), "odd" | "even" | "n" | "-n") {
        return true;
    }
    let number = |text: &str| {
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    match formula.split_once('n') {
        Some((step, offset)) => {
            (step.is_empty() || matches!(step, "-" | "+") || number(step))
                && (offset.is_empty() || (offset.starts_with(['+', '-']) && number(offset)))
        }
        None => number(&formula),
    }
}

fn simple_text(text: &str) -> bool {
    let mut previous = ' ';
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if chars.next().is_none() {
                    return false;
                }
            }
            '.' | '#' => {
                let next = chars.peek().copied().unwrap_or(' ');
                let after = if next == '-' { chars.clone().nth(1).unwrap_or(' ') } else { next };
                if !(after.is_alphabetic() || matches!(after, '_' | '\\' | '-') || !after.is_ascii()) {
                    return false;
                }
            }
            '>' | '+' | '~' if matches!(previous, '>' | '+' | '~') => return false,
            '*' if !matches!(previous, ' ' | '>' | '+' | '~') => return false,
            c if c.is_alphanumeric() || !c.is_ascii() || matches!(c, '-' | '_' | ' ' | '>' | '+' | '~' | '*') => {}
            _ => return false,
        }
        if c != ' ' {
            previous = c;
        }
    }
    true
}

fn compile(selector: &str, depth: usize) -> Result<Vec<Value>, &'static str> {
    let bytes = selector.as_bytes();
    let (mut steps, mut css) = (Vec::new(), String::new());
    let (mut text_start, mut at) = (0, 0);
    let mut chunk = String::new();
    let flush = |steps: &mut Vec<Value>, css: &mut String| {
        if !css.trim().is_empty() {
            steps.push(json!(["css", if steps.is_empty() { css.trim() } else { css.trim_end() }]));
        }
        css.clear();
    };
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'[' => {
                let end = bracket(bytes, at).ok_or(BAD_SELECTOR)?;
                if !attribute(&selector[at..=end]) {
                    return Err(BAD_SELECTOR);
                }
                chunk.push_str(&selector[text_start..at]);
                chunk.push_str("\\ ");
                css.push_str(&selector[text_start..=end]);
                (text_start, at) = (end + 1, end + 1);
            }
            b':' => {
                chunk.push_str(&selector[text_start..at]);
                chunk.push_str("\\ ");
                css.push_str(&selector[text_start..at]);
                if bytes.get(at + 1) == Some(&b':') {
                    let tail = &selector[at..];
                    if !matches!(tail, "::before" | "::after") || depth > 0 {
                        return Err(BAD_SELECTOR);
                    }
                    css.push_str(tail);
                    (text_start, at) = (bytes.len(), bytes.len());
                    continue;
                }
                let name_end = bytes[at + 1..].iter().position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'-'));
                let name_end = name_end.map_or(bytes.len(), |length| at + 1 + length);
                let name = selector[at + 1..name_end].to_ascii_lowercase();
                if bytes.get(name_end) != Some(&b'(') {
                    if !PLAIN.contains(&name.as_str()) {
                        return Err(BAD_SELECTOR);
                    }
                    css.push_str(&selector[at..name_end]);
                    (text_start, at) = (name_end, name_end);
                    continue;
                }
                let end = argument_end(selector, name_end).ok_or(BAD_SELECTOR)?;
                let argument = selector[name_end + 1..end].trim();
                (text_start, at) = (end + 1, end + 1);
                if COUNTED.contains(&name.as_str()) {
                    if !counted(argument) {
                        return Err(BAD_SELECTOR);
                    }
                    css.push_str(&format!(":{name}({argument})"));
                    continue;
                }
                let name = if name == "-abp-has" { "has" } else { name.as_str() };
                if NESTED.contains(&name) {
                    let inner = compile_list(argument, depth + 1)?;
                    if inner.iter().any(Vec::is_empty) {
                        return Err(BAD_SELECTOR);
                    }
                    let plain: Option<Vec<&str>> = inner.iter().map(|steps| native(steps)).collect();
                    let relative = |part: &str| part.starts_with(['>', '+', '~']);
                    match plain {
                        Some(parts) if name == "has" && !parts.iter().any(|part| part.contains(":has(")) => {
                            css.push_str(&format!(":has({})", parts.join(", ")));
                        }
                        Some(parts) if name != "has" && !parts.iter().any(|part| relative(part)) => {
                            css.push_str(&format!(":{name}({})", parts.join(", ")));
                        }
                        _ if matches!(name, "has" | "not") => {
                            flush(&mut steps, &mut css);
                            steps.push(json!([name, inner]));
                        }
                        _ => return Err(BAD_SELECTOR),
                    }
                    continue;
                }
                let step = scripted_step(name, argument)?;
                flush(&mut steps, &mut css);
                steps.push(step);
            }
            b'"' | b'\'' | b'(' | b')' | b']' | b'{' | b'}' => return Err(BAD_SELECTOR),
            _ => at += 1,
        }
    }
    let rest = selector.get(text_start..).ok_or(BAD_SELECTOR)?;
    chunk.push_str(rest);
    css.push_str(rest);
    let ends_open = chunk.trim_end().ends_with(['>', '+', '~']);
    let starts_open = depth == 0 && chunk.trim_start().starts_with(['>', '+', '~']);
    if ends_open || starts_open || !simple_text(&chunk) || chunk.trim().is_empty() {
        return Err(BAD_SELECTOR);
    }
    flush(&mut steps, &mut css);
    Ok(steps)
}

fn unquoted(text: &str) -> &str {
    let text = text.trim();
    let quoted = text.len() > 1 && (text.starts_with('"') && text.ends_with('"') || text.starts_with('\'') && text.ends_with('\''));
    if quoted { &text[1..text.len() - 1] } else { text }
}

fn scripted_step(name: &str, argument: &str) -> Result<Value, &'static str> {
    let argument = unquoted(argument);
    if argument.is_empty() {
        return Err(BAD_SELECTOR);
    }
    Ok(match name {
        "has-text" | "-abp-contains" | "contains" => json!(["text", argument]),
        "upward" | "nth-ancestor" => match argument.parse::<u32>() {
            Ok(0) | Err(_) if name == "nth-ancestor" => return Err(BAD_SELECTOR),
            Ok(count) if (1..256).contains(&count) => json!(["up", count]),
            Ok(_) => return Err(BAD_SELECTOR),
            Err(_) => match compile_list(argument, MAX_DEPTH - 1)?.iter().map(|steps| native(steps)).collect::<Option<Vec<_>>>() {
                Some(parts) => json!(["up", parts.join(", ")]),
                None => return Err(BAD_SELECTOR),
            },
        },
        "matches-css" | "matches-css-before" | "matches-css-after" => {
            let (property, value) = argument.split_once(':').ok_or(BAD_SELECTOR)?;
            let pseudo = name.strip_prefix("matches-css").unwrap_or_default().replace('-', "::");
            json!(["style", property.trim(), value.trim(), pseudo])
        }
        "xpath" => json!(["xpath", argument]),
        "min-text-length" => json!(["long", argument.parse::<u32>().map_err(|_| BAD_SELECTOR)?]),
        "matches-path" => json!(["path", argument]),
        "-abp-properties" => return Err("style sheet properties"),
        _ => return Err(BAD_SELECTOR),
    })
}
