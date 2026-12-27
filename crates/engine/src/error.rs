use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    InvalidArgs,
    UnknownOp,
    NotFound,
    Detached,
    NotVisible,
    NotEnabled,
    NotEditable,
    NotStable,
    Covered,
    NotChanged,
    NoOption,
    Timeout,
    EvalError,
    NotReady,
    NotLoaded,
    Unsupported,
    Internal,
    Bridge,
    Other(String),
}

const NAMED: [(ErrorCode, &str); 18] = [
    (ErrorCode::InvalidArgs, "invalid_args"),
    (ErrorCode::UnknownOp, "unknown_op"),
    (ErrorCode::NotFound, "not_found"),
    (ErrorCode::Detached, "detached"),
    (ErrorCode::NotVisible, "not_visible"),
    (ErrorCode::NotEnabled, "not_enabled"),
    (ErrorCode::NotEditable, "not_editable"),
    (ErrorCode::NotStable, "not_stable"),
    (ErrorCode::Covered, "covered"),
    (ErrorCode::NotChanged, "not_changed"),
    (ErrorCode::NoOption, "no_option"),
    (ErrorCode::Timeout, "timeout"),
    (ErrorCode::EvalError, "eval_error"),
    (ErrorCode::NotReady, "not_ready"),
    (ErrorCode::NotLoaded, "not_loaded"),
    (ErrorCode::Unsupported, "unsupported"),
    (ErrorCode::Internal, "internal"),
    (ErrorCode::Bridge, "bridge"),
];

impl ErrorCode {
    pub fn as_str(&self) -> &str {
        match self {
            ErrorCode::Other(code) => code,
            known => NAMED.iter().find(|(code, _)| code == known).map_or("internal", |(_, name)| name),
        }
    }

    pub fn from_code(code: &str) -> Self {
        NAMED.iter().find(|(_, name)| *name == code).map_or_else(|| ErrorCode::Other(code.to_owned()), |(known, _)| known.clone())
    }

    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            ErrorCode::NotVisible
                | ErrorCode::NotEnabled
                | ErrorCode::NotStable
                | ErrorCode::Covered
                | ErrorCode::Timeout
                | ErrorCode::NotReady
                | ErrorCode::NotLoaded
        )
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Ok(ErrorCode::from_code(&code))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineError {
    pub code: ErrorCode,
    pub message: String,
}

impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        EngineError { code, message: message.into() }
    }

    pub fn bridge(message: impl Into<String>) -> Self {
        EngineError::new(ErrorCode::Bridge, message)
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for EngineError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_through_strings() {
        for (code, name) in NAMED.iter() {
            assert_eq!(code.as_str(), *name);
            assert_eq!(&ErrorCode::from_code(name), code);
        }
        assert_eq!(ErrorCode::from_code("stale_ref"), ErrorCode::Other("stale_ref".into()));
        assert_eq!(ErrorCode::Other("stale_ref".into()).as_str(), "stale_ref");
    }

    #[test]
    fn errors_serialize_as_code_and_message() {
        let error = EngineError::new(ErrorCode::NotVisible, "button is hidden");
        let json = serde_json::to_string(&error).unwrap();
        assert_eq!(json, r#"{"code":"not_visible","message":"button is hidden"}"#);
        let back: EngineError = serde_json::from_str(&json).unwrap();
        assert_eq!(back, error);
        assert_eq!(error.to_string(), "not_visible: button is hidden");
    }

    #[test]
    fn retryable_codes() {
        assert!(ErrorCode::Covered.is_retryable());
        assert!(ErrorCode::Timeout.is_retryable());
        assert!(!ErrorCode::InvalidArgs.is_retryable());
        assert!(!ErrorCode::Detached.is_retryable());
    }
}
