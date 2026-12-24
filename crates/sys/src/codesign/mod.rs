use std::fmt;
use std::path::Path;

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "windows")]
mod wintrust;

#[cfg(target_vendor = "apple")]
use apple as backend;
#[cfg(target_os = "windows")]
use wintrust as backend;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signer {
    pub signed: bool,
    pub ad_hoc: bool,
    pub identity: Option<String>,
}

impl Signer {
    pub const UNSIGNED: Signer = Signer { signed: false, ad_hoc: false, identity: None };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeSignError {
    Unsupported,
    Unsigned,
    Invalid(String),
    Mismatch { expected: Option<String>, found: Option<String> },
    Os(String),
}

impl fmt::Display for CodeSignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodeSignError::Unsupported => f.write_str("this OS has no code signature check"),
            CodeSignError::Unsigned => f.write_str("the code is not signed"),
            CodeSignError::Invalid(m) => write!(f, "the code signature is not valid: {m}"),
            CodeSignError::Mismatch { expected, found } => write!(
                f,
                "the code is signed by {} instead of {}",
                found.as_deref().unwrap_or("nobody"),
                expected.as_deref().unwrap_or("the running identity")
            ),
            CodeSignError::Os(m) => write!(f, "code signature check failed: {m}"),
        }
    }
}

impl std::error::Error for CodeSignError {}

pub fn known_own(own: Option<Signer>) -> Result<Signer, CodeSignError> {
    own.ok_or_else(|| CodeSignError::Os("the running code's own signature could not be read".into()))
}

pub fn check_identity(found: &Signer, own: &Signer, expected: Option<&str>) -> Result<(), CodeSignError> {
    if let Some(expected) = expected
        && found.identity.as_deref() != Some(expected)
    {
        return Err(CodeSignError::Mismatch { expected: Some(expected.to_string()), found: found.identity.clone() });
    }
    if own.identity.is_some() && found.identity != own.identity {
        return Err(CodeSignError::Mismatch { expected: own.identity.clone(), found: found.identity.clone() });
    }
    Ok(())
}

#[cfg(any(target_vendor = "apple", target_os = "windows"))]
pub fn own_signer() -> Option<Signer> {
    backend::own_signer()
}

#[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
pub fn own_signer() -> Option<Signer> {
    None
}

#[cfg(any(target_vendor = "apple", target_os = "windows"))]
pub fn verify_same_signer(path: &Path, expected: Option<&str>) -> Result<Signer, CodeSignError> {
    backend::verify_same_signer(path, expected)
}

#[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
pub fn verify_same_signer(_path: &Path, _expected: Option<&str>) -> Result<Signer, CodeSignError> {
    Err(CodeSignError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signer(identity: Option<&str>) -> Signer {
        Signer { signed: true, ad_hoc: identity.is_none(), identity: identity.map(str::to_string) }
    }

    #[test]
    fn identities_must_match_the_manifest_and_the_running_code() {
        let team = signer(Some("ABCDE12345"));
        let other = signer(Some("ZZZZZ99999"));
        assert_eq!(check_identity(&team, &team, Some("ABCDE12345")), Ok(()));
        assert_eq!(check_identity(&team, &team, None), Ok(()));
        assert!(matches!(check_identity(&other, &team, None), Err(CodeSignError::Mismatch { .. })));
        assert!(matches!(check_identity(&team, &team, Some("ZZZZZ99999")), Err(CodeSignError::Mismatch { .. })));
        assert!(matches!(check_identity(&signer(None), &Signer::UNSIGNED, Some("ABCDE12345")), Err(CodeSignError::Mismatch { .. })));
        assert_eq!(check_identity(&signer(None), &Signer::UNSIGNED, None), Ok(()));
    }

    #[test]
    fn an_unreadable_own_signature_fails_closed() {
        assert!(matches!(known_own(None), Err(CodeSignError::Os(_))));
        assert_eq!(known_own(Some(Signer::UNSIGNED)), Ok(Signer::UNSIGNED));
    }
}
