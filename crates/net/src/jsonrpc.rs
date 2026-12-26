use std::fmt;

use serde_json::{Map, Value, json};

pub const VERSION: &str = "2.0";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Id {
    Number(i64),
    String(String),
}

impl Id {
    pub fn from_value(value: &Value) -> Option<Id> {
        match value {
            Value::Number(n) => n.as_i64().map(Id::Number),
            Value::String(s) => Some(Id::String(s.clone())),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Id::Number(n) => json!(n),
            Id::String(s) => json!(s),
        }
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Id::Number(n) => write!(f, "{n}"),
            Id::String(s) => write!(f, "{s:?}"),
        }
    }
}

impl From<i64> for Id {
    fn from(n: i64) -> Self {
        Id::Number(n)
    }
}

impl From<&str> for Id {
    fn from(s: &str) -> Self {
        Id::String(s.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl Error {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: None }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn parse_error(detail: impl fmt::Display) -> Self {
        Self::new(PARSE_ERROR, format!("Parse error: {detail}"))
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(INVALID_REQUEST, message)
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("Method not found: {method}"))
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }

    pub fn to_value(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("code".into(), json!(self.code));
        obj.insert("message".into(), json!(self.message));
        if let Some(data) = &self.data {
            obj.insert("data".into(), data.clone());
        }
        Value::Object(obj)
    }

    fn from_value(value: &Value) -> Option<Error> {
        let obj = value.as_object()?;
        let code = obj.get("code")?.as_i64()?;
        let message = obj.get("message")?.as_str()?.to_owned();
        Some(Error { code, message, data: obj.get("data").cloned() })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Id,
    pub method: String,
    pub params: Value,
}

impl Request {
    pub fn new(id: impl Into<Id>, method: impl Into<String>, params: Value) -> Self {
        Self { id: id.into(), method: method.into(), params }
    }

    pub fn to_value(&self) -> Value {
        let mut obj = envelope();
        obj.insert("id".into(), self.id.to_value());
        obj.insert("method".into(), json!(self.method));
        if !self.params.is_null() {
            obj.insert("params".into(), self.params.clone());
        }
        Value::Object(obj)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

impl Notification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self { method: method.into(), params }
    }

    pub fn to_value(&self) -> Value {
        let mut obj = envelope();
        obj.insert("method".into(), json!(self.method));
        if !self.params.is_null() {
            obj.insert("params".into(), self.params.clone());
        }
        Value::Object(obj)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub id: Option<Id>,
    pub outcome: Result<Value, Error>,
}

impl Response {
    pub fn to_value(&self) -> Value {
        match &self.outcome {
            Ok(result) => match &self.id {
                Some(id) => success(id, result.clone()),
                None => failure(None, &Error::internal("response without id")),
            },
            Err(error) => failure(self.id.as_ref(), error),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Notification(Notification),
    Response(Response),
}

impl Message {
    pub fn to_value(&self) -> Value {
        match self {
            Message::Request(r) => r.to_value(),
            Message::Notification(n) => n.to_value(),
            Message::Response(r) => r.to_value(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseFailure {
    pub id: Option<Id>,
    pub error: Error,
}

impl ParseFailure {
    fn new(id: Option<Id>, error: Error) -> Self {
        Self { id, error }
    }

    pub fn to_value(&self) -> Value {
        failure(self.id.as_ref(), &self.error)
    }
}

fn envelope() -> Map<String, Value> {
    let mut obj = Map::new();
    obj.insert("jsonrpc".into(), json!(VERSION));
    obj
}

pub fn success(id: &Id, result: Value) -> Value {
    let mut obj = envelope();
    obj.insert("id".into(), id.to_value());
    obj.insert("result".into(), result);
    Value::Object(obj)
}

pub fn failure(id: Option<&Id>, error: &Error) -> Value {
    let mut obj = envelope();
    if let Some(id) = id {
        obj.insert("id".into(), id.to_value());
    }
    obj.insert("error".into(), error.to_value());
    Value::Object(obj)
}

pub fn parse(bytes: &[u8]) -> Result<Message, ParseFailure> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| ParseFailure::new(None, Error::parse_error(e)))?;
    parse_value(value)
}

pub fn parse_value(value: Value) -> Result<Message, ParseFailure> {
    let mut obj = match value {
        Value::Object(obj) => obj,
        Value::Array(_) => return Err(ParseFailure::new(None, Error::invalid_request("batch requests are not supported"))),
        _ => return Err(ParseFailure::new(None, Error::invalid_request("message must be a JSON object"))),
    };
    let id = match obj.remove("id") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(raw) => match raw {
            Value::Number(ref n) if n.is_i64() => Some(Id::from_value(&raw)),
            Value::String(_) => Some(Id::from_value(&raw)),
            _ => return Err(ParseFailure::new(None, Error::invalid_request("id must be a string or an integer"))),
        },
    };
    let known_id = id.clone().flatten();
    let reject = |message: &str| Err(ParseFailure::new(known_id.clone(), Error::invalid_request(message)));
    if obj.get("jsonrpc").and_then(Value::as_str) != Some(VERSION) {
        return reject("jsonrpc must be \"2.0\"");
    }
    if let Some(method) = obj.remove("method") {
        let Value::String(method) = method else { return reject("method must be a string") };
        if obj.contains_key("result") || obj.contains_key("error") {
            return reject("a request must not carry result or error");
        }
        let params = obj.remove("params").unwrap_or(Value::Null);
        if !matches!(params, Value::Null | Value::Object(_) | Value::Array(_)) {
            return reject("params must be an object or an array");
        }
        return match id {
            None => Ok(Message::Notification(Notification { method, params })),
            Some(None) => reject("id must not be null"),
            Some(Some(id)) => Ok(Message::Request(Request { id, method, params })),
        };
    }
    let result = obj.remove("result");
    let error = obj.remove("error");
    let id = match id {
        Some(id) => id,
        None if error.is_some() => None,
        None => return reject("missing method"),
    };
    match (result, error) {
        (Some(result), None) => match id {
            Some(id) => Ok(Message::Response(Response { id: Some(id), outcome: Ok(result) })),
            None => reject("a successful response must carry an id"),
        },
        (None, Some(error)) => match Error::from_value(&error) {
            Some(error) => Ok(Message::Response(Response { id, outcome: Err(error) })),
            None => reject("error must be an object with an integer code and a message"),
        },
        (Some(_), Some(_)) => reject("a response must not carry both result and error"),
        (None, None) => reject("missing method"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(s: &str) -> Result<Message, ParseFailure> {
        parse(s.as_bytes())
    }

    #[test]
    fn parses_request_with_integer_and_string_ids() {
        let Message::Request(r) = parse_str(r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#).unwrap() else { panic!() };
        assert_eq!(r.id, Id::Number(7));
        assert_eq!(r.method, "tools/list");
        assert!(r.params.is_null());
        let Message::Request(r) = parse_str(r#"{"jsonrpc":"2.0","id":"a","method":"m","params":{"x":1}}"#).unwrap() else { panic!() };
        assert_eq!(r.id, Id::String("a".into()));
        assert_eq!(r.params, json!({"x":1}));
    }

    #[test]
    fn parses_notifications_and_responses() {
        assert!(matches!(parse_str(r#"{"jsonrpc":"2.0","method":"n"}"#), Ok(Message::Notification(_))));
        let Message::Response(r) = parse_str(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#).unwrap() else { panic!() };
        assert_eq!(r.outcome, Ok(json!({})));
        let Message::Response(r) = parse_str(r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"x"}}"#).unwrap() else {
            panic!()
        };
        assert_eq!(r.id, None);
        assert_eq!(r.outcome.unwrap_err().code, PARSE_ERROR);
    }

    #[test]
    fn rejects_malformed_messages() {
        let cases = [
            ("not json", PARSE_ERROR),
            ("[]", INVALID_REQUEST),
            (r#"[{"jsonrpc":"2.0","id":1,"method":"m"}]"#, INVALID_REQUEST),
            ("42", INVALID_REQUEST),
            (r#"{"id":1,"method":"m"}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"1.0","id":1,"method":"m"}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":null,"method":"m"}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1.5,"method":"m"}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":{},"method":"m"}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1,"method":5}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1,"method":"m","params":3}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1,"method":"m","result":1}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","result":1}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":null,"result":1}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{"code":1,"message":"x"}}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1,"error":{"code":"x"}}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":18446744073709551615,"method":"m"}"#, INVALID_REQUEST),
        ];
        for (input, code) in cases {
            let failure = parse_str(input).expect_err(input);
            assert_eq!(failure.error.code, code, "{input}");
        }
    }

    #[test]
    fn failures_keep_known_ids() {
        let failure = parse_str(r#"{"jsonrpc":"1.0","id":9,"method":"m"}"#).unwrap_err();
        assert_eq!(failure.id, Some(Id::Number(9)));
        assert_eq!(failure.to_value()["id"], json!(9));
        let failure = parse_str("{").unwrap_err();
        assert!(failure.to_value().get("id").is_none());
    }

    #[test]
    fn serializes_round_trip() {
        let request = Request::new(3, "tools/call", json!({"name":"x"}));
        assert_eq!(parse_value(request.to_value()).unwrap(), Message::Request(request));
        let note = Notification::new("notifications/initialized", Value::Null);
        assert_eq!(note.to_value(), json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        let error = Error::invalid_params("bad").with_data(json!({"path":"/x"}));
        let response = Response { id: Some(Id::from("r")), outcome: Err(error.clone()) };
        assert_eq!(response.to_value(), json!({"jsonrpc":"2.0","id":"r","error":{"code":-32602,"message":"bad","data":{"path":"/x"}}}));
        assert_eq!(success(&Id::Number(1), json!(true)), json!({"jsonrpc":"2.0","id":1,"result":true}));
    }

    #[test]
    fn fuzz_like_inputs_never_panic() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let alphabet = br#"{}[]":,0123456789-.eEtrufalsn jsonrpcidmethodparamsresulterror2\"#;
        for _ in 0..2000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = (seed % 64) as usize;
            let bytes: Vec<u8> = (0..len).map(|i| alphabet[((seed >> (i % 50)) as usize + i) % alphabet.len()]).collect();
            let _ = parse(&bytes);
        }
    }
}
