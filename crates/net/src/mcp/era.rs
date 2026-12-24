use serde_json::{Value, json};

use super::{
    LEGACY_HTTP_DEFAULT_VERSION, LEGACY_VERSIONS, META_CLIENT_CAPABILITIES, META_CLIENT_INFO, META_PROTOCOL_VERSION, MODERN_VERSIONS,
    header_mismatch, unsupported_version,
};
use crate::jsonrpc::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Era {
    Modern,
    Legacy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Protocol {
    pub era: Era,
    pub version: String,
    pub client_capabilities: Value,
    pub client_info: Option<Value>,
}

impl Protocol {
    pub fn modern(version: &str, client_capabilities: Value) -> Self {
        Self { era: Era::Modern, version: version.to_owned(), client_capabilities, client_info: None }
    }

    pub fn legacy(version: &str) -> Self {
        Self { era: Era::Legacy, version: version.to_owned(), client_capabilities: json!({}), client_info: None }
    }

    pub fn is_modern(&self) -> bool {
        self.era == Era::Modern
    }

    pub fn supports_structured_content(&self) -> bool {
        self.version != "2025-03-26"
    }
}

pub(crate) fn negotiate_legacy(requested: Option<&str>) -> &'static str {
    requested.and_then(|r| LEGACY_VERSIONS.iter().find(|v| **v == r)).copied().unwrap_or(LEGACY_VERSIONS[0])
}

pub(crate) fn from_meta(params: &Value) -> Result<Option<Protocol>, Error> {
    let meta = params.get("_meta");
    let Some(raw) = meta.and_then(|m| m.get(META_PROTOCOL_VERSION)) else { return Ok(None) };
    let version = raw.as_str().ok_or_else(|| Error::invalid_params(format!("_meta {META_PROTOCOL_VERSION} must be a string")))?;
    let client_info = meta.and_then(|m| m.get(META_CLIENT_INFO)).cloned();
    let capabilities = meta.and_then(|m| m.get(META_CLIENT_CAPABILITIES));
    if MODERN_VERSIONS.contains(&version) {
        let capabilities = match capabilities {
            Some(Value::Object(caps)) => Value::Object(caps.clone()),
            Some(_) => return Err(Error::invalid_params(format!("_meta {META_CLIENT_CAPABILITIES} must be an object"))),
            None => return Err(Error::invalid_params(format!("_meta {META_CLIENT_CAPABILITIES} is required"))),
        };
        return Ok(Some(Protocol { client_info, ..Protocol::modern(version, capabilities) }));
    }
    if LEGACY_VERSIONS.contains(&version) {
        let mut protocol = Protocol::legacy(version);
        if let Some(caps) = capabilities.filter(|c| c.is_object()) {
            protocol.client_capabilities = caps.clone();
        }
        protocol.client_info = client_info;
        return Ok(Some(protocol));
    }
    Err(unsupported_version(version))
}

fn missing_meta() -> Error {
    Error::invalid_params(format!("_meta {META_PROTOCOL_VERSION} is required"))
}

pub(crate) fn resolve_stream(negotiated: Option<&Protocol>, method: &str, params: &Value) -> Result<Protocol, Error> {
    if let Some(protocol) = from_meta(params)? {
        return Ok(protocol);
    }
    if let Some(protocol) = negotiated {
        return Ok(protocol.clone());
    }
    if method == "ping" {
        return Ok(Protocol::legacy(LEGACY_VERSIONS[0]));
    }
    Err(missing_meta())
}

pub(crate) fn resolve_http(header_version: Option<&str>, params: &Value) -> Result<Protocol, Error> {
    if let Some(protocol) = from_meta(params)? {
        return Ok(protocol);
    }
    match header_version.map(str::trim) {
        None => Ok(Protocol::legacy(LEGACY_HTTP_DEFAULT_VERSION)),
        Some(v) if LEGACY_VERSIONS.contains(&v) => Ok(Protocol::legacy(v)),
        Some(v) if MODERN_VERSIONS.contains(&v) => Err(missing_meta()),
        Some(v) => Err(unsupported_version(v)),
    }
}

const SENTINEL_PREFIX: &str = "=?base64?";
const SENTINEL_SUFFIX: &str = "?=";

fn is_sentinel(value: &str) -> bool {
    value.len() >= SENTINEL_PREFIX.len() + SENTINEL_SUFFIX.len() && value.starts_with(SENTINEL_PREFIX) && value.ends_with(SENTINEL_SUFFIX)
}

fn header_safe(value: &str) -> bool {
    value.bytes().all(|b| b == b'\t' || (0x20..=0x7e).contains(&b))
}

pub fn encode_header_value(value: &str) -> String {
    let padded = value.starts_with([' ', '\t']) || value.ends_with([' ', '\t']);
    if header_safe(value) && !padded && !is_sentinel(value) {
        return value.to_owned();
    }
    format!("{SENTINEL_PREFIX}{}{SENTINEL_SUFFIX}", orbweave_sys::base64::encode(value.as_bytes()))
}

pub fn decode_header_value(value: &str) -> Option<String> {
    if is_sentinel(value) {
        let inner = &value[SENTINEL_PREFIX.len()..value.len() - SENTINEL_SUFFIX.len()];
        let bytes = orbweave_sys::base64::decode(inner).ok()?;
        return String::from_utf8(bytes).ok();
    }
    header_safe(value).then(|| value.to_owned())
}

pub(crate) struct HttpMeta<'a> {
    pub protocol_version: Option<&'a str>,
    pub method: Option<&'a str>,
    pub name: Option<&'a str>,
}

pub(crate) fn validate_http_headers(headers: &HttpMeta<'_>, method: &str, params: &Value, protocol: &Protocol) -> Result<(), Error> {
    if !protocol.is_modern() {
        return Ok(());
    }
    match headers.protocol_version.map(str::trim) {
        None => return Err(header_mismatch("MCP-Protocol-Version header is required")),
        Some(v) if v != protocol.version => return Err(header_mismatch("MCP-Protocol-Version does not match _meta")),
        Some(_) => {}
    }
    match headers.method {
        None => return Err(header_mismatch("Mcp-Method header is required")),
        Some(m) if m != method => return Err(header_mismatch("Mcp-Method does not match the body method")),
        Some(_) => {}
    }
    let body_name = match method {
        "tools/call" | "prompts/get" => params.get("name"),
        "resources/read" => params.get("uri"),
        _ => return Ok(()),
    };
    let Some(body_name) = body_name.and_then(Value::as_str) else { return Ok(()) };
    let Some(raw) = headers.name else { return Err(header_mismatch("Mcp-Name header is required")) };
    match decode_header_value(raw) {
        Some(decoded) if decoded == body_name => Ok(()),
        Some(_) => Err(header_mismatch("Mcp-Name does not match the body")),
        None => Err(header_mismatch("Mcp-Name has an invalid encoding")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsonrpc::INVALID_PARAMS;
    use crate::mcp::{HEADER_MISMATCH, UNSUPPORTED_PROTOCOL_VERSION};

    fn modern_params() -> Value {
        json!({ "_meta": { META_PROTOCOL_VERSION: "2026-07-28", META_CLIENT_CAPABILITIES: {}, META_CLIENT_INFO: { "name": "c" } } })
    }

    #[test]
    fn meta_selects_modern_era() {
        let p = from_meta(&modern_params()).unwrap().unwrap();
        assert_eq!(p.era, Era::Modern);
        assert_eq!(p.client_info, Some(json!({ "name": "c" })));
    }

    #[test]
    fn meta_requires_capabilities_for_modern() {
        let params = json!({ "_meta": { META_PROTOCOL_VERSION: "2026-07-28" } });
        assert_eq!(from_meta(&params).unwrap_err().code, INVALID_PARAMS);
        let params = json!({ "_meta": { META_PROTOCOL_VERSION: "2026-07-28", META_CLIENT_CAPABILITIES: [] } });
        assert_eq!(from_meta(&params).unwrap_err().code, INVALID_PARAMS);
        let params = json!({ "_meta": { META_PROTOCOL_VERSION: 5 } });
        assert_eq!(from_meta(&params).unwrap_err().code, INVALID_PARAMS);
    }

    #[test]
    fn unknown_versions_are_rejected_with_supported_list() {
        let params = json!({ "_meta": { META_PROTOCOL_VERSION: "1999-01-01", META_CLIENT_CAPABILITIES: {} } });
        let error = from_meta(&params).unwrap_err();
        assert_eq!(error.code, UNSUPPORTED_PROTOCOL_VERSION);
        let data = error.data.unwrap();
        assert_eq!(data["requested"], "1999-01-01");
        assert_eq!(data["supported"][0], "2026-07-28");
    }

    #[test]
    fn legacy_versions_in_meta_are_legacy() {
        let params = json!({ "_meta": { META_PROTOCOL_VERSION: "2025-06-18" } });
        assert_eq!(from_meta(&params).unwrap().unwrap(), Protocol::legacy("2025-06-18"));
    }

    #[test]
    fn http_resolution_table() {
        assert_eq!(resolve_http(None, &json!({})).unwrap(), Protocol::legacy("2025-03-26"));
        assert_eq!(resolve_http(Some("2025-11-25"), &json!({})).unwrap(), Protocol::legacy("2025-11-25"));
        assert_eq!(resolve_http(Some("2026-07-28"), &json!({})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(resolve_http(Some("2000-01-01"), &json!({})).unwrap_err().code, UNSUPPORTED_PROTOCOL_VERSION);
        assert!(resolve_http(None, &modern_params()).unwrap().is_modern());
    }

    #[test]
    fn stream_resolution_table() {
        assert_eq!(resolve_stream(None, "tools/list", &json!({})).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(resolve_stream(None, "ping", &json!({})).unwrap().era, Era::Legacy);
        let negotiated = Protocol::legacy("2025-06-18");
        assert_eq!(resolve_stream(Some(&negotiated), "tools/list", &json!({})).unwrap(), negotiated);
        assert!(resolve_stream(Some(&negotiated), "tools/list", &modern_params()).unwrap().is_modern());
    }

    #[test]
    fn negotiation_falls_back_to_newest_legacy() {
        assert_eq!(negotiate_legacy(Some("2025-06-18")), "2025-06-18");
        assert_eq!(negotiate_legacy(Some("2026-07-28")), "2025-11-25");
        assert_eq!(negotiate_legacy(None), "2025-11-25");
    }

    #[test]
    fn header_value_codec_matches_spec_examples() {
        assert_eq!(encode_header_value("us-west1"), "us-west1");
        assert_eq!(encode_header_value("Hello, 世界"), "=?base64?SGVsbG8sIOS4lueVjA==?=");
        assert_eq!(encode_header_value(" padded "), "=?base64?IHBhZGRlZCA=?=");
        assert_eq!(encode_header_value("line1\nline2"), "=?base64?bGluZTEKbGluZTI=?=");
        assert_eq!(encode_header_value("=?base64?literal?="), "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?=");
        for v in ["us-west1", "Hello, 世界", " padded ", "line1\nline2", "=?base64?literal?="] {
            assert_eq!(decode_header_value(&encode_header_value(v)).as_deref(), Some(v));
        }
        assert_eq!(decode_header_value("=?base64?!!!?="), None);
        assert_eq!(decode_header_value("=?BASE64?SGk=?="), Some("=?BASE64?SGk=?=".into()));
    }

    fn meta<'a>(pv: Option<&'a str>, method: Option<&'a str>, name: Option<&'a str>) -> HttpMeta<'a> {
        HttpMeta { protocol_version: pv, method, name }
    }

    #[test]
    fn modern_http_headers_must_match_body() {
        let p = Protocol::modern("2026-07-28", json!({}));
        let params = json!({ "name": "tab_open" });
        let ok = meta(Some("2026-07-28"), Some("tools/call"), Some("tab_open"));
        assert!(validate_http_headers(&ok, "tools/call", &params, &p).is_ok());
        let cases = [
            meta(None, Some("tools/call"), Some("tab_open")),
            meta(Some("2025-11-25"), Some("tools/call"), Some("tab_open")),
            meta(Some("2026-07-28"), None, Some("tab_open")),
            meta(Some("2026-07-28"), Some("tools/list"), Some("tab_open")),
            meta(Some("2026-07-28"), Some("tools/call"), None),
            meta(Some("2026-07-28"), Some("tools/call"), Some("tab_close")),
        ];
        for case in cases {
            assert_eq!(validate_http_headers(&case, "tools/call", &params, &p).unwrap_err().code, HEADER_MISMATCH);
        }
        let encoded = encode_header_value("名前");
        let unicode = meta(Some("2026-07-28"), Some("tools/call"), Some(&encoded));
        assert!(validate_http_headers(&unicode, "tools/call", &json!({ "name": "名前" }), &p).is_ok());
        let read = meta(Some("2026-07-28"), Some("resources/read"), Some("orbweave://tabs"));
        assert!(validate_http_headers(&read, "resources/read", &json!({ "uri": "orbweave://tabs" }), &p).is_ok());
        let list = meta(Some("2026-07-28"), Some("tools/list"), None);
        assert!(validate_http_headers(&list, "tools/list", &json!({}), &p).is_ok());
    }

    #[test]
    fn legacy_http_skips_header_validation() {
        let p = Protocol::legacy("2025-06-18");
        assert!(validate_http_headers(&meta(None, None, None), "tools/call", &json!({ "name": "x" }), &p).is_ok());
    }
}
