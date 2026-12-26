use std::fmt;

use serde_json::{Map, Number, Value};

use crate::shape::{Field, Shape};
use crate::text::{clip, did_you_mean};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub path: String,
    pub message: String,
}

impl ValidationError {
    pub fn segments(&self) -> Vec<String> {
        if self.path.is_empty() {
            return Vec::new();
        }
        self.path.split('/').skip(1).map(|segment| segment.replace("~1", "/").replace("~0", "~")).collect()
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() { write!(f, "value {}", self.message) } else { write!(f, "{} {}", self.path, self.message) }
    }
}

impl std::error::Error for ValidationError {}

pub fn validate(shape: &Shape, value: Value) -> Result<Value, ValidationError> {
    let mut path = String::new();
    check(shape, value, &mut path)
}

pub fn validate_fields(fields: &[Field], value: Value) -> Result<Value, ValidationError> {
    let value = match value {
        Value::Null => Value::Object(Map::new()),
        other => other,
    };
    let mut path = String::new();
    check_object(fields, value, &mut path)
}

fn check(shape: &Shape, value: Value, path: &mut String) -> Result<Value, ValidationError> {
    match shape {
        Shape::Any => Ok(value),
        Shape::Bool => match value {
            Value::Bool(_) => Ok(value),
            other => Err(type_error(path, "a boolean", &other)),
        },
        Shape::Int { min, max } => check_int(*min, *max, value, path),
        Shape::Num { min, max } => check_num(*min, *max, value, path),
        Shape::Str { min_len, max_len, .. } => check_str(*min_len, *max_len, value, path),
        Shape::Enum(values) => check_enum(values, value, path),
        Shape::Array { items, min_items, max_items } => check_array(items, *min_items, *max_items, value, path),
        Shape::Object(fields) => check_object(fields, value, path),
        Shape::Map(values) => check_map(values, value, path),
    }
}

fn check_int(min: Option<i64>, max: Option<i64>, value: Value, path: &str) -> Result<Value, ValidationError> {
    let Value::Number(number) = &value else {
        return Err(type_error(path, "an integer", &value));
    };
    let Some(integer) = integer_of(number) else {
        return Err(type_error(path, "an integer", &value));
    };
    if let Some(min) = min
        && integer < i128::from(min)
    {
        return Err(error(path, format!("must be at least {min}, got {integer}")));
    }
    if let Some(max) = max
        && integer > i128::from(max)
    {
        return Err(error(path, format!("must be at most {max}, got {integer}")));
    }
    match i64::try_from(integer) {
        Ok(integer) => Ok(Value::from(integer)),
        Err(_) => Err(error(path, format!("must be at most {}, got {integer}", i64::MAX))),
    }
}

fn integer_of(number: &Number) -> Option<i128> {
    if let Some(signed) = number.as_i64() {
        return Some(i128::from(signed));
    }
    if let Some(unsigned) = number.as_u64() {
        return Some(i128::from(unsigned));
    }
    let float = number.as_f64()?;
    (float.fract() == 0.0 && float.abs() < 9.0e15).then_some(float as i128)
}

fn check_num(min: Option<f64>, max: Option<f64>, value: Value, path: &str) -> Result<Value, ValidationError> {
    let Some(number) = value.as_f64() else {
        return Err(type_error(path, "a number", &value));
    };
    if let Some(min) = min
        && number < min
    {
        return Err(error(path, format!("must be at least {min}, got {number}")));
    }
    if let Some(max) = max
        && number > max
    {
        return Err(error(path, format!("must be at most {max}, got {number}")));
    }
    Ok(value)
}

fn check_str(min_len: Option<usize>, max_len: Option<usize>, value: Value, path: &str) -> Result<Value, ValidationError> {
    let Value::String(text) = &value else {
        return Err(type_error(path, "a string", &value));
    };
    let length = text.chars().count();
    if let Some(min) = min_len
        && length < min
    {
        let unit = if min == 1 { "character" } else { "characters" };
        return Err(error(path, format!("must be at least {min} {unit} long")));
    }
    if let Some(max) = max_len
        && length > max
    {
        return Err(error(path, format!("must be at most {max} characters long, got {length}")));
    }
    Ok(value)
}

fn check_enum(values: &[&'static str], value: Value, path: &str) -> Result<Value, ValidationError> {
    let Value::String(text) = &value else {
        return Err(type_error(path, "a string", &value));
    };
    if values.contains(&text.as_str()) {
        return Ok(value);
    }
    let hint = did_you_mean(text, values.iter().copied(), "");
    Err(error(path, format!("must be one of {}, got {:?}{hint}", values.join(", "), clip(text))))
}

fn check_array(
    items: &Shape,
    min_items: Option<usize>,
    max_items: Option<usize>,
    value: Value,
    path: &mut String,
) -> Result<Value, ValidationError> {
    let Value::Array(elements) = value else {
        return Err(type_error(path, "an array", &value));
    };
    if let Some(min) = min_items
        && elements.len() < min
    {
        let unit = if min == 1 { "item" } else { "items" };
        return Err(error(path, format!("must have at least {min} {unit}")));
    }
    if let Some(max) = max_items
        && elements.len() > max
    {
        return Err(error(path, format!("must have at most {max} items, got {}", elements.len())));
    }
    let mut checked = Vec::with_capacity(elements.len());
    for (index, element) in elements.into_iter().enumerate() {
        let mark = push(path, &index.to_string());
        checked.push(check(items, element, path)?);
        path.truncate(mark);
    }
    Ok(Value::Array(checked))
}

fn check_object(fields: &[Field], value: Value, path: &mut String) -> Result<Value, ValidationError> {
    let Value::Object(mut entries) = value else {
        return Err(type_error(path, "an object", &value));
    };
    for key in entries.keys() {
        if !fields.iter().any(|field| field.name == key) {
            let hint = did_you_mean(key, fields.iter().map(|field| field.name), "");
            let mark = push(path, key);
            let failure = error(path, format!("is not a known field{hint}"));
            path.truncate(mark);
            return Err(failure);
        }
    }
    let mut checked = Map::new();
    for field in fields {
        let mark = push(path, field.name);
        match entries.remove(field.name) {
            Some(value) if !(value.is_null() && !field.required) => {
                checked.insert(field.name.into(), check(&field.shape, value, path)?);
            }
            _ => {
                if let Some(default) = &field.default {
                    checked.insert(field.name.into(), default.clone());
                } else if field.required {
                    return Err(error(path, "is required".into()));
                }
            }
        }
        path.truncate(mark);
    }
    Ok(Value::Object(checked))
}

fn check_map(values: &Shape, value: Value, path: &mut String) -> Result<Value, ValidationError> {
    let Value::Object(entries) = value else {
        return Err(type_error(path, "an object", &value));
    };
    let mut checked = Map::new();
    for (key, entry) in entries {
        let mark = push(path, &key);
        let entry = check(values, entry, path)?;
        path.truncate(mark);
        checked.insert(key, entry);
    }
    Ok(Value::Object(checked))
}

fn push(path: &mut String, segment: &str) -> usize {
    let mark = path.len();
    path.push('/');
    path.push_str(&clip(segment).replace('~', "~0").replace('/', "~1"));
    mark
}

fn error(path: &str, message: String) -> ValidationError {
    ValidationError { path: path.to_string(), message }
}

fn type_error(path: &str, expected: &str, found: &Value) -> ValidationError {
    error(path, format!("must be {expected}, got {}", kind(found)))
}

pub fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn screenshot() -> Vec<Field> {
        vec![
            Field::required("tab_id", "Tab", Shape::string()),
            Field::optional("format", "Format", Shape::one_of(&["png", "jpeg"])).with_default(json!("png")),
            Field::optional("quality", "Quality", Shape::int_range(1, 100)),
            Field::optional("full_page", "Whole page", Shape::Bool).with_default(json!(false)),
        ]
    }

    fn failure(fields: &[Field], value: Value) -> String {
        validate_fields(fields, value).unwrap_err().to_string()
    }

    #[test]
    fn hostile_input_is_not_echoed_back_in_full() {
        let huge = "k".repeat(1024 * 1024);
        let fields = [Field::optional("mode", "Mode", Shape::one_of(&["fast", "slow"]))];
        let mut unknown = Map::new();
        unknown.insert(huge.clone(), Value::Null);
        let failure = validate_fields(&fields, Value::Object(unknown)).unwrap_err();
        assert!(failure.to_string().len() < 300);
        let failure = validate_fields(&fields, serde_json::json!({ "mode": huge })).unwrap_err();
        assert!(failure.to_string().len() < 300);
    }

    #[test]
    fn integers_beyond_the_signed_range_are_rejected() {
        assert!(validate(&Shape::int_min(0), Value::from(u64::MAX)).is_err());
        assert_eq!(validate(&Shape::integer(), Value::from(i64::MAX)), Ok(Value::from(i64::MAX)));
        assert_eq!(validate(&Shape::integer(), Value::from(i64::MIN)), Ok(Value::from(i64::MIN)));
    }

    #[test]
    fn fills_defaults_and_keeps_given_values() {
        let value = validate_fields(&screenshot(), json!({"tab_id": "t1", "quality": 80})).unwrap();
        assert_eq!(value, json!({"tab_id": "t1", "format": "png", "quality": 80, "full_page": false}));
    }

    #[test]
    fn null_arguments_mean_no_arguments() {
        let fields = vec![Field::optional("limit", "Limit", Shape::integer()).with_default(json!(5))];
        assert_eq!(validate_fields(&fields, Value::Null).unwrap(), json!({"limit": 5}));
    }

    #[test]
    fn null_optional_values_are_dropped_or_defaulted() {
        let value = validate_fields(&screenshot(), json!({"tab_id": "t1", "quality": null, "format": null})).unwrap();
        assert_eq!(value, json!({"tab_id": "t1", "format": "png", "full_page": false}));
    }

    #[test]
    fn reports_missing_required_fields() {
        assert_eq!(failure(&screenshot(), json!({})), "/tab_id is required");
        assert_eq!(failure(&screenshot(), json!({"tab_id": null})), "/tab_id must be a string, got null");
    }

    #[test]
    fn reports_unknown_fields_with_a_suggestion() {
        assert_eq!(failure(&screenshot(), json!({"tab_id": "t1", "formt": "png"})), "/formt is not a known field (did you mean format?)");
        assert_eq!(failure(&screenshot(), json!({"tab_id": "t1", "zzz": 1})), "/zzz is not a known field");
    }

    #[test]
    fn reports_range_and_type_errors() {
        assert_eq!(failure(&screenshot(), json!({"tab_id": "t1", "quality": 101})), "/quality must be at most 100, got 101");
        assert_eq!(failure(&screenshot(), json!({"tab_id": "t1", "quality": 0})), "/quality must be at least 1, got 0");
        assert_eq!(failure(&screenshot(), json!({"tab_id": "t1", "quality": 1.5})), "/quality must be an integer, got number");
        assert_eq!(failure(&screenshot(), json!({"tab_id": 7})), "/tab_id must be a string, got integer");
        assert_eq!(failure(&screenshot(), json!({"tab_id": "t1", "full_page": "yes"})), "/full_page must be a boolean, got string");
        assert_eq!(failure(&screenshot(), json!([1])), "value must be an object, got array");
    }

    #[test]
    fn reports_enum_errors_with_a_suggestion() {
        assert_eq!(
            failure(&screenshot(), json!({"tab_id": "t1", "format": "jpg"})),
            "/format must be one of png, jpeg, got \"jpg\" (did you mean jpeg?)"
        );
    }

    #[test]
    fn whole_floats_become_integers() {
        let value = validate(&Shape::integer(), json!(4.0)).unwrap();
        assert_eq!(value, json!(4));
        assert!(value.is_i64());
    }

    #[test]
    fn numbers_accept_integers_and_check_bounds() {
        let shape = Shape::num_range(0.0, 1.0);
        assert_eq!(validate(&shape, json!(1)).unwrap(), json!(1));
        assert_eq!(validate(&shape, json!(1.5)).unwrap_err().to_string(), "value must be at most 1, got 1.5");
    }

    #[test]
    fn strings_check_length_in_characters() {
        let shape = Shape::text(1, 3);
        assert!(validate(&shape, json!("ééé")).is_ok());
        assert_eq!(validate(&shape, json!("")).unwrap_err().to_string(), "value must be at least 1 character long");
        assert_eq!(validate(&shape, json!("abcd")).unwrap_err().to_string(), "value must be at most 3 characters long, got 4");
    }

    #[test]
    fn nested_paths_point_at_the_bad_element() {
        let shape = Shape::object(vec![Field::required(
            "steps",
            "Steps",
            Shape::array(Shape::object(vec![Field::required("ref", "Ref", Shape::string())])),
        )]);
        let error = validate(&shape, json!({"steps": [{"ref": "e1"}, {"ref": 2}]})).unwrap_err();
        assert_eq!(error.path, "/steps/1/ref");
        assert_eq!(error.segments(), vec!["steps", "1", "ref"]);
    }

    #[test]
    fn arrays_check_their_length() {
        let shape = Shape::array_len(Shape::string(), 1, Some(2));
        assert_eq!(validate(&shape, json!([])).unwrap_err().to_string(), "value must have at least 1 item");
        assert_eq!(validate(&shape, json!(["a", "b", "c"])).unwrap_err().to_string(), "value must have at most 2 items, got 3");
    }

    #[test]
    fn maps_validate_values_and_escape_keys() {
        let shape = Shape::map(Shape::string());
        assert!(validate(&shape, json!({"a": "x"})).is_ok());
        let error = validate(&shape, json!({"a/b~c": 1})).unwrap_err();
        assert_eq!(error.path, "/a~1b~0c");
        assert_eq!(error.segments(), vec!["a/b~c"]);
    }

    #[test]
    fn defaults_fill_inside_nested_objects() {
        let shape = Shape::array(Shape::object(vec![
            Field::required("ref", "Ref", Shape::string()),
            Field::optional("count", "Clicks", Shape::integer()).with_default(json!(1)),
        ]));
        assert_eq!(validate(&shape, json!([{"ref": "e1"}])).unwrap(), json!([{"ref": "e1", "count": 1}]));
    }

    #[test]
    fn any_accepts_everything() {
        for value in [json!(null), json!(1), json!("x"), json!([1]), json!({"a": 1})] {
            assert_eq!(validate(&Shape::Any, value.clone()).unwrap(), value);
        }
    }
}
