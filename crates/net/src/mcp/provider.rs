use std::fmt;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use super::era::Protocol;
use crate::cancel::CancelFlag;
use crate::jsonrpc::{Error, Id};
use crate::sync::lock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Stream,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub transport: Transport,
    pub peer: Option<String>,
    pub principal: Option<String>,
}

impl Caller {
    pub fn stream(principal: Option<&str>) -> Self {
        Self { transport: Transport::Stream, peer: None, principal: principal.map(str::to_owned) }
    }

    pub fn http(peer: Option<String>) -> Self {
        Self { transport: Transport::Http, peer, principal: None }
    }
}

type Emitter = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Clone, Default)]
pub struct ProgressSink {
    token: Option<Value>,
    emit: Option<Emitter>,
    cancel: Option<CancelFlag>,
    last: Arc<Mutex<Option<f64>>>,
}

impl fmt::Debug for ProgressSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgressSink").field("token", &self.token).field("enabled", &self.is_enabled()).finish()
    }
}

impl ProgressSink {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn new(token: Option<Value>, cancel: CancelFlag, emit: impl Fn(Value) + Send + Sync + 'static) -> Self {
        Self { token, emit: Some(Arc::new(emit)), cancel: Some(cancel), last: Arc::default() }
    }

    pub fn is_enabled(&self) -> bool {
        self.token.is_some() && self.emit.is_some()
    }

    pub fn report(&self, progress: f64, total: Option<f64>, message: Option<&str>) -> bool {
        let (Some(token), Some(emit)) = (&self.token, &self.emit) else { return false };
        if !progress.is_finite() || self.cancel.as_ref().is_some_and(CancelFlag::is_cancelled) {
            return false;
        }
        {
            let mut last = lock(&self.last);
            if last.is_some_and(|l| progress <= l) {
                return false;
            }
            *last = Some(progress);
        }
        let mut params = Map::new();
        params.insert("progressToken".into(), token.clone());
        params.insert("progress".into(), json!(progress));
        if let Some(total) = total.filter(|t| t.is_finite()) {
            params.insert("total".into(), json!(total));
        }
        if let Some(message) = message {
            params.insert("message".into(), json!(message));
        }
        emit(json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": params }));
        true
    }
}

#[derive(Debug, Clone)]
pub struct CallContext {
    pub caller: Caller,
    pub protocol: Protocol,
    pub request_id: Id,
    pub cancel: CancelFlag,
    pub progress: ProgressSink,
}

impl CallContext {
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(String),
    Image { data: Vec<u8>, mime_type: String },
    Raw(Value),
}

impl Content {
    pub fn to_value(&self) -> Value {
        match self {
            Content::Text(text) => json!({ "type": "text", "text": text }),
            Content::Image { data, mime_type } => {
                json!({ "type": "image", "data": orbweave_sys::base64::encode(data), "mimeType": mime_type })
            }
            Content::Raw(value) => value.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolResult {
    pub content: Vec<Content>,
    pub structured: Option<Value>,
    pub is_error: bool,
}

impl ToolResult {
    pub fn text(text: impl Into<String>) -> Self {
        Self { content: vec![Content::Text(text.into())], ..Self::default() }
    }

    pub fn json(value: Value) -> Self {
        let text = serde_json::to_string(&value).unwrap_or_default();
        Self { content: vec![Content::Text(text)], structured: Some(value), is_error: false }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self { content: vec![Content::Text(message.into())], structured: None, is_error: true }
    }

    pub fn with_image(mut self, data: Vec<u8>, mime_type: &str) -> Self {
        self.content.push(Content::Image { data, mime_type: mime_type.to_owned() });
        self
    }

    pub fn with_png(self, png: Vec<u8>) -> Self {
        self.with_image(png, "image/png")
    }

    pub fn with_content(mut self, content: Content) -> Self {
        self.content.push(content);
        self
    }

    pub(crate) fn to_value(&self, include_structured: bool) -> Value {
        let mut obj = Map::new();
        obj.insert("content".into(), Value::Array(self.content.iter().map(Content::to_value).collect()));
        if include_structured && let Some(structured) = &self.structured {
            obj.insert("structuredContent".into(), structured.clone());
        }
        obj.insert("isError".into(), json!(self.is_error));
        Value::Object(obj)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    NotFound,
    Cancelled,
    Rpc(Error),
}

impl From<Error> for CallError {
    fn from(e: Error) -> Self {
        CallError::Rpc(e)
    }
}

pub trait ToolProvider: Send + Sync + 'static {
    fn tools(&self, caller: &Caller) -> Vec<Value>;
    fn call(&self, name: &str, arguments: Value, context: &CallContext) -> Result<ToolResult, CallError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheScope {
    Public,
    Private,
}

impl CacheScope {
    pub fn as_str(self) -> &'static str {
        match self {
            CacheScope::Public => "public",
            CacheScope::Private => "private",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheHint {
    pub ttl_ms: u64,
    pub scope: CacheScope,
}

impl CacheHint {
    pub fn public(ttl_ms: u64) -> Self {
        Self { ttl_ms, scope: CacheScope::Public }
    }

    pub fn private(ttl_ms: u64) -> Self {
        Self { ttl_ms, scope: CacheScope::Private }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceRead {
    pub contents: Vec<Value>,
    pub cache: CacheHint,
}

impl ResourceRead {
    pub fn text(uri: &str, mime_type: &str, text: &str, cache: CacheHint) -> Self {
        Self { contents: vec![json!({ "uri": uri, "mimeType": mime_type, "text": text })], cache }
    }

    pub fn blob(uri: &str, mime_type: &str, data: &[u8], cache: CacheHint) -> Self {
        Self { contents: vec![json!({ "uri": uri, "mimeType": mime_type, "blob": orbweave_sys::base64::encode(data) })], cache }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResourceError {
    NotFound,
    Cancelled,
    Rpc(Error),
}

pub trait ResourceProvider: Send + Sync + 'static {
    fn resources(&self, caller: &Caller) -> Vec<Value>;

    fn templates(&self, _caller: &Caller) -> Vec<Value> {
        Vec::new()
    }

    fn read(&self, uri: &str, context: &CallContext) -> Result<ResourceRead, ResourceError>;

    fn list_cache(&self) -> CacheHint {
        CacheHint::private(0)
    }
}

pub trait PromptProvider: Send + Sync + 'static {
    fn prompts(&self, caller: &Caller) -> Vec<Value>;
    fn get(&self, name: &str, arguments: Value, context: &CallContext) -> Result<Value, CallError>;
}

pub trait VendorHandler: Send + Sync + 'static {
    fn prefix(&self) -> &str;
    fn handle(&self, method: &str, params: Value, context: &CallContext) -> Result<Value, CallError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_results_serialize_with_text_images_and_structure() {
        let result = ToolResult::json(json!({ "ok": true })).with_png(vec![0x89, b'P', b'N', b'G']);
        let v = result.to_value(true);
        assert_eq!(v["content"][0], json!({ "type": "text", "text": "{\"ok\":true}" }));
        assert_eq!(v["content"][1], json!({ "type": "image", "data": "iVBORw==", "mimeType": "image/png" }));
        assert_eq!(v["structuredContent"], json!({ "ok": true }));
        assert_eq!(v["isError"], false);
        assert!(result.to_value(false).get("structuredContent").is_none());
        let err = ToolResult::error("/quality must be <= 100").to_value(true);
        assert_eq!(err["isError"], true);
        assert!(err.get("structuredContent").is_none());
    }

    #[test]
    fn progress_is_strictly_increasing_and_respects_cancel() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = Arc::clone(&seen);
        let cancel = CancelFlag::new();
        let sink = ProgressSink::new(Some(json!("tok")), cancel.clone(), move |v| lock(&sink_seen).push(v));
        assert!(sink.report(1.0, Some(10.0), Some("one")));
        assert!(!sink.report(1.0, None, None));
        assert!(!sink.report(0.5, None, None));
        assert!(sink.report(2.0, None, None));
        cancel.cancel();
        assert!(!sink.report(3.0, None, None));
        let seen = lock(&seen);
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0]["params"], json!({ "progressToken": "tok", "progress": 1.0, "total": 10.0, "message": "one" }));
        assert!(!ProgressSink::disabled().report(1.0, None, None));
        let tokenless = ProgressSink::new(None, CancelFlag::new(), |_| {});
        assert!(!tokenless.is_enabled());
    }
}
