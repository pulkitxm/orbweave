mod era;
mod hub;
mod provider;
mod server;
mod stream;
mod streamable;

use serde_json::{Value, json};

use crate::jsonrpc::Error;

pub use era::{Era, Protocol, decode_header_value, encode_header_value};
pub use provider::{
    CacheHint, CacheScope, CallContext, CallError, Caller, Content, ProgressSink, PromptProvider, ResourceError, ResourceProvider,
    ResourceRead, ToolProvider, ToolResult, Transport, VendorHandler,
};
pub use server::{Server, ServerInfo};

pub const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
pub const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
pub const LEGACY_HTTP_DEFAULT_VERSION: &str = "2025-03-26";

pub const HEADER_MISMATCH: i64 = -32020;
pub const MISSING_REQUIRED_CLIENT_CAPABILITY: i64 = -32021;
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
pub const LEGACY_RESOURCE_NOT_FOUND: i64 = -32002;

pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
pub const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
pub const META_CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
pub const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
pub const META_SUBSCRIPTION_ID: &str = "io.modelcontextprotocol/subscriptionId";

pub const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;

pub fn supported_versions() -> Vec<&'static str> {
    MODERN_VERSIONS.iter().chain(LEGACY_VERSIONS).copied().collect()
}

pub fn unsupported_version(requested: &str) -> Error {
    Error::new(UNSUPPORTED_PROTOCOL_VERSION, "Unsupported protocol version")
        .with_data(json!({ "supported": supported_versions(), "requested": requested }))
}

pub fn missing_client_capability(required: Value) -> Error {
    Error::new(MISSING_REQUIRED_CLIENT_CAPABILITY, "Missing required client capability")
        .with_data(json!({ "requiredCapabilities": required }))
}

pub fn header_mismatch(detail: &str) -> Error {
    Error::new(HEADER_MISMATCH, format!("Header mismatch: {detail}"))
}
