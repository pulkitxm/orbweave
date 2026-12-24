use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{EngineError, ErrorCode};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nth: Option<u32>,
}

impl Target {
    pub fn reference(reference: impl Into<String>) -> Self {
        Target { reference: Some(reference.into()), ..Target::default() }
    }

    pub fn selector(selector: impl Into<String>) -> Self {
        Target { selector: Some(selector.into()), ..Target::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.reference.is_none() && self.selector.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Modifier {
    Shift,
    Control,
    Alt,
    Meta,
    ControlOrMeta,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapshotArgs {
    #[serde(flatten)]
    pub root: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interactive: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all_refs: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_depth: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_from: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FindArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointerArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<MouseButton>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<Modifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FillArgs {
    #[serde(flatten)]
    pub target: Target,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TypeArgs {
    #[serde(flatten)]
    pub target: Target,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PressArgs {
    #[serde(flatten)]
    pub target: Target,
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SelectArgs {
    #[serde(flatten)]
    pub target: Target,
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollTo {
    Top,
    Bottom,
    Left,
    Right,
    IntoView,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dx: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dy: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<ScrollTo>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UploadFile {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    pub base64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UploadArgs {
    #[serde(flatten)]
    pub target: Target,
    pub files: Vec<UploadFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DragStrategy {
    Auto,
    Html5,
    Pointer,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DragArgs {
    pub from: Target,
    pub to: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy: Option<DragStrategy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementState {
    Attached,
    Detached,
    Visible,
    Hidden,
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoadState {
    DomContentLoaded,
    Load,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaitArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<ElementState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_gone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<LoadState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network_idle: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractKind {
    Text,
    #[default]
    Markdown,
    Links,
    Tables,
    Forms,
    Meta,
    Fields,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtractArgs {
    #[serde(flatten)]
    pub root: Target,
    pub kind: ExtractKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readability: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_chars: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rows: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json_ld: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EvalArgs {
    pub body: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub args: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RectArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_into_view: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleLevel {
    Debug,
    Log,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsoleArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<ConsoleLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogPolicy {
    #[default]
    Native,
    Accept,
    Dismiss,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DialogArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<DialogPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormsArgs {
    #[serde(flatten)]
    pub root: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlightArgs {
    #[serde(flatten)]
    pub target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", content = "args", rename_all = "snake_case")]
pub enum Request {
    Snapshot(SnapshotArgs),
    Find(FindArgs),
    Click(PointerArgs),
    Dblclick(PointerArgs),
    Hover(PointerArgs),
    Focus(TargetArgs),
    Fill(FillArgs),
    Type(TypeArgs),
    Clear(TargetArgs),
    Press(PressArgs),
    Select(SelectArgs),
    Check(CheckArgs),
    Uncheck(CheckArgs),
    Scroll(ScrollArgs),
    Upload(UploadArgs),
    Drag(DragArgs),
    Wait(WaitArgs),
    Extract(ExtractArgs),
    Eval(EvalArgs),
    Rect(RectArgs),
    Console(ConsoleArgs),
    Network(NetworkArgs),
    Dialogs(DialogArgs),
    Forms(FormsArgs),
    Highlight(HighlightArgs),
}

pub const OPS: [&str; 25] = [
    "snapshot",
    "find",
    "click",
    "dblclick",
    "hover",
    "focus",
    "fill",
    "type",
    "clear",
    "press",
    "select",
    "check",
    "uncheck",
    "scroll",
    "upload",
    "drag",
    "wait",
    "extract",
    "eval",
    "rect",
    "console",
    "network",
    "dialogs",
    "forms",
    "highlight",
];

impl Request {
    pub fn op(&self) -> &'static str {
        match self {
            Request::Snapshot(_) => "snapshot",
            Request::Find(_) => "find",
            Request::Click(_) => "click",
            Request::Dblclick(_) => "dblclick",
            Request::Hover(_) => "hover",
            Request::Focus(_) => "focus",
            Request::Fill(_) => "fill",
            Request::Type(_) => "type",
            Request::Clear(_) => "clear",
            Request::Press(_) => "press",
            Request::Select(_) => "select",
            Request::Check(_) => "check",
            Request::Uncheck(_) => "uncheck",
            Request::Scroll(_) => "scroll",
            Request::Upload(_) => "upload",
            Request::Drag(_) => "drag",
            Request::Wait(_) => "wait",
            Request::Extract(_) => "extract",
            Request::Eval(_) => "eval",
            Request::Rect(_) => "rect",
            Request::Console(_) => "console",
            Request::Network(_) => "network",
            Request::Dialogs(_) => "dialogs",
            Request::Forms(_) => "forms",
            Request::Highlight(_) => "highlight",
        }
    }

    pub fn from_parts(op: &str, args: Value) -> Result<Request, EngineError> {
        if !OPS.contains(&op) {
            return Err(EngineError::new(ErrorCode::UnknownOp, format!("unknown op {op}")));
        }
        let args = if args.is_null() { Value::Object(Map::new()) } else { args };
        if !args.is_object() {
            return Err(EngineError::new(ErrorCode::InvalidArgs, format!("{op}: args must be an object")));
        }
        let mut envelope = Map::new();
        envelope.insert("op".into(), Value::String(op.into()));
        envelope.insert("args".into(), args);
        serde_json::from_value(Value::Object(envelope)).map_err(|error| EngineError::new(ErrorCode::InvalidArgs, format!("{op}: {error}")))
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_serialize_as_op_and_args() {
        let request = Request::Snapshot(SnapshotArgs { interactive: Some(true), diff_from: Some(3), ..SnapshotArgs::default() });
        assert_eq!(request.to_json(), json!({ "op": "snapshot", "args": { "interactive": true, "diff_from": 3 } }));
        let click = Request::Click(PointerArgs {
            target: Target::reference("e12"),
            button: Some(MouseButton::Right),
            modifiers: vec![Modifier::Shift, Modifier::ControlOrMeta],
            native: Some(true),
            ..PointerArgs::default()
        });
        assert_eq!(
            click.to_json(),
            json!({ "op": "click", "args": { "ref": "e12", "button": "right", "modifiers": ["Shift", "ControlOrMeta"], "native": true } })
        );
    }

    #[test]
    fn empty_options_are_omitted() {
        assert_eq!(Request::Console(ConsoleArgs::default()).to_json(), json!({ "op": "console", "args": {} }));
        assert_eq!(
            Request::Eval(EvalArgs { body: "return 1".into(), args: Value::Null }).to_json(),
            json!({ "op": "eval", "args": { "body": "return 1" } })
        );
    }

    #[test]
    fn every_variant_reports_a_listed_op() {
        let samples = [
            Request::Snapshot(SnapshotArgs::default()),
            Request::Find(FindArgs::default()),
            Request::Click(PointerArgs::default()),
            Request::Dblclick(PointerArgs::default()),
            Request::Hover(PointerArgs::default()),
            Request::Focus(TargetArgs::default()),
            Request::Fill(FillArgs::default()),
            Request::Type(TypeArgs::default()),
            Request::Clear(TargetArgs::default()),
            Request::Press(PressArgs::default()),
            Request::Select(SelectArgs::default()),
            Request::Check(CheckArgs::default()),
            Request::Uncheck(CheckArgs::default()),
            Request::Scroll(ScrollArgs::default()),
            Request::Upload(UploadArgs::default()),
            Request::Drag(DragArgs::default()),
            Request::Wait(WaitArgs::default()),
            Request::Extract(ExtractArgs::default()),
            Request::Eval(EvalArgs::default()),
            Request::Rect(RectArgs::default()),
            Request::Console(ConsoleArgs::default()),
            Request::Network(NetworkArgs::default()),
            Request::Dialogs(DialogArgs::default()),
            Request::Forms(FormsArgs::default()),
            Request::Highlight(HighlightArgs::default()),
        ];
        assert_eq!(samples.len(), OPS.len());
        for (sample, op) in samples.iter().zip(OPS) {
            assert_eq!(sample.op(), op);
            assert_eq!(sample.to_json()["op"], op);
            let back = Request::from_parts(op, sample.to_json()["args"].clone()).unwrap();
            assert_eq!(&back, sample);
        }
    }

    #[test]
    fn from_parts_validates_ops_and_args() {
        let fill = Request::from_parts("fill", json!({ "selector": "#email", "value": "ada@example.com" })).unwrap();
        assert_eq!(
            fill,
            Request::Fill(FillArgs { target: Target::selector("#email"), value: "ada@example.com".into(), ..FillArgs::default() })
        );
        let console = Request::from_parts("console", Value::Null).unwrap();
        assert_eq!(console, Request::Console(ConsoleArgs::default()));
        assert_eq!(Request::from_parts("explode", json!({})).unwrap_err().code, ErrorCode::UnknownOp);
        assert_eq!(Request::from_parts("fill", json!([1])).unwrap_err().code, ErrorCode::InvalidArgs);
        assert_eq!(Request::from_parts("fill", json!({ "selector": "#email" })).unwrap_err().code, ErrorCode::InvalidArgs);
        assert_eq!(Request::from_parts("drag", json!({ "from": { "ref": "e1" } })).unwrap_err().code, ErrorCode::InvalidArgs);
        let bad = Request::from_parts("click", json!({ "button": "sideways" })).unwrap_err();
        assert_eq!(bad.code, ErrorCode::InvalidArgs);
        assert!(bad.message.starts_with("click: "), "{}", bad.message);
    }

    #[test]
    fn enums_use_the_agent_spelling() {
        let wait =
            Request::Wait(WaitArgs { load: Some(LoadState::DomContentLoaded), state: Some(ElementState::Hidden), ..WaitArgs::default() });
        assert_eq!(wait.to_json()["args"], json!({ "load": "domcontentloaded", "state": "hidden" }));
        let extract = Request::Extract(ExtractArgs { kind: ExtractKind::Tables, ..ExtractArgs::default() });
        assert_eq!(extract.to_json()["args"], json!({ "kind": "tables" }));
        let scroll = Request::Scroll(ScrollArgs { to: Some(ScrollTo::IntoView), ..ScrollArgs::default() });
        assert_eq!(scroll.to_json()["args"], json!({ "to": "into_view" }));
        let drag = Request::Drag(DragArgs {
            from: Target::reference("e1"),
            to: Target::selector(".bin"),
            strategy: Some(DragStrategy::Html5),
            ..DragArgs::default()
        });
        assert_eq!(drag.to_json()["args"], json!({ "from": { "ref": "e1" }, "to": { "selector": ".bin" }, "strategy": "html5" }));
        let dialogs =
            Request::Dialogs(DialogArgs { policy: Some(DialogPolicy::Accept), prompt_text: Some("yes".into()), ..DialogArgs::default() });
        assert_eq!(dialogs.to_json()["args"], json!({ "policy": "accept", "prompt_text": "yes" }));
    }
}
