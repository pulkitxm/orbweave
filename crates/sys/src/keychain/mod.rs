use std::fmt;

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod secret_service;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_vendor = "apple")]
use apple as backend;
#[cfg(all(unix, not(target_vendor = "apple")))]
use secret_service as backend;
#[cfg(target_os = "windows")]
use windows as backend;

pub const MAX_SECRET_LEN: usize = 2560;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeychainError {
    InvalidName(String),
    TooLarge(usize),
    Unsupported(String),
    NoAnswer,
    Os(String),
}

impl fmt::Display for KeychainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeychainError::InvalidName(m) => write!(f, "invalid keychain name: {m}"),
            KeychainError::TooLarge(n) => write!(f, "secret of {n} bytes is over the {MAX_SECRET_LEN} byte limit"),
            KeychainError::Unsupported(m) => write!(f, "no secret store available: {m}"),
            KeychainError::NoAnswer => f.write_str("the secret store did not answer in time"),
            KeychainError::Os(m) => write!(f, "secret store failed: {m}"),
        }
    }
}

impl std::error::Error for KeychainError {}

fn validate(service: &str, account: &str) -> Result<(), KeychainError> {
    for (label, value) in [("service", service), ("account", account)] {
        if value.is_empty() {
            return Err(KeychainError::InvalidName(format!("{label} is empty")));
        }
        if value.contains('\0') {
            return Err(KeychainError::InvalidName(format!("{label} contains a NUL byte")));
        }
    }
    Ok(())
}

pub fn set(service: &str, account: &str, secret: &[u8]) -> Result<(), KeychainError> {
    validate(service, account)?;
    if secret.len() > MAX_SECRET_LEN {
        return Err(KeychainError::TooLarge(secret.len()));
    }
    backend::set(service, account, secret)
}

pub fn get(service: &str, account: &str) -> Result<Option<Vec<u8>>, KeychainError> {
    validate(service, account)?;
    backend::get(service, account)
}

pub fn delete(service: &str, account: &str) -> Result<bool, KeychainError> {
    validate(service, account)?;
    backend::delete(service, account)
}

pub fn allow_prompts(allowed: bool) {
    backend::allow_prompts(allowed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_validated() {
        assert!(matches!(set("", "a", b"x"), Err(KeychainError::InvalidName(_))));
        assert!(matches!(get("s", "a\0b"), Err(KeychainError::InvalidName(_))));
        assert!(matches!(set("s", "a", &[0u8; MAX_SECRET_LEN + 1]), Err(KeychainError::TooLarge(_))));
    }

    #[test]
    fn prompts_can_be_turned_off_without_breaking_lookups() {
        allow_prompts(false);
        let service = format!("orbweave-test-{}", crate::random_u64());
        match get(&service, "missing") {
            Err(KeychainError::Unsupported(_)) | Ok(None) => {}
            other => panic!("a missing item without prompts gave {other:?}"),
        }
        allow_prompts(true);
    }

    #[test]
    fn set_get_delete_round_trip() {
        let service = format!("orbweave-test-{}", crate::random_u64());
        let account = "backup-key";
        let first = [1u8, 2, 3, 0, 255];
        match set(&service, account, &first) {
            Err(KeychainError::Unsupported(reason)) => {
                eprintln!("skipping keychain round trip: {reason}");
                return;
            }
            other => other.unwrap(),
        }
        assert_eq!(get(&service, account).unwrap().as_deref(), Some(&first[..]));
        set(&service, account, b"second value").unwrap();
        assert_eq!(get(&service, account).unwrap().as_deref(), Some(&b"second value"[..]));
        assert!(delete(&service, account).unwrap());
        assert_eq!(get(&service, account).unwrap(), None);
        assert!(!delete(&service, account).unwrap());
    }
}
