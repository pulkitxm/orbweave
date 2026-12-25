use std::fmt;

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    NotFound,
    Ambiguous,
    NotActionable,
    StaleRef,
    Timeout,
    DialogOpen,
    Captcha,
    NeedsHuman,
    ApprovalRequired,
    DeniedByPolicy,
    PausedByUser,
    KilledByUser,
    LeaseConflict,
    UnsupportedOnPlatform,
    ResourceLimit,
    NavigationFailed,
}

impl ErrorCode {
    pub const ALL: [ErrorCode; 16] = [
        ErrorCode::NotFound,
        ErrorCode::Ambiguous,
        ErrorCode::NotActionable,
        ErrorCode::StaleRef,
        ErrorCode::Timeout,
        ErrorCode::DialogOpen,
        ErrorCode::Captcha,
        ErrorCode::NeedsHuman,
        ErrorCode::ApprovalRequired,
        ErrorCode::DeniedByPolicy,
        ErrorCode::PausedByUser,
        ErrorCode::KilledByUser,
        ErrorCode::LeaseConflict,
        ErrorCode::UnsupportedOnPlatform,
        ErrorCode::ResourceLimit,
        ErrorCode::NavigationFailed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorCode::NotFound => "not_found",
            ErrorCode::Ambiguous => "ambiguous",
            ErrorCode::NotActionable => "not_actionable",
            ErrorCode::StaleRef => "stale_ref",
            ErrorCode::Timeout => "timeout",
            ErrorCode::DialogOpen => "dialog_open",
            ErrorCode::Captcha => "captcha",
            ErrorCode::NeedsHuman => "needs_human",
            ErrorCode::ApprovalRequired => "approval_required",
            ErrorCode::DeniedByPolicy => "denied_by_policy",
            ErrorCode::PausedByUser => "paused_by_user",
            ErrorCode::KilledByUser => "killed_by_user",
            ErrorCode::LeaseConflict => "lease_conflict",
            ErrorCode::UnsupportedOnPlatform => "unsupported_on_platform",
            ErrorCode::ResourceLimit => "resource_limit",
            ErrorCode::NavigationFailed => "navigation_failed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|code| code.as_str() == text)
    }

    pub const fn exit_code(self) -> u8 {
        match self {
            ErrorCode::DeniedByPolicy | ErrorCode::KilledByUser => 4,
            ErrorCode::Timeout => 5,
            _ => 1,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
    pub hint: String,
}

impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), hint: String::new() }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::DeniedByPolicy, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UnsupportedOnPlatform, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Timeout, message)
    }

    pub fn line(&self) -> String {
        if self.hint.is_empty() {
            format!("{}: {}", self.code, self.message)
        } else {
            format!("{}: {}; try {}", self.code, self.message, self.hint)
        }
    }

    pub fn to_value(&self) -> Value {
        json!({ "code": self.code.as_str(), "message": self.message, "hint": self.hint })
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        let code = ErrorCode::parse(value.get("code")?.as_str()?)?;
        let message = value.get("message").and_then(Value::as_str).unwrap_or_default();
        let hint = value.get("hint").and_then(Value::as_str).unwrap_or_default();
        Some(Self::new(code, message).with_hint(hint))
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.line())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Command(CommandError),
    Usage(String),
    Internal(String),
}

impl Failure {
    pub fn exit_code(&self) -> u8 {
        match self {
            Failure::Command(error) => error.code.exit_code(),
            Failure::Usage(_) => 2,
            Failure::Internal(_) => 1,
        }
    }

    pub fn line(&self) -> String {
        match self {
            Failure::Command(error) => error.line(),
            Failure::Usage(message) => message.clone(),
            Failure::Internal(message) => format!("internal error: {message}"),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        match self {
            Failure::Command(error) => out.insert("error".into(), error.to_value()),
            Failure::Usage(message) => out.insert("usage".into(), json!(message)),
            Failure::Internal(message) => out.insert("internal".into(), json!(message)),
        };
        Value::Object(out)
    }
}

impl From<CommandError> for Failure {
    fn from(error: CommandError) -> Self {
        Failure::Command(error)
    }
}

pub type Outcome = Result<Value, Failure>;

pub fn outcome_to_value(outcome: &Outcome) -> Value {
    match outcome {
        Ok(value) => json!({ "ok": value }),
        Err(failure) => failure.to_value(),
    }
}

pub fn outcome_from_value(value: &Value) -> Outcome {
    if let Some(ok) = value.get("ok") {
        return Ok(ok.clone());
    }
    if let Some(error) = value.get("error") {
        return Err(CommandError::from_value(error)
            .map(Failure::Command)
            .unwrap_or_else(|| Failure::Internal(format!("malformed error {error}"))));
    }
    if let Some(message) = value.get("usage").and_then(Value::as_str) {
        return Err(Failure::Usage(message.to_owned()));
    }
    let message = value.get("internal").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| format!("malformed reply {value}"));
    Err(Failure::Internal(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_exactly_sixteen_codes_with_stable_names() {
        let names: Vec<&str> = ErrorCode::ALL.iter().map(|code| code.as_str()).collect();
        assert_eq!(names.len(), 16);
        for code in ErrorCode::ALL {
            assert_eq!(ErrorCode::parse(code.as_str()), Some(code));
        }
        assert_eq!(ErrorCode::parse("invalid_params"), None);
    }

    #[test]
    fn exit_codes_follow_the_cli_guide() {
        assert_eq!(ErrorCode::NotFound.exit_code(), 1);
        assert_eq!(ErrorCode::DeniedByPolicy.exit_code(), 4);
        assert_eq!(ErrorCode::KilledByUser.exit_code(), 4);
        assert_eq!(ErrorCode::Timeout.exit_code(), 5);
        assert_eq!(Failure::Usage("x".into()).exit_code(), 2);
    }

    #[test]
    fn error_lines_put_the_code_first_and_the_hint_last() {
        let error = CommandError::new(ErrorCode::NotActionable, "covered by @e88 dialog").with_hint("dismiss_overlays");
        assert_eq!(error.line(), "not_actionable: covered by @e88 dialog; try dismiss_overlays");
        assert_eq!(CommandError::not_found("no tab t9").line(), "not_found: no tab t9");
    }

    #[test]
    fn outcomes_round_trip_through_json() {
        let cases = vec![
            Ok(json!({ "tab": "t1" })),
            Err(Failure::Command(CommandError::timeout("still loading").with_hint("wait_for"))),
            Err(Failure::Usage("unknown command".into())),
            Err(Failure::Internal("boom".into())),
        ];
        for case in cases {
            assert_eq!(outcome_from_value(&outcome_to_value(&case)), case);
        }
    }
}
