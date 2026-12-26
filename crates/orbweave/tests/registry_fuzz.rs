use orbweave::catalogue::Catalogue;
use orbweave_registry::cli::{Invocation, parse, split_words};
use orbweave_registry::text::flag_name;
use orbweave_registry::{CommandSpec, Field, Shape};
use serde_json::{Map, Value, json};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        ((self.next() >> 16) % limit.max(1) as u64) as usize
    }

    fn one_in(&mut self, odds: usize) -> bool {
        self.below(odds) == 0
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

const TEXTS: &[&str] = &[
    "",
    " ",
    "a",
    "-",
    "--",
    "--help",
    "-5",
    "=",
    "a=b",
    "null",
    "{}",
    "[",
    "\"",
    "'",
    "\\",
    "\0",
    "\r\n",
    "\u{202e}",
    "\u{1f980}",
    "e\u{301}",
    "~0~1/",
    "NaN",
    "inf",
    "-inf",
    "1e999",
    "true",
    "../../etc",
    "https://example.com/?a=b&c",
];

fn numbers() -> Vec<Value> {
    vec![
        json!(0),
        json!(-0.0),
        json!(-1),
        json!(1),
        json!(1.5),
        json!(3.0),
        json!(1e15),
        json!(1e19),
        json!(1e308),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(u64::MAX),
    ]
}

fn any_value(rng: &mut Rng, depth: usize) -> Value {
    match rng.below(if depth == 0 { 5 } else { 7 }) {
        0 => Value::Null,
        1 => json!(rng.one_in(2)),
        2 => rng.pick(&numbers()).clone(),
        3 => json!(rng.pick(TEXTS)),
        4 => json!("w".repeat(rng.below(5000))),
        5 => (0..rng.below(4)).map(|_| any_value(rng, depth - 1)).collect(),
        _ => Value::Object((0..rng.below(4)).map(|_| ((*rng.pick(TEXTS)).to_owned(), any_value(rng, depth - 1))).collect()),
    }
}

fn valid_value(rng: &mut Rng, shape: &Shape) -> Value {
    match shape {
        Shape::Any => json!(*rng.pick(&["x", "y z"])),
        Shape::Bool => json!(rng.one_in(2)),
        Shape::Int { min, max } => {
            let low = min.unwrap_or(-1000);
            let high = max.unwrap_or(low.saturating_add(1000));
            json!(*rng.pick(&[low, high, low + (high - low) / 2]))
        }
        Shape::Num { min, max } => {
            let low = min.unwrap_or(-10.0);
            let high = max.unwrap_or(low + 10.5);
            json!(*rng.pick(&[low, high, low + (high - low) / 2.0]))
        }
        Shape::Str { min_len, max_len, .. } => {
            let low = min_len.unwrap_or(0);
            let high = max_len.unwrap_or(low + 12).min(low + 12);
            let length = low + rng.below(high - low + 1);
            json!((0..length).map(|_| *rng.pick(&['a', ' ', '-', '=', '\'', '"', '\\', ',', '\u{e9}', '\n'])).collect::<String>())
        }
        Shape::Enum(values) => json!(*rng.pick(values)),
        Shape::Array { items, min_items, max_items } => {
            let low = min_items.unwrap_or(0).max(1);
            let high = max_items.unwrap_or(low + 3).clamp(low, low + 3);
            (0..low + rng.below(high - low + 1)).map(|_| valid_value(rng, items)).collect()
        }
        Shape::Object(fields) => valid_object(rng, fields),
        Shape::Map(values) => Value::Object((0..rng.below(3)).map(|i| (format!("k{i}"), valid_value(rng, values))).collect()),
    }
}

fn valid_object(rng: &mut Rng, fields: &[Field]) -> Value {
    let mut object = Map::new();
    for field in fields {
        if field.required || rng.one_in(2) {
            object.insert(field.name.into(), valid_value(rng, &field.shape));
        }
    }
    Value::Object(object)
}

fn mutate(rng: &mut Rng, value: &mut Value) {
    match value {
        Value::Object(map) if !map.is_empty() && !rng.one_in(4) => {
            let key = map.keys().nth(rng.below(map.len())).cloned().unwrap_or_default();
            match rng.below(4) {
                0 => {
                    map.remove(&key);
                }
                1 => {
                    map.insert(format!("{key}{}", rng.pick(TEXTS)), Value::Null);
                }
                _ => mutate(rng, &mut map[&key]),
            }
        }
        Value::Array(items) if !items.is_empty() && !rng.one_in(4) => {
            let index = rng.below(items.len());
            if rng.one_in(3) {
                let copy = items[index].clone();
                items.extend(std::iter::repeat_n(copy, 200));
            } else {
                mutate(rng, &mut items[index]);
            }
        }
        other => *other = any_value(rng, 3),
    }
}

fn schema_accepts(schema: &Value, value: &Value) -> bool {
    let bound = |key: &str| schema.get(key).and_then(Value::as_f64);
    let size = |length: usize, low: &str, high: &str| {
        bound(low).is_none_or(|min| length as f64 >= min) && bound(high).is_none_or(|max| length as f64 <= max)
    };
    let in_range = |number: f64| bound("minimum").is_none_or(|min| number >= min) && bound("maximum").is_none_or(|max| number <= max);
    match schema.get("type").and_then(Value::as_str) {
        None => true,
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.is_i64() && value.as_f64().is_some_and(in_range),
        Some("number") => value.as_f64().is_some_and(in_range),
        Some("string") => value.as_str().is_some_and(|text| {
            size(text.chars().count(), "minLength", "maxLength")
                && schema.get("enum").and_then(Value::as_array).is_none_or(|allowed| allowed.contains(value))
        }),
        Some("array") => value.as_array().is_some_and(|items| {
            size(items.len(), "minItems", "maxItems") && items.iter().all(|item| schema_accepts(&schema["items"], item))
        }),
        Some("object") => value.as_object().is_some_and(|object| {
            let required = schema.get("required").and_then(Value::as_array).cloned().unwrap_or_default();
            required.iter().all(|name| name.as_str().is_some_and(|name| object.contains_key(name)))
                && object.iter().all(|(key, entry)| match schema.get("properties").and_then(|known| known.get(key)) {
                    Some(known) => schema_accepts(known, entry),
                    None => match &schema["additionalProperties"] {
                        Value::Bool(allowed) => *allowed,
                        extra => schema_accepts(extra, entry),
                    },
                })
        }),
        Some(other) => panic!("unexpected schema type {other}"),
    }
}

fn check_json(spec: &CommandSpec, schema: &Value, args: Value) -> bool {
    match spec.validate_args(args.clone()) {
        Ok(checked) => {
            assert!(schema_accepts(schema, &checked), "{} accepted {args} as {checked}", spec.id);
            assert_eq!(spec.validate_args(checked.clone()), Ok(checked), "{} changes its own output", spec.id);
            true
        }
        Err(error) => {
            assert!(!schema_accepts(schema, &args), "{} refused {args}: {error}", spec.id);
            assert!(error.to_string().len() < 2000, "{} answers {} bytes", spec.id, error.to_string().len());
            false
        }
    }
}

fn command_line(rng: &mut Rng, spec: &CommandSpec, args: &Value) -> Vec<String> {
    let mut words: Vec<String> = spec.cli.iter().map(|word| (*word).to_owned()).collect();
    if rng.one_in(4) {
        words.extend(["--json-args".to_owned(), args.to_string()]);
        return words;
    }
    let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    for (name, value) in args.as_object().into_iter().flatten() {
        let shape = &spec.param(name).expect("a declared field").shape;
        let flag = flag_name(name);
        match (shape, value) {
            (Shape::Bool, value) => words.push(if *value == json!(true) { format!("--{flag}") } else { format!("--{flag}=false") }),
            (Shape::Array { .. }, Value::Array(items)) => words.extend(items.iter().map(|item| format!("--{flag}={}", text(item)))),
            (Shape::Str { .. } | Shape::Enum(_), Value::String(raw)) if rng.one_in(2) => {
                words.extend([format!("--{flag}"), raw.clone()]);
            }
            (_, value) => words.push(format!("--{flag}={}", text(value))),
        }
    }
    words
}

fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn reads_files_or_stdin(words: &[String]) -> bool {
    words.windows(2).any(|pair| (pair[0] == "--json-args" || pair[0] == "--params") && pair[1].starts_with(['-', '@']))
        || words.iter().any(|word| word.starts_with("--json-args=") || word.starts_with("--params="))
}

fn rounds(default: usize) -> usize {
    std::env::var("ORBWEAVE_FUZZ_ROUNDS").ok().and_then(|text| text.parse::<usize>().ok()).map_or(default, |factor| default * factor)
}

#[test]
fn every_command_validates_json_arguments_exactly_as_its_schema_says() {
    let catalogue = Catalogue::load();
    let mut rng = Rng(0x6f72_6277_6561_7665);
    for spec in catalogue.registry.commands() {
        let schema = spec.input_schema();
        for _ in 0..rounds(20) {
            let valid = valid_object(&mut rng, &spec.params);
            assert!(check_json(spec, &schema, valid.clone()), "{} refused {valid}", spec.id);
            let mut broken = valid;
            for _ in 0..=rng.below(3) {
                mutate(&mut rng, &mut broken);
            }
            if !has_optional_null(&spec.params, &broken) && !has_whole_float(&broken) && !broken.is_null() {
                check_json(spec, &schema, broken);
            } else {
                let _ = spec.validate_args(broken);
            }
        }
    }
}

fn has_whole_float(value: &Value) -> bool {
    match value {
        Value::Number(number) => number.is_f64() && number.as_f64().is_some_and(|float| float.fract() == 0.0),
        Value::Array(items) => items.iter().any(has_whole_float),
        Value::Object(map) => map.values().any(has_whole_float),
        _ => false,
    }
}

fn has_optional_null(fields: &[Field], value: &Value) -> bool {
    fn inside(shape: &Shape, value: &Value) -> bool {
        match (shape, value) {
            (Shape::Object(fields), value) => has_optional_null(fields, value),
            (Shape::Array { items, .. }, Value::Array(entries)) => entries.iter().any(|entry| inside(items, entry)),
            (Shape::Map(values), Value::Object(entries)) => entries.values().any(|entry| inside(values, entry)),
            _ => false,
        }
    }
    fields
        .iter()
        .any(|field| value.get(field.name).is_some_and(|entry| (entry.is_null() && !field.required) || inside(&field.shape, entry)))
}

#[test]
fn every_command_line_means_the_same_as_its_json_arguments() {
    let catalogue = Catalogue::load();
    let registry = &catalogue.registry;
    let mut rng = Rng(0x7365_6564_2d63_6c69);
    for spec in registry.cli_commands().filter(|spec| spec.id != "help") {
        for _ in 0..rounds(10) {
            let args = valid_object(&mut rng, &spec.params);
            let words = command_line(&mut rng, spec, &args);
            let quoted = words.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ");
            assert_eq!(split_words(&quoted).as_ref(), Ok(&words));
            let help = words.iter().any(|word| word == "--help" || word == "-h");
            match parse(registry, &words) {
                Ok(Invocation::Run { id, args: parsed }) => {
                    assert_eq!((id, Ok(parsed)), (spec.id, spec.validate_args(args)), "{words:?}");
                }
                other => assert!(help, "{words:?} gave {other:?}"),
            }
        }
    }
}

#[test]
fn mangled_command_lines_get_short_errors_and_never_crash() {
    let catalogue = Catalogue::load();
    let registry = &catalogue.registry;
    let mut rng = Rng(0x6d61_6e67_6c65_6421);
    for spec in registry.cli_commands() {
        for _ in 0..rounds(10) {
            let args = valid_object(&mut rng, &spec.params);
            let mut words = command_line(&mut rng, spec, &args);
            for _ in 0..=rng.below(4) {
                let index = rng.below(words.len().max(1)).min(words.len());
                match rng.below(5) {
                    0 if !words.is_empty() => {
                        words.remove(index.min(words.len() - 1));
                    }
                    1 => words.insert(index, (*rng.pick(TEXTS)).to_owned()),
                    2 => words.insert(index, format!("--{}", "z".repeat(rng.below(100_000)))),
                    3 if index < words.len() => words[index].push_str(rng.pick(TEXTS)),
                    _ => {
                        let other = rng.below(words.len().max(1));
                        if index < words.len() {
                            words.swap(index, other);
                        }
                    }
                }
            }
            if reads_files_or_stdin(&words) {
                continue;
            }
            if let Err(error) = parse(registry, &words) {
                assert!(error.to_string().len() < 3000, "{} bytes for {:?}", error.to_string().len(), spec.id);
            }
            let mut completion = vec!["__complete".to_owned(), format!("--cur={}", rng.pick(TEXTS)), "--".to_owned()];
            completion.extend(words.clone());
            assert!(parse(registry, &completion).is_ok());
            let _ = split_words(&words.join(" "));
        }
    }
}
