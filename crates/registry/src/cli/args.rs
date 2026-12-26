use serde_json::{Map, Number, Value};

use crate::command::CommandSpec;
use crate::shape::{Field, Shape};
use crate::text::{clip, did_you_mean, flag_name};
use crate::validate::ValidationError;

use super::UsageError;

pub const JSON_ARGS_FLAG: &str = "json-args";
pub const PARAMS_FLAG: &str = "params";
pub const HELP_FLAG: &str = "help";

pub fn is_flag(word: &str) -> bool {
    word.len() > 1 && word.starts_with('-') && word.parse::<f64>().is_err()
}

pub fn wants_help(words: &[&str]) -> bool {
    words.iter().take_while(|word| **word != "--").any(|word| matches!(*word, "-h" | "--help"))
}

pub const FLAG_ALIASES: &[(&str, &str)] = &[("bg", "background"), ("no-bg", "no-background")];

pub fn lookup<'a>(spec: &'a CommandSpec, name: &str) -> Option<(&'a Field, bool)> {
    let name = FLAG_ALIASES.iter().find(|(alias, _)| *alias == name).map_or(name, |(_, full)| *full);
    let exact = spec.params.iter().find(|field| flag_name(field.name) == name || field.name == name);
    if let Some(field) = exact {
        return Some((field, false));
    }
    let positive = name.strip_prefix("no-")?;
    spec.params
        .iter()
        .find(|field| field.shape.is_bool() && (flag_name(field.name) == positive || field.name == positive))
        .map(|field| (field, true))
}

pub fn flag_names(spec: &CommandSpec) -> Vec<String> {
    let mut names = Vec::new();
    for field in &spec.params {
        names.push(flag_name(field.name));
        if field.shape.is_bool() {
            names.push(format!("no-{}", flag_name(field.name)));
        }
    }
    names.push(JSON_ARGS_FLAG.into());
    names.push(HELP_FLAG.into());
    names
}

fn is_json_args(spec: &CommandSpec, name: &str) -> bool {
    name == JSON_ARGS_FLAG || (name == PARAMS_FLAG && lookup(spec, PARAMS_FLAG).is_none())
}

fn read_json_args(raw: &str) -> Result<Value, String> {
    let text = match raw {
        "-" => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("cannot read stdin: {error}"))?;
            text
        }
        _ => match raw.strip_prefix('@') {
            Some(path) => std::fs::read_to_string(path).map_err(|error| format!("cannot read {path}: {error}"))?,
            None => raw.to_owned(),
        },
    };
    serde_json::from_str::<Value>(&text).map_err(|error| format!("expects a JSON object: {error}"))
}

pub fn takes_value(spec: &CommandSpec, word: &str) -> bool {
    let Some(name) = word.strip_prefix("--") else {
        return false;
    };
    if name.contains('=') {
        return false;
    }
    if is_json_args(spec, name) {
        return true;
    }
    matches!(lookup(spec, name), Some((field, false)) if !field.shape.is_bool())
}

struct Collected {
    args: Map<String, Value>,
    from_words: Vec<&'static str>,
}

impl Collected {
    fn insert(&mut self, field: &Field, value: Value, label: &str) -> Result<(), String> {
        let seen = self.from_words.contains(&field.name);
        if field.shape.is_array() {
            match self.args.get_mut(field.name) {
                Some(Value::Array(items)) if seen => items.push(value),
                _ => {
                    self.args.insert(field.name.into(), Value::Array(vec![value]));
                }
            }
        } else if seen {
            return Err(format!("{label} was given more than once"));
        } else {
            self.args.insert(field.name.into(), value);
        }
        if !seen {
            self.from_words.push(field.name);
        }
        Ok(())
    }
}

pub fn parse_args(program: &str, spec: &CommandSpec, words: &[&str]) -> Result<Value, UsageError> {
    let fail = |message: String| UsageError::for_command(program, spec, message);
    let mut collected = Collected { args: Map::new(), from_words: Vec::new() };
    let mut positionals = Positionals { slots: spec.positionals.iter(), repeating: None };
    let mut index = 0;
    let mut flags_done = false;
    while index < words.len() {
        let word = words[index];
        index += 1;
        if flags_done || !is_flag(word) {
            positionals.assign(spec, word, &mut collected).map_err(fail)?;
            continue;
        }
        if word == "--" {
            flags_done = true;
            continue;
        }
        let Some(body) = word.strip_prefix("--") else {
            let name = word.trim_start_matches('-');
            return Err(fail(unknown_flag(spec, name, word)));
        };
        let (name, inline) = match body.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (body, None),
        };
        let mut next_value = || -> Result<&str, UsageError> {
            if let Some(value) = inline {
                return Ok(value);
            }
            let value = words.get(index).copied().ok_or_else(|| fail(format!("--{name} expects a value")))?;
            index += 1;
            Ok(value)
        };
        if is_json_args(spec, name) {
            let raw = next_value()?;
            let Ok(Value::Object(entries)) = read_json_args(raw) else {
                return Err(fail(format!("--{name} expects a JSON object, got {:?}", clip(raw))));
            };
            collected.args.extend(entries);
            continue;
        }
        let (field, negated) = lookup(spec, name).ok_or_else(|| fail(unknown_flag(spec, name, word)))?;
        let label = format!("--{}", flag_name(field.name));
        if field.shape.is_bool() && inline.is_none() {
            collected.insert(field, Value::Bool(!negated), &label).map_err(fail)?;
            continue;
        }
        if negated {
            return Err(fail(format!("--{name} does not take a value")));
        }
        let raw = next_value()?;
        let item = field.shape.item_shape();
        let parts: Vec<&str> = if field.shape.is_array() && matches!(item, Shape::Enum(_)) {
            raw.split(',').map(str::trim).filter(|part| !part.is_empty()).collect()
        } else {
            vec![raw]
        };
        for part in parts {
            let value = coerce(item, part, &label).map_err(fail)?;
            collected.insert(field, value, &label).map_err(fail)?;
        }
    }
    spec.validate_args(Value::Object(collected.args)).map_err(|error| fail(describe_validation(spec, &error)))
}

struct Positionals<'a> {
    slots: std::slice::Iter<'a, &'static str>,
    repeating: Option<&'a Field>,
}

impl<'a> Positionals<'a> {
    fn assign(&mut self, spec: &'a CommandSpec, word: &str, collected: &mut Collected) -> Result<(), String> {
        let field = match self.repeating {
            Some(field) => field,
            None => {
                let Some(name) = self.slots.next() else {
                    return Err(format!("unexpected argument {:?}", clip(word)));
                };
                let Some(field) = spec.param(name) else {
                    return Err(format!("positional {name} is not a declared parameter"));
                };
                if field.shape.is_array() {
                    self.repeating = Some(field);
                }
                field
            }
        };
        let label = format!("<{}>", flag_name(field.name));
        let value = coerce(field.shape.item_shape(), word, &label)?;
        collected.insert(field, value, &label)
    }
}

pub fn coerce(shape: &Shape, raw: &str, label: &str) -> Result<Value, String> {
    match shape {
        Shape::Bool => match raw {
            "true" | "yes" | "1" | "on" => Ok(Value::Bool(true)),
            "false" | "no" | "0" | "off" => Ok(Value::Bool(false)),
            _ => Err(format!("{label} expects true or false, got {:?}", clip(raw))),
        },
        Shape::Int { .. } => raw.parse::<i64>().map(Value::from).map_err(|_| format!("{label} expects an integer, got {:?}", clip(raw))),
        Shape::Num { .. } => {
            if let Ok(integer) = raw.parse::<i64>() {
                return Ok(Value::from(integer));
            }
            raw.parse::<f64>()
                .ok()
                .and_then(Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| format!("{label} expects a number, got {:?}", clip(raw)))
        }
        Shape::Str { .. } => Ok(Value::String(raw.to_string())),
        Shape::Enum(values) => {
            if values.contains(&raw) {
                Ok(Value::String(raw.to_string()))
            } else {
                let hint = did_you_mean(raw, values.iter().copied(), "");
                Err(format!("{label} must be one of {}, got {:?}{hint}", values.join(", "), clip(raw)))
            }
        }
        Shape::Array { .. } | Shape::Object(_) | Shape::Map(_) => {
            serde_json::from_str(raw).map_err(|error| format!("{label} expects JSON: {error}"))
        }
        Shape::Any => Ok(serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))),
    }
}

fn unknown_flag(spec: &CommandSpec, name: &str, word: &str) -> String {
    let names = flag_names(spec);
    let hint = did_you_mean(name, names.iter().map(String::as_str), "--");
    format!("unknown flag {}{hint}", clip(word))
}

fn describe_validation(spec: &CommandSpec, error: &ValidationError) -> String {
    let segments = error.segments();
    let Some(first) = segments.first() else {
        return format!("arguments {}", error.message);
    };
    let Some(field) = spec.param(first) else {
        return format!("argument {first:?} {}", error.message);
    };
    let label =
        if spec.is_positional(field.name) { format!("<{}>", flag_name(field.name)) } else { format!("--{}", flag_name(field.name)) };
    if segments.len() == 1 {
        format!("{label} {}", error.message)
    } else {
        format!("{label} at /{} {}", segments[1..].join("/"), error.message)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sample::sample;

    fn run(words: &[&str]) -> Result<Value, String> {
        let registry = sample();
        let spec = registry.by_cli_path(words).expect("known command");
        parse_args("orbweave", spec, &words[spec.cli.len()..]).map_err(|error| error.message)
    }

    #[test]
    fn positionals_flags_and_defaults() {
        assert_eq!(
            run(&["tab", "screenshot", "t_1", "--format", "jpeg", "--quality=80"]).unwrap(),
            json!({"tab_id": "t_1", "format": "jpeg", "quality": 80, "full_page": false})
        );
    }

    #[test]
    fn boolean_flags_and_negations() {
        assert_eq!(run(&["tab", "open", "https://a.test", "--no-background"]).unwrap()["background"], json!(false));
        assert_eq!(run(&["tab", "screenshot", "t_1", "--full-page"]).unwrap()["full_page"], json!(true));
        assert_eq!(run(&["tab", "screenshot", "t_1", "--full-page=no"]).unwrap()["full_page"], json!(false));
        assert_eq!(run(&["tab", "screenshot", "t_1", "--no-full-page=yes"]).unwrap_err(), "--no-full-page does not take a value");
        assert_eq!(
            run(&["tab", "screenshot", "t_1", "--full-page=maybe"]).unwrap_err(),
            "--full-page expects true or false, got \"maybe\""
        );
    }

    #[test]
    fn bg_is_short_for_background() {
        assert_eq!(run(&["tab", "open", "https://a.test", "--bg"]).unwrap()["background"], json!(true));
        assert_eq!(run(&["tab", "open", "https://a.test", "--no-bg"]).unwrap()["background"], json!(false));
        assert!(run(&["tab", "screenshot", "t_1", "--bg"]).unwrap_err().contains("--bg"));
    }

    #[test]
    fn boolean_flags_do_not_swallow_positionals() {
        assert_eq!(run(&["tab", "open", "--no-background", "https://a.test"]).unwrap()["url"], json!("https://a.test"));
    }

    #[test]
    fn repeated_flags_build_arrays() {
        assert_eq!(
            run(&["backup", "run", "--include", "settings", "--include", "cookies"]).unwrap()["include"],
            json!(["settings", "cookies"])
        );
        assert_eq!(
            run(&["backup", "run", "--include", "cookie"]).unwrap_err(),
            "--include must be one of settings, spaces, history, cookies, got \"cookie\" (did you mean cookies?)"
        );
    }

    #[test]
    fn enum_array_flags_also_take_comma_lists() {
        assert_eq!(
            run(&["backup", "run", "--include", "settings,cookies", "--include", "history"]).unwrap()["include"],
            json!(["settings", "cookies", "history"])
        );
    }

    #[test]
    fn trailing_array_positional_takes_the_rest() {
        assert_eq!(run(&["tab", "close", "a", "b", "c"]).unwrap(), json!({"tab_ids": ["a", "b", "c"]}));
        assert_eq!(run(&["tab", "close"]).unwrap_err(), "<tab-ids> is required");
    }

    #[test]
    fn list_values_keep_command_line_order() {
        assert_eq!(run(&["tab", "close", "a", "--tab-ids", "b", "c"]).unwrap(), json!({"tab_ids": ["a", "b", "c"]}));
        assert_eq!(run(&["tab", "close", "--tab-ids", "a", "b"]).unwrap(), json!({"tab_ids": ["a", "b"]}));
    }

    #[test]
    fn scalar_flags_may_not_repeat() {
        assert_eq!(run(&["tab", "list", "--limit", "1", "--limit", "2"]).unwrap_err(), "--limit was given more than once");
        assert_eq!(run(&["tab", "open", "https://a.test", "--url", "https://b.test"]).unwrap_err(), "--url was given more than once");
    }

    #[test]
    fn json_args_merge_and_flags_after_them_win() {
        assert_eq!(
            run(&["tab", "list", "--json-args", r#"{"scope":"all","limit":3}"#, "--limit", "7"]).unwrap(),
            json!({"scope": "all", "limit": 7})
        );
        assert_eq!(run(&["tab", "list", "--json-args=[1]"]).unwrap_err(), "--json-args expects a JSON object, got \"[1]\"");
        assert_eq!(
            run(&["tab", "list", "--json-args", r#"{"limt":3}"#]).unwrap_err(),
            "argument \"limt\" is not a known field (did you mean limit?)"
        );
    }

    #[test]
    fn objects_are_given_as_json() {
        assert_eq!(run(&["page", "extract", "--fields", r#"{"name":"h1"}"#]).unwrap()["fields"], json!({"name": "h1"}));
        assert!(run(&["page", "extract", "--fields", "h1"]).unwrap_err().starts_with("--fields expects JSON"));
    }

    #[test]
    fn any_values_fall_back_to_strings() {
        assert_eq!(run(&["settings", "set", "a.b", "dark"]).unwrap()["value"], json!("dark"));
        assert_eq!(run(&["settings", "set", "a.b", "30"]).unwrap()["value"], json!(30));
        assert_eq!(run(&["settings", "set", "a.b", "[1,2]"]).unwrap()["value"], json!([1, 2]));
    }

    #[test]
    fn numbers_stay_integers_when_they_can() {
        let args = run(&["history", "search", "x", "--since", "1767225600000"]).unwrap();
        assert!(args["since"].is_i64());
        let args = run(&["history", "search", "x", "--since", "1.5"]).unwrap();
        assert_eq!(args["since"], json!(1.5));
        assert_eq!(run(&["history", "search", "x", "--since", "soon"]).unwrap_err(), "--since expects a number, got \"soon\"");
    }

    #[test]
    fn negative_numbers_are_values_not_flags() {
        assert_eq!(run(&["settings", "set", "zoom.offset", "-2"]).unwrap()["value"], json!(-2));
        assert_eq!(run(&["tab", "list", "--limit", "-3"]).unwrap_err(), "--limit must be at least 1, got -3");
    }

    #[test]
    fn double_dash_ends_flags() {
        assert_eq!(run(&["page", "fill", "e1", "--", "--not-a-flag"]).unwrap()["text"], json!("--not-a-flag"));
    }

    #[test]
    fn unknown_flags_get_suggestions() {
        assert_eq!(run(&["tab", "screenshot", "t_1", "--formt", "png"]).unwrap_err(), "unknown flag --formt (did you mean --format?)");
        assert_eq!(run(&["tab", "list", "-x"]).unwrap_err(), "unknown flag -x");
        assert_eq!(run(&["tab", "open", "https://a.test", "--no-space"]).unwrap_err(), "unknown flag --no-space");
    }

    #[test]
    fn missing_values_and_extra_arguments_are_reported() {
        assert_eq!(run(&["tab", "list", "--query"]).unwrap_err(), "--query expects a value");
        assert_eq!(run(&["tab", "list", "stray"]).unwrap_err(), "unexpected argument \"stray\"");
        assert_eq!(run(&["tab", "open"]).unwrap_err(), "<url> is required");
        assert_eq!(run(&["tab", "list", "--limit", "x"]).unwrap_err(), "--limit expects an integer, got \"x\"");
    }

    #[test]
    fn snake_case_flag_names_are_accepted() {
        assert_eq!(run(&["tab", "screenshot", "t_1", "--max_width", "640"]).unwrap()["max_width"], json!(640));
    }

    #[test]
    fn nested_validation_errors_name_the_flag() {
        assert_eq!(run(&["page", "extract", "--fields", r#"{"name":1}"#]).unwrap_err(), "--fields at /name must be a string, got integer");
    }

    #[test]
    fn help_detection_stops_at_double_dash() {
        assert!(wants_help(&["--help"]));
        assert!(wants_help(&["x", "-h"]));
        assert!(!wants_help(&["--", "--help"]));
    }

    #[test]
    fn value_taking_flags_are_known() {
        let registry = sample();
        let spec = registry.get("tab.screenshot").unwrap();
        assert!(takes_value(spec, "--format"));
        assert!(!takes_value(spec, "--format=png"));
        assert!(!takes_value(spec, "--full-page"));
        assert!(takes_value(spec, "--json-args"));
        assert!(!takes_value(spec, "t_1"));
    }
}
