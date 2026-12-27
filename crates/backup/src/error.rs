use orbweave_sys::crypto::CryptoError;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Format(String),
    Crypto(CryptoError),
    PasswordRequired,
    Unsupported(String),
    Target(String),
    GhMissing,
    GhNotLoggedIn(String),
    Gh(String),
    Cron(String),
    Schedule(String),
    Import(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => match e.kind() {
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                    f.write_str("there is no space left; free some space where the backups are kept and on this computer, then try again")
                }
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                    write!(f, "orbweave may not use this folder: {e}; check its permissions or choose another destination")
                }
                _ => write!(f, "a file could not be read or written: {e}"),
            },
            Error::Format(m) => write!(f, "invalid backup: {m}"),
            Error::Crypto(e) => write!(f, "{e}"),
            Error::PasswordRequired => f.write_str("this backup needs a password"),
            Error::Unsupported(m) => write!(f, "this backup cannot be read here: {m}"),
            Error::Target(m) => write!(f, "backup target: {m}"),
            Error::GhMissing => f.write_str("the GitHub CLI (gh) is not installed or not on PATH; install it from https://cli.github.com"),
            Error::GhNotLoggedIn(m) => write!(f, "the GitHub CLI is not logged in; run `gh auth login` ({m})"),
            Error::Gh(m) => write!(f, "gh: {m}"),
            Error::Cron(m) => write!(f, "cron: {m}"),
            Error::Schedule(m) => write!(f, "schedule: {m}"),
            Error::Import(m) => write!(f, "import: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        if e.get_ref().is_some_and(|inner| inner.is::<CryptoError>()) {
            return Error::Crypto(CryptoError::from(e));
        }
        if e.kind() == io::ErrorKind::Unsupported {
            return Error::Unsupported(e.to_string());
        }
        Error::Io(e)
    }
}

impl From<CryptoError> for Error {
    fn from(e: CryptoError) -> Self {
        match e {
            CryptoError::Io(inner) => Error::from(inner),
            CryptoError::Unsupported(m) => Error::Unsupported(m),
            other => Error::Crypto(other),
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Format(e.to_string())
    }
}
