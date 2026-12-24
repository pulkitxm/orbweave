use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::error::{EngineError, ErrorCode};
use crate::request::{DialogPolicy, Point};

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SnapshotResult {
    pub id: u64,
    pub text: String,
    pub url: String,
    pub title: String,
    pub refs: u32,
    pub lines: u32,
    pub truncated: bool,
    pub diff: bool,
    pub base: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FoundElement {
    #[serde(rename = "ref")]
    pub reference: String,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FindResult {
    pub matches: Vec<FoundElement>,
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PointerResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub point: Point,
    pub rect: Option<Rect>,
    pub dpr: Option<f64>,
    pub scroll: Option<Point>,
    pub viewport: Option<Size>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FocusResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ValueResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PressResult {
    pub focused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SelectResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub values: Vec<String>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CheckResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub checked: Option<bool>,
    pub changed: Option<bool>,
    pub point: Option<Point>,
    pub rect: Option<Rect>,
    pub dpr: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ScrollResult {
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub rect: Option<Rect>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scroll_width: f64,
    pub scroll_height: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UploadResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub mode: String,
    pub files: Vec<String>,
    pub accepted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DragResult {
    pub strategy: String,
    pub accepted: Option<bool>,
    pub cancelled: Option<bool>,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WaitResult {
    pub elapsed_ms: f64,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MarkdownResult {
    pub markdown: String,
    pub length: u64,
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TextResult {
    pub text: String,
    pub length: u64,
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Link {
    pub text: String,
    pub href: String,
    #[serde(rename = "ref")]
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LinksResult {
    pub links: Vec<Link>,
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Table {
    #[serde(rename = "ref")]
    pub reference: String,
    pub caption: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TablesResult {
    pub tables: Vec<Table>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FieldOption {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FormField {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: Option<String>,
    pub id: Option<String>,
    pub label: Option<String>,
    pub autocomplete: Option<String>,
    pub placeholder: Option<String>,
    pub required: bool,
    pub disabled: bool,
    pub visible: bool,
    pub value: Option<String>,
    pub checked: Option<bool>,
    #[serde(default)]
    pub options: Vec<FieldOption>,
    pub more_options: Option<u32>,
    #[serde(default)]
    pub invalid: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SubmitButton {
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Form {
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub name: Option<String>,
    pub action: Option<String>,
    pub method: Option<String>,
    pub fields: Vec<FormField>,
    pub submit: Vec<SubmitButton>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FormsResult {
    pub forms: Vec<Form>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillStatus {
    Filled,
    NotFound,
    Error,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FillOutcome {
    pub key: String,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub status: FillStatus,
    pub code: Option<ErrorCode>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FormFillResult {
    pub results: Vec<FillOutcome>,
    pub missing_required: Vec<String>,
    pub submit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Feed {
    pub title: Option<String>,
    pub href: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MetaResult {
    pub title: String,
    pub url: String,
    pub lang: Option<String>,
    pub description: Option<String>,
    pub canonical: Option<String>,
    pub meta: BTreeMap<String, String>,
    pub json_ld: Vec<Value>,
    pub feeds: Vec<Feed>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FieldsResult {
    pub record: Option<Map<String, Value>>,
    pub records: Option<Vec<Map<String, Value>>>,
    pub total: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EvalResult {
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RefRect {
    #[serde(rename = "ref")]
    pub reference: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RectResult {
    pub rects: Vec<RefRect>,
    pub dpr: f64,
    pub scroll: Point,
    pub viewport: Size,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ConsoleEntry {
    pub seq: u64,
    pub level: String,
    pub text: String,
    pub t: Option<f64>,
    pub source: Option<String>,
    pub line: Option<u64>,
    pub stack: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ConsoleResult {
    pub entries: Vec<ConsoleEntry>,
    pub total: u64,
    pub dropped: u64,
    pub last: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NetworkEntry {
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub start: f64,
    pub end: Option<f64>,
    pub duration_ms: Option<f64>,
    pub size: Option<f64>,
    pub error: Option<String>,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NetworkResult {
    pub entries: Vec<NetworkEntry>,
    pub total: u64,
    pub inflight: u64,
    pub dropped: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DialogRecord {
    pub kind: String,
    pub message: String,
    pub default: Option<String>,
    pub mode: DialogPolicy,
    pub result: Value,
    pub t: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DialogsResult {
    pub policy: DialogPolicy,
    pub prompt_text: Option<String>,
    pub history: Vec<DialogRecord>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HighlightResult {
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub rect: Option<Rect>,
    #[serde(default)]
    pub cleared: bool,
}

#[derive(Deserialize)]
struct Envelope {
    ok: bool,
    #[serde(default)]
    value: Value,
    error: Option<EngineError>,
}

pub fn parse_value(raw: &str) -> Result<Value, EngineError> {
    let envelope: Envelope = serde_json::from_str(raw).map_err(|error| EngineError::bridge(format!("malformed agent reply: {error}")))?;
    if envelope.ok {
        return Ok(envelope.value);
    }
    Err(envelope.error.unwrap_or_else(|| EngineError::new(ErrorCode::Internal, "agent reported failure without an error")))
}

pub fn parse_reply<T: DeserializeOwned>(raw: &str) -> Result<T, EngineError> {
    let value = parse_value(raw)?;
    serde_json::from_value(value).map_err(|error| EngineError::bridge(format!("unexpected agent result shape: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ok(value: Value) -> String {
        json!({ "ok": true, "value": value }).to_string()
    }

    #[test]
    fn errors_come_back_typed() {
        let raw = r#"{"ok":false,"error":{"code":"covered","message":"covered by e40 dialog \"Cookies\""}}"#;
        let error = parse_value(raw).unwrap_err();
        assert_eq!(error.code, ErrorCode::Covered);
        assert_eq!(error.message, "covered by e40 dialog \"Cookies\"");
        let unknown = parse_value(r#"{"ok":false,"error":{"code":"stale_ref","message":"x"}}"#).unwrap_err();
        assert_eq!(unknown.code, ErrorCode::Other("stale_ref".into()));
        assert_eq!(parse_value(r#"{"ok":false}"#).unwrap_err().code, ErrorCode::Internal);
    }

    #[test]
    fn malformed_replies_are_bridge_errors() {
        assert_eq!(parse_value("not json").unwrap_err().code, ErrorCode::Bridge);
        assert_eq!(parse_value("{\"value\":1}").unwrap_err().code, ErrorCode::Bridge);
        let wrong: Result<SnapshotResult, _> = parse_reply(&ok(json!({ "id": "x" })));
        assert_eq!(wrong.unwrap_err().code, ErrorCode::Bridge);
    }

    #[test]
    fn snapshot_and_find_results_parse() {
        let snapshot: SnapshotResult = parse_reply(&ok(json!({
            "id": 4, "text": "# s4 diff from s3 (no changes)", "url": "https://a.test/", "title": "A",
            "refs": 2, "lines": 1, "truncated": false, "diff": true, "base": 3
        })))
        .unwrap();
        assert_eq!((snapshot.id, snapshot.diff, snapshot.base), (4, true, Some(3)));
        let found: FindResult =
            parse_reply(&ok(json!({ "matches": [{ "ref": "e7", "line": "button \"Go\" [e7]" }], "total": 3 }))).unwrap();
        assert_eq!(found.matches[0].reference, "e7");
        assert_eq!(found.total, 3);
    }

    #[test]
    fn pointer_results_parse_with_and_without_native_geometry() {
        let plain: PointerResult = parse_reply(&ok(json!({ "ref": "e1", "point": { "x": 10.5, "y": 20.0 } }))).unwrap();
        assert_eq!(plain.point, Point { x: 10.5, y: 20.0 });
        assert!(plain.rect.is_none());
        let native: PointerResult = parse_reply(&ok(json!({
            "ref": "e1", "point": { "x": 1, "y": 2 }, "rect": { "x": 0, "y": 0, "width": 4, "height": 4 },
            "dpr": 2, "scroll": { "x": 0, "y": 300 }, "viewport": { "width": 1280, "height": 720 }
        })))
        .unwrap();
        assert_eq!(native.dpr, Some(2.0));
        assert_eq!(native.viewport, Some(Size { width: 1280.0, height: 720.0 }));
    }

    #[test]
    fn extraction_results_parse() {
        let tables: TablesResult =
            parse_reply(&ok(json!({ "tables": [{ "ref": "e3", "caption": null, "headers": ["a"], "rows": [["1"]], "total_rows": 1 }] })))
                .unwrap();
        assert_eq!(tables.tables[0].rows, vec![vec!["1".to_string()]]);
        let fields: FieldsResult = parse_reply(&ok(json!({ "records": [{ "title": "x", "price": 3 }], "total": 1 }))).unwrap();
        assert_eq!(fields.records.unwrap()[0]["price"], json!(3));
        let meta: MetaResult = parse_reply(&ok(json!({
            "title": "T", "url": "https://a.test/", "lang": "en", "description": null, "canonical": null,
            "meta": { "og:title": "T" }, "json_ld": [{ "@type": "Article" }], "feeds": []
        })))
        .unwrap();
        assert_eq!(meta.meta["og:title"], "T");
        let forms: FormsResult = parse_reply(&ok(json!({ "forms": [{
            "ref": "e1", "name": "Sign in", "action": "/s", "method": "post",
            "fields": [{ "ref": "e2", "type": "email", "name": "email", "id": "email", "label": "Email", "autocomplete": "username",
                "placeholder": null, "required": true, "disabled": false, "visible": true, "value": "" }],
            "submit": [{ "ref": "e3", "name": "Sign in", "disabled": false }]
        }] })))
        .unwrap();
        assert_eq!(forms.forms[0].fields[0].kind, "email");
        assert!(forms.forms[0].fields[0].options.is_empty());
    }

    #[test]
    fn telemetry_results_parse() {
        let network: NetworkResult = parse_reply(&ok(json!({ "entries": [{
            "id": 3, "type": "fetch", "method": "POST", "url": "https://api.test/x", "status": 201, "start": 1.0, "end": 9.5,
            "duration_ms": 8.5, "size": 12, "error": null, "pending": false
        }], "total": 1, "inflight": 0, "dropped": 0 })))
        .unwrap();
        assert_eq!((network.entries[0].kind.as_str(), network.entries[0].status), ("fetch", Some(201)));
        let dialogs: DialogsResult = parse_reply(&ok(json!({ "policy": "accept", "prompt_text": null, "history": [
            { "kind": "confirm", "message": "Sure?", "default": null, "mode": "accept", "result": true, "t": 5 }
        ] })))
        .unwrap();
        assert_eq!(dialogs.policy, DialogPolicy::Accept);
        assert_eq!(dialogs.history[0].result, json!(true));
        let fill: FormFillResult = parse_reply(&ok(json!({ "results": [
            { "key": "email", "ref": "e2", "status": "filled" },
            { "key": "x", "status": "error", "code": "not_visible", "message": "hidden" }
        ], "missing_required": [], "submit": "e3" })))
        .unwrap();
        assert_eq!(fill.results[1].code, Some(ErrorCode::NotVisible));
        assert_eq!(fill.results[0].status, FillStatus::Filled);
    }
}
