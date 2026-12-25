use super::KeychainError;
use std::ffi::c_void;

const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const ERROR_NOT_FOUND: i32 = 1168;

#[repr(C)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
struct Credential {
    flags: u32,
    kind: u32,
    target_name: *mut u16,
    comment: *mut u16,
    last_written: FileTime,
    blob_size: u32,
    blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    target_alias: *mut u16,
    user_name: *mut u16,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredWriteW(credential: *const Credential, flags: u32) -> i32;
    fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut Credential) -> i32;
    fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
    fn CredFree(buffer: *const c_void);
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn target(service: &str, account: &str) -> Vec<u16> {
    wide(&format!("{service}/{account}"))
}

fn last_error(what: &str) -> (i32, KeychainError) {
    let err = std::io::Error::last_os_error();
    let code = err.raw_os_error().unwrap_or(0);
    (code, KeychainError::Os(format!("{what}: {err}")))
}

pub fn set(service: &str, account: &str, secret: &[u8]) -> Result<(), KeychainError> {
    let mut target = target(service, account);
    let mut user = wide(account);
    let credential = Credential {
        flags: 0,
        kind: CRED_TYPE_GENERIC,
        target_name: target.as_mut_ptr(),
        comment: std::ptr::null_mut(),
        last_written: FileTime { low: 0, high: 0 },
        blob_size: secret.len() as u32,
        blob: secret.as_ptr().cast_mut(),
        persist: CRED_PERSIST_LOCAL_MACHINE,
        attribute_count: 0,
        attributes: std::ptr::null_mut(),
        target_alias: std::ptr::null_mut(),
        user_name: user.as_mut_ptr(),
    };
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        return Err(last_error("CredWriteW").1);
    }
    Ok(())
}

pub fn get(service: &str, account: &str) -> Result<Option<Vec<u8>>, KeychainError> {
    let target = target(service, account);
    let mut found: *mut Credential = std::ptr::null_mut();
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
        let (code, err) = last_error("CredReadW");
        return if code == ERROR_NOT_FOUND { Ok(None) } else { Err(err) };
    }
    let bytes = unsafe {
        let credential = &*found;
        let bytes = if credential.blob.is_null() || credential.blob_size == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(credential.blob, credential.blob_size as usize).to_vec()
        };
        CredFree(found.cast());
        bytes
    };
    Ok(Some(bytes))
}

pub fn delete(service: &str, account: &str) -> Result<bool, KeychainError> {
    let target = target(service, account);
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let (code, err) = last_error("CredDeleteW");
        return if code == ERROR_NOT_FOUND { Ok(false) } else { Err(err) };
    }
    Ok(true)
}

pub fn allow_prompts(_allowed: bool) {}
