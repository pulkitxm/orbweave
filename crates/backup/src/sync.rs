use crate::bundle::{EntryKind, PlannedEntry, WriteOptions, open_bundle, read_header, write_bundle};
use crate::error::{Error, Result};
use orbweave_core::sync::MAX_FILE;
use std::io::Read;
use std::path::Path;

pub const ENTRY: &str = "sync.json";
pub const MAX_SHARED_FILE: u64 = MAX_FILE as u64 + (1 << 20);

pub fn write(path: &Path, bytes: Vec<u8>, password: Option<String>) -> Result<()> {
    let entry = PlannedEntry::bytes(ENTRY, EntryKind::Sync, bytes);
    write_bundle(path, &[entry], &WriteOptions { compress: false, password })?;
    Ok(())
}

pub fn read(path: &Path, password: Option<&str>, must_be_sealed: bool) -> Result<Vec<u8>> {
    if must_be_sealed && !read_header(path)?.sealed {
        return Err(Error::Format("the file is not encrypted, and encryption is on here".into()));
    }
    let reader = open_bundle(path, password)?;
    match reader.manifest().entries.as_slice() {
        [entry] if entry.name == ENTRY && entry.kind == EntryKind::Sync && entry.size <= MAX_FILE as u64 => {}
        _ => return Err(Error::Format("the file does not hold shared settings".into())),
    }
    let mut bytes = Vec::new();
    reader.read_entries(|_, source| {
        source.read_to_end(&mut bytes)?;
        Ok(())
    })?;
    Ok(bytes)
}

pub fn copy_limited(from: &Path, to: &Path) -> Result<()> {
    let mut bytes = Vec::new();
    std::fs::File::open(from)?.take(MAX_SHARED_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SHARED_FILE {
        return Err(too_large());
    }
    Ok(std::fs::write(to, bytes)?)
}

pub fn too_large() -> Error {
    Error::Format("the file is too large".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbweave_sys::crypto::CryptoError;

    fn temp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-sync-{tag}-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn shared_files_open_only_with_their_key() {
        let dir = temp("key");
        let path = dir.join("machine-a.json");
        write(&path, b"{\"plain\":1}".to_vec(), Some("one".into())).unwrap();
        assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains("plain"));
        assert_eq!(read(&path, Some("one"), true).unwrap(), b"{\"plain\":1}");
        assert!(matches!(read(&path, Some("two"), true), Err(Error::Crypto(CryptoError::WrongPassword))));
        assert!(matches!(read(&path, None, true), Err(Error::PasswordRequired)));
        write(&path, b"{}".to_vec(), None).unwrap();
        assert_eq!(read(&path, None, false).unwrap(), b"{}");
        assert!(read(&path, Some("one"), true).unwrap_err().to_string().contains("not encrypted"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_newer_and_foreign_files_are_refused() {
        let dir = temp("damaged");
        let path = dir.join("machine-a.json");
        for password in [None, Some("one".to_owned())] {
            let content = vec![b'x'; 4000];
            write(&path, content.clone(), password.clone()).unwrap();
            let whole = std::fs::read(&path).unwrap();
            for length in [0, 5, 40, whole.len() / 2] {
                std::fs::write(&path, &whole[..length]).unwrap();
                assert!(read(&path, password.as_deref(), false).is_err(), "{length}");
            }
            std::fs::write(&path, &whole[..whole.len() - 1]).unwrap();
            assert!(read(&path, password.as_deref(), false).map_or(true, |kept| kept == content), "damaged content was accepted");
            let mut newer = whole.clone();
            newer[4] = 9;
            std::fs::write(&path, newer).unwrap();
            assert!(matches!(read(&path, password.as_deref(), false), Err(Error::Unsupported(_))));
        }
        write_bundle(&path, &[PlannedEntry::bytes("state.json", EntryKind::State, b"{}".to_vec())], &WriteOptions::default()).unwrap();
        assert!(read(&path, None, false).unwrap_err().to_string().contains("does not hold shared settings"));
        write(&path, vec![b'x'; MAX_FILE + 1], None).unwrap();
        assert!(read(&path, None, false).is_err());
        std::fs::write(&path, vec![0u8; MAX_SHARED_FILE as usize + 1]).unwrap();
        assert!(copy_limited(&path, &dir.join("copy")).unwrap_err().to_string().contains("too large"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
