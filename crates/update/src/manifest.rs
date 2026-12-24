use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::time::Timestamp;
use crate::version::Version;

pub const SIGNED_PREFIX: &[u8] = b"orbweave-update-v1\n";
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;
pub const SCHEMA: u64 = 1;
pub const PRODUCT: &str = "orbweave";
pub const ARTIFACT_URL_PREFIX: &str = "https://github.com/pulkitxm/orbweave/releases/download/";
pub const MAX_BUILD: u64 = (1 << 53) - 1;
pub const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

pub type Key = (&'static str, [u8; 65]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Beta,
    Nightly,
}

impl Channel {
    pub const ALL: [Channel; 3] = [Channel::Stable, Channel::Beta, Channel::Nightly];
    pub const NAMES: &'static [&'static str] = &["stable", "beta", "nightly"];

    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
            Channel::Nightly => "nightly",
        }
    }

    pub fn parse(text: &str) -> Option<Channel> {
        Self::ALL.into_iter().find(|c| c.as_str() == text)
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Macos,
    Windows,
    Linux,
}

impl Os {
    pub fn as_str(self) -> &'static str {
        match self {
            Os::Macos => "macos",
            Os::Windows => "windows",
            Os::Linux => "linux",
        }
    }

    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Target {
    #[serde(rename = "macos-universal")]
    MacosUniversal,
    #[serde(rename = "windows-x64")]
    WindowsX64,
    #[serde(rename = "windows-arm64")]
    WindowsArm64,
    #[serde(rename = "linux-x64")]
    LinuxX64,
    #[serde(rename = "linux-arm64")]
    LinuxArm64,
}

impl Target {
    pub const ALL: [Target; 5] = [Target::MacosUniversal, Target::WindowsX64, Target::WindowsArm64, Target::LinuxX64, Target::LinuxArm64];
    pub const NAMES: &'static [&'static str] = &["macos-universal", "windows-x64", "windows-arm64", "linux-x64", "linux-arm64"];

    pub fn as_str(self) -> &'static str {
        match self {
            Target::MacosUniversal => "macos-universal",
            Target::WindowsX64 => "windows-x64",
            Target::WindowsArm64 => "windows-arm64",
            Target::LinuxX64 => "linux-x64",
            Target::LinuxArm64 => "linux-arm64",
        }
    }

    pub fn parse(text: &str) -> Option<Target> {
        Self::ALL.into_iter().find(|t| t.as_str() == text)
    }

    pub fn os(self) -> Os {
        match self {
            Target::MacosUniversal => Os::Macos,
            Target::WindowsX64 | Target::WindowsArm64 => Os::Windows,
            Target::LinuxX64 | Target::LinuxArm64 => Os::Linux,
        }
    }

    pub fn arch(self) -> &'static str {
        match self {
            Target::MacosUniversal => "universal",
            Target::WindowsX64 | Target::LinuxX64 => "x64",
            Target::WindowsArm64 | Target::LinuxArm64 => "arm64",
        }
    }

    pub fn current() -> Target {
        let arm = cfg!(target_arch = "aarch64");
        match Os::current() {
            Os::Macos => Target::MacosUniversal,
            Os::Windows if arm => Target::WindowsArm64,
            Os::Windows => Target::WindowsX64,
            Os::Linux if arm => Target::LinuxArm64,
            Os::Linux => Target::LinuxX64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    AppZip,
    Msi,
    Exe,
    Bin,
}

impl Kind {
    pub const NAMES: &'static [&'static str] = &["app_zip", "msi", "exe", "bin"];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::AppZip => "app_zip",
            Kind::Msi => "msi",
            Kind::Exe => "exe",
            Kind::Bin => "bin",
        }
    }

    pub fn parse(text: &str) -> Option<Kind> {
        [Kind::AppZip, Kind::Msi, Kind::Exe, Kind::Bin].into_iter().find(|k| k.as_str() == text)
    }

    pub fn default_for(os: Os) -> Kind {
        match os {
            Os::Macos => Kind::AppZip,
            Os::Windows => Kind::Msi,
            Os::Linux => Kind::Bin,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Artifact {
    pub target: Target,
    pub kind: Kind,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MinOs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macos: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linux: Option<String>,
}

impl MinOs {
    pub fn for_os(&self, os: Os) -> Option<&str> {
        match os {
            Os::Macos => self.macos.as_deref(),
            Os::Windows => self.windows.as_deref(),
            Os::Linux => self.linux.as_deref(),
        }
    }
}

pub fn dotted(text: &str) -> Option<Vec<u64>> {
    if text.is_empty() {
        return None;
    }
    text.split('.')
        .map(|part| if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) { None } else { part.parse().ok() })
        .collect()
}

pub fn compare_dotted(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    (0..len).map(|i| a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0))).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Payload {
    pub schema: u64,
    pub product: String,
    pub channel: Channel,
    pub version: String,
    pub build: u64,
    pub published_at: Timestamp,
    pub issued_at: Timestamp,
    pub expires_at: Timestamp,
    pub notes_url: String,
    pub critical: bool,
    pub rollout_percent: u8,
    pub minimum_supported_build: u64,
    pub min_os: MinOs,
    pub artifacts: Vec<Artifact>,
}

impl Payload {
    pub fn artifact(&self, target: Target, kind: Kind) -> Option<&Artifact> {
        self.artifacts.iter().find(|a| a.target == target && a.kind == kind)
    }

    pub fn semver(&self) -> Option<Version> {
        Version::parse(&self.version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub key_id: String,
    pub sig: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub payload: String,
    pub signatures: Vec<Signature>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    Oversize(usize),
    Envelope(String),
    BadSignature,
    Backend(String),
    UnsupportedSchema(Value),
    Field(&'static str, String),
}

impl VerifyError {
    pub fn code(&self) -> &'static str {
        match self {
            VerifyError::BadSignature | VerifyError::Backend(_) => "bad_signature",
            VerifyError::UnsupportedSchema(_) => "unsupported_schema",
            VerifyError::Oversize(_) | VerifyError::Envelope(_) | VerifyError::Field(..) => "malformed_manifest",
        }
    }
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VerifyError::Oversize(n) => write!(f, "the manifest is {n} bytes, over the {MAX_ENVELOPE_BYTES} byte limit"),
            VerifyError::Envelope(m) => write!(f, "the manifest envelope is malformed: {m}"),
            VerifyError::BadSignature => f.write_str("no embedded key signed this manifest"),
            VerifyError::Backend(m) => write!(f, "the signature could not be checked: {m}"),
            VerifyError::UnsupportedSchema(v) => write!(f, "manifest schema {v} is not supported"),
            VerifyError::Field(name, m) => write!(f, "manifest field {name}: {m}"),
        }
    }
}

impl std::error::Error for VerifyError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub payload: Payload,
    pub payload_bytes: Vec<u8>,
    pub key_id: String,
}

pub fn signed_message(payload: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(SIGNED_PREFIX.len() + payload.len());
    message.extend_from_slice(SIGNED_PREFIX);
    message.extend_from_slice(payload);
    message
}

type SignatureList = Vec<(String, String)>;

fn decode_envelope(bytes: &[u8]) -> Result<(Vec<u8>, SignatureList), VerifyError> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err(VerifyError::Oversize(bytes.len()));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| VerifyError::Envelope(e.to_string()))?;
    let object = value.as_object().ok_or_else(|| VerifyError::Envelope("not a JSON object".into()))?;
    let payload = object.get("payload").and_then(Value::as_str).ok_or_else(|| VerifyError::Envelope("payload is not a string".into()))?;
    let payload = orbweave_sys::base64::decode(payload).map_err(|_| VerifyError::Envelope("payload is not base64".into()))?;
    let signatures =
        object.get("signatures").and_then(Value::as_array).ok_or_else(|| VerifyError::Envelope("signatures is not a list".into()))?;
    let signatures = signatures
        .iter()
        .filter_map(|s| {
            let s = s.as_object()?;
            Some((s.get("key_id")?.as_str()?.to_string(), s.get("sig")?.as_str()?.to_string()))
        })
        .collect();
    Ok((payload, signatures))
}

pub fn verify_signatures(payload: &[u8], signatures: &[(String, String)], keys: &[Key]) -> Result<String, VerifyError> {
    let message = signed_message(payload);
    let mut backend_error = None;
    for (key_id, sig) in signatures {
        let Some((_, point)) = keys.iter().find(|(id, _)| id == key_id) else { continue };
        let Ok(raw) = orbweave_sys::base64::decode(sig) else { continue };
        let Ok(raw) = <[u8; 64]>::try_from(raw.as_slice()) else { continue };
        match orbweave_sys::sign::verify_p256(point, &message, &raw) {
            Ok(true) => return Ok(key_id.clone()),
            Ok(false) => {}
            Err(e) => backend_error = Some(e.to_string()),
        }
    }
    Err(backend_error.map(VerifyError::Backend).unwrap_or(VerifyError::BadSignature))
}

pub fn verify(bytes: &[u8], keys: &[Key]) -> Result<Verified, VerifyError> {
    let (payload_bytes, signatures) = decode_envelope(bytes)?;
    let key_id = verify_signatures(&payload_bytes, &signatures, keys)?;
    let payload = parse_payload(&payload_bytes)?;
    Ok(Verified { payload, payload_bytes, key_id })
}

fn field(name: &'static str, message: impl Into<String>) -> VerifyError {
    VerifyError::Field(name, message.into())
}

fn string<'a>(object: &'a Map<String, Value>, name: &'static str) -> Result<&'a str, VerifyError> {
    object.get(name).and_then(Value::as_str).ok_or_else(|| field(name, "must be a string"))
}

fn integer(object: &Map<String, Value>, name: &'static str) -> Result<u64, VerifyError> {
    object.get(name).and_then(Value::as_u64).ok_or_else(|| field(name, "must be a non-negative integer"))
}

fn timestamp(object: &Map<String, Value>, name: &'static str) -> Result<Timestamp, VerifyError> {
    let text = string(object, name)?;
    Timestamp::parse(text).ok_or_else(|| field(name, format!("{text:?} is not YYYY-MM-DDTHH:MM:SSZ")))
}

fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_release_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with('.')
        && segment.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

pub fn is_release_download(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(ARTIFACT_URL_PREFIX) else { return false };
    let mut segments = rest.split('/');
    matches!((segments.next(), segments.next(), segments.next()), (Some(tag), Some(file), None) if is_release_segment(tag) && is_release_segment(file))
}

fn parse_artifact(value: &Value) -> Result<Artifact, VerifyError> {
    let object = value.as_object().ok_or_else(|| field("artifacts", "every entry must be an object"))?;
    let target = string(object, "target")?;
    let target = Target::parse(target).ok_or_else(|| field("target", format!("{target:?} is not a known target")))?;
    let kind = string(object, "kind")?;
    let kind = Kind::parse(kind).ok_or_else(|| field("kind", format!("{kind:?} is not a known kind")))?;
    let url = string(object, "url")?;
    if !is_release_download(url) {
        return Err(field("url", format!("must be {ARTIFACT_URL_PREFIX}<tag>/<file>")));
    }
    let size = integer(object, "size")?;
    if !(1..=MAX_ARTIFACT_BYTES).contains(&size) {
        return Err(field("size", format!("must be 1 to {MAX_ARTIFACT_BYTES}")));
    }
    let sha256 = string(object, "sha256")?;
    if !is_lower_hex(sha256, 64) {
        return Err(field("sha256", "must be 64 lowercase hex characters"));
    }
    let signer = match object.get("signer") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(_) => return Err(field("signer", "must be a non-empty string when present")),
    };
    Ok(Artifact { target, kind, url: url.to_string(), size, sha256: sha256.to_string(), signer })
}

fn parse_min_os(value: Option<&Value>) -> Result<MinOs, VerifyError> {
    let Some(value) = value else { return Ok(MinOs::default()) };
    let object = value.as_object().ok_or_else(|| field("min_os", "must be an object"))?;
    let get = |key: &'static str| -> Result<Option<String>, VerifyError> {
        match object.get(key) {
            None => Ok(None),
            Some(Value::String(s)) if dotted(s).is_some() => Ok(Some(s.clone())),
            Some(_) => Err(field("min_os", format!("{key} must be a dotted numeric version"))),
        }
    };
    Ok(MinOs { macos: get("macos")?, windows: get("windows")?, linux: get("linux")? })
}

pub fn parse_payload(bytes: &[u8]) -> Result<Payload, VerifyError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| field("payload", format!("is not JSON: {e}")))?;
    let object = value.as_object().ok_or_else(|| field("payload", "must be a JSON object"))?;
    match object.get("schema") {
        Some(v) if v.as_u64() == Some(SCHEMA) => {}
        Some(v) => return Err(VerifyError::UnsupportedSchema(v.clone())),
        None => return Err(VerifyError::UnsupportedSchema(Value::Null)),
    }
    if string(object, "product")? != PRODUCT {
        return Err(field("product", format!("must be {PRODUCT}")));
    }
    let channel = string(object, "channel")?;
    let channel = Channel::parse(channel).ok_or_else(|| field("channel", format!("{channel:?} is not a channel")))?;
    let version = string(object, "version")?;
    if Version::parse(version).is_none() {
        return Err(field("version", format!("{version:?} is not a semver of at most 64 bytes")));
    }
    let build = integer(object, "build")?;
    if !(1..=MAX_BUILD).contains(&build) {
        return Err(field("build", "must be 1 to 2^53 - 1"));
    }
    let published_at = timestamp(object, "published_at")?;
    let issued_at = timestamp(object, "issued_at")?;
    let expires_at = timestamp(object, "expires_at")?;
    if issued_at >= expires_at {
        return Err(field("expires_at", "must be after issued_at"));
    }
    let notes_url = string(object, "notes_url")?;
    if !notes_url.starts_with("https://") || notes_url.len() <= "https://".len() {
        return Err(field("notes_url", "must be an https URL"));
    }
    let critical = object.get("critical").and_then(Value::as_bool).ok_or_else(|| field("critical", "must be a boolean"))?;
    let rollout = integer(object, "rollout_percent")?;
    if rollout > 100 {
        return Err(field("rollout_percent", "must be 0 to 100"));
    }
    let minimum_supported_build = integer(object, "minimum_supported_build")?;
    let min_os = parse_min_os(object.get("min_os"))?;
    let list = object.get("artifacts").and_then(Value::as_array).ok_or_else(|| field("artifacts", "must be a list"))?;
    let mut artifacts: Vec<Artifact> = Vec::with_capacity(list.len());
    for entry in list {
        let artifact = parse_artifact(entry)?;
        if artifacts.iter().any(|a| a.target == artifact.target && a.kind == artifact.kind) {
            return Err(field("artifacts", format!("{} {} is listed twice", artifact.target.as_str(), artifact.kind.as_str())));
        }
        artifacts.push(artifact);
    }
    Ok(Payload {
        schema: SCHEMA,
        product: PRODUCT.to_string(),
        channel,
        version: version.to_string(),
        build,
        published_at,
        issued_at,
        expires_at,
        notes_url: notes_url.to_string(),
        critical,
        rollout_percent: rollout as u8,
        minimum_supported_build,
        min_os,
        artifacts,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalError(pub String);

impl fmt::Display for CanonicalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not canonical JSON: {}", self.0)
    }
}

impl std::error::Error for CanonicalError {}

fn escape(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_canonical(out: &mut String, value: &Value) -> Result<(), CanonicalError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_u64() {
                out.push_str(&i.to_string());
            } else if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else {
                return Err(CanonicalError(format!("{n} is not an integer")));
            }
        }
        Value::String(s) => escape(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(out, item)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                escape(out, key);
                out.push(':');
                write_canonical(out, &map[key])?;
            }
            out.push('}');
        }
    }
    Ok(())
}

pub fn canonical(value: &Value) -> Result<String, CanonicalError> {
    let mut out = String::new();
    write_canonical(&mut out, value)?;
    Ok(out)
}

pub fn is_canonical(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else { return false };
    if text.starts_with('\u{feff}') {
        return false;
    }
    let Ok(value) = serde_json::from_str::<Value>(text) else { return false };
    canonical(&value).is_ok_and(|c| c == text)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    pub fn base() -> Value {
        json!({
            "artifacts": [
                { "kind": "app_zip", "sha256": "a".repeat(64), "signer": "ABCDE12345", "size": 18400123, "target": "macos-universal",
                  "url": "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-0.4.2-macos-universal.app.zip" },
                { "kind": "bin", "sha256": "b".repeat(64), "size": 100, "target": "linux-x64",
                  "url": "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-linux-x64" }
            ],
            "build": 42,
            "channel": "stable",
            "critical": false,
            "expires_at": "2027-01-07T10:00:00Z",
            "issued_at": "2026-12-24T10:00:00Z",
            "min_os": { "macos": "26.0", "windows": "10.0.22000" },
            "minimum_supported_build": 30,
            "notes_url": "https://orbweave.pulkit.page/changelog/0.4.2/",
            "product": "orbweave",
            "published_at": "2026-12-20T09:00:00Z",
            "rollout_percent": 25,
            "schema": 1,
            "version": "0.4.2"
        })
    }

    pub fn payload_from(value: &Value) -> Result<Payload, VerifyError> {
        parse_payload(serde_json::to_string(value).unwrap().as_bytes())
    }

    fn with(path: &[&str], replacement: Value) -> Value {
        let mut value = base();
        let mut cursor = &mut value;
        for key in &path[..path.len() - 1] {
            cursor = match key.parse::<usize>() {
                Ok(i) => &mut cursor[i],
                Err(_) => &mut cursor[*key],
            };
        }
        let last = path[path.len() - 1];
        if replacement.is_null() {
            cursor.as_object_mut().unwrap().remove(last);
        } else {
            cursor[last] = replacement;
        }
        value
    }

    fn rejected(path: &[&str], replacement: Value) -> String {
        match payload_from(&with(path, replacement.clone())) {
            Ok(_) => panic!("{path:?} = {replacement} was accepted"),
            Err(e) => e.code().to_string(),
        }
    }

    #[test]
    fn the_design_example_parses() {
        let payload = payload_from(&base()).unwrap();
        assert_eq!(payload.build, 42);
        assert_eq!(payload.rollout_percent, 25);
        assert_eq!(payload.artifacts[0].signer.as_deref(), Some("ABCDE12345"));
        assert_eq!(payload.artifacts[1].signer, None);
        assert_eq!(payload.min_os.for_os(Os::Windows), Some("10.0.22000"));
        assert_eq!(payload.min_os.for_os(Os::Linux), None);
        assert_eq!(payload.semver().unwrap().to_string(), "0.4.2");
    }

    #[test]
    fn every_field_rule_is_enforced() {
        let malformed = "malformed_manifest";
        assert_eq!(rejected(&["schema"], json!(2)), "unsupported_schema");
        assert_eq!(rejected(&["schema"], json!("1")), "unsupported_schema");
        assert_eq!(rejected(&["schema"], Value::Null), "unsupported_schema");
        for (path, value) in [
            (vec!["product"], json!("other")),
            (vec!["channel"], json!("canary")),
            (vec!["version"], json!("v0.4.2")),
            (vec!["version"], json!(format!("0.4.2-{}", "a".repeat(60)))),
            (vec!["build"], json!(0)),
            (vec!["build"], json!(9_007_199_254_740_992u64)),
            (vec!["build"], json!(-1)),
            (vec!["build"], json!(4.5)),
            (vec!["published_at"], json!("2026-12-20T09:00:00.000Z")),
            (vec!["issued_at"], json!("2026-12-24")),
            (vec!["expires_at"], json!("2026-12-24T10:00:00Z")),
            (vec!["expires_at"], json!("2026-12-23T10:00:00Z")),
            (vec!["notes_url"], json!("http://orbweave.pulkit.page/")),
            (vec!["critical"], json!("no")),
            (vec!["rollout_percent"], json!(101)),
            (vec!["rollout_percent"], json!(-5)),
            (vec!["minimum_supported_build"], json!("30")),
            (vec!["min_os"], json!("26.0")),
            (vec!["min_os", "macos"], json!("26.x")),
            (vec!["min_os", "macos"], json!(26)),
            (vec!["artifacts"], json!({})),
            (vec!["artifacts", "0", "target"], json!("macos-arm64")),
            (vec!["artifacts", "0", "kind"], json!("dmg")),
            (vec!["artifacts", "0", "url"], json!("https://example.com/orbweave.zip")),
            (vec!["artifacts", "0", "url"], json!("https://github.com/pulkitxm/other/releases/download/v1/x")),
            (vec!["artifacts", "0", "url"], json!(ARTIFACT_URL_PREFIX)),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}../../../../evil/orbweave/releases/download/v1/x"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1/../../../../../evil/x"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1/%2e%2e/x"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1/x?y=1"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1/x#y"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1/a/b"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1/"))),
            (vec!["artifacts", "0", "url"], json!(format!("{ARTIFACT_URL_PREFIX}v1\\..\\x"))),
            (vec!["artifacts", "0", "size"], json!(0)),
            (vec!["artifacts", "0", "size"], json!(MAX_ARTIFACT_BYTES + 1)),
            (vec!["artifacts", "0", "sha256"], json!("A".repeat(64))),
            (vec!["artifacts", "0", "sha256"], json!("a".repeat(63))),
            (vec!["artifacts", "0", "signer"], json!(7)),
            (vec!["artifacts", "0", "signer"], json!("")),
        ] {
            assert_eq!(rejected(&path, value), malformed, "{path:?}");
        }
        for name in [
            "product",
            "channel",
            "version",
            "build",
            "published_at",
            "issued_at",
            "expires_at",
            "notes_url",
            "critical",
            "rollout_percent",
            "minimum_supported_build",
            "artifacts",
        ] {
            assert_eq!(rejected(&[name], Value::Null), malformed, "missing {name}");
        }
    }

    #[test]
    fn duplicate_target_and_kind_pairs_are_rejected() {
        let mut value = base();
        let first = value["artifacts"][0].clone();
        value["artifacts"].as_array_mut().unwrap().push(first);
        assert!(matches!(payload_from(&value), Err(VerifyError::Field("artifacts", _))));
    }

    #[test]
    fn optional_parts_and_unknown_fields_are_fine() {
        let mut value = with(&["min_os"], Value::Null);
        value["future_field"] = json!({"anything": [1, 2]});
        value["artifacts"][0]["future"] = json!(true);
        let payload = payload_from(&value).unwrap();
        assert_eq!(payload.min_os, MinOs::default());
        assert!(payload_from(&with(&["artifacts"], json!([]))).unwrap().artifacts.is_empty());
        assert!(payload_from(&with(&["rollout_percent"], json!(0))).is_ok());
        assert!(payload_from(&with(&["build"], json!(MAX_BUILD))).is_ok());
    }

    #[test]
    fn release_download_urls_are_one_tag_and_one_file() {
        assert!(is_release_download(&format!("{ARTIFACT_URL_PREFIX}v0.4.2-beta.1/orbweave-0.4.2_x+y.app.zip")));
        assert!(!is_release_download(&format!("{ARTIFACT_URL_PREFIX}./x")));
        assert!(!is_release_download(&format!("{ARTIFACT_URL_PREFIX}v1/.hidden")));
        assert!(!is_release_download("https://github.com/pulkitxm/orbweave/releases/download"));
    }

    #[test]
    fn canonical_sorts_keys_and_escapes_like_json_stringify() {
        let value = json!({"b": 1, "a": [true, null, "x\"y\\z\n\t\u{1}\u{7f}é/"], "B": {"d": -3, "c": "\u{2028}"}});
        assert_eq!(
            canonical(&value).unwrap(),
            "{\"B\":{\"c\":\"\u{2028}\",\"d\":-3},\"a\":[true,null,\"x\\\"y\\\\z\\n\\t\\u0001\u{7f}é/\"],\"b\":1}"
        );
        assert!(canonical(&json!({"f": 1.5})).is_err());
        assert!(is_canonical(br#"{"a":1,"b":[2]}"#));
        assert!(!is_canonical(br#"{"b":1,"a":2}"#));
        assert!(!is_canonical(b"{\"a\":1}\n"));
        assert!(!is_canonical(br#"{ "a":1}"#));
        assert!(!is_canonical("\u{feff}{}".as_bytes()));
        assert!(!is_canonical(br#"{"a":1.0}"#));
    }

    #[test]
    fn canonical_is_idempotent_over_the_payload() {
        let once = canonical(&base()).unwrap();
        let again = canonical(&serde_json::from_str(&once).unwrap()).unwrap();
        assert_eq!(once, again);
        assert!(is_canonical(once.as_bytes()));
        assert_eq!(payload_from(&base()).unwrap(), parse_payload(once.as_bytes()).unwrap());
    }

    #[test]
    fn dotted_versions_compare_numerically() {
        assert_eq!(compare_dotted(&dotted("26.0").unwrap(), &dotted("26").unwrap()), Ordering::Equal);
        assert_eq!(compare_dotted(&dotted("10.0.22000").unwrap(), &dotted("10.0.9999").unwrap()), Ordering::Greater);
        assert_eq!(compare_dotted(&dotted("26.10").unwrap(), &dotted("26.9").unwrap()), Ordering::Greater);
        assert!(dotted("26.").is_none());
        assert!(dotted("").is_none());
        assert!(dotted("a.1").is_none());
    }

    #[test]
    fn names_round_trip() {
        for channel in Channel::ALL {
            assert_eq!(Channel::parse(channel.as_str()), Some(channel));
        }
        for target in Target::ALL {
            assert_eq!(Target::parse(target.as_str()), Some(target));
            assert!(Target::NAMES.contains(&target.as_str()));
        }
        for name in Kind::NAMES {
            assert_eq!(Kind::parse(name).unwrap().as_str(), *name);
        }
        assert_eq!(Kind::default_for(Os::Windows), Kind::Msi);
        assert_eq!(Target::current().os(), Os::current());
        assert_eq!(signed_message(b"{}"), b"orbweave-update-v1\n{}");
    }
}
