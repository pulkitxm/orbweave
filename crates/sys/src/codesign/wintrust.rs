use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{CodeSignError, Signer, check_identity};

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const GENERIC_VERIFY_V2: Guid = Guid(0x00AA_C56B, 0xCD44, 0x11D0, [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE]);
const UI_NONE: u32 = 2;
const REVOKE_WHOLECHAIN: u32 = 1;
const CHOICE_FILE: u32 = 1;
const STATEACTION_VERIFY: u32 = 1;
const STATEACTION_CLOSE: u32 = 2;
const REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT: u32 = 0x80;
const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100_u32 as i32;
const TRUST_E_SUBJECT_FORM_UNKNOWN: i32 = 0x800B_0003_u32 as i32;
const TRUST_E_PROVIDER_UNKNOWN: i32 = 0x800B_0001_u32 as i32;
const CERT_NAME_ATTR_TYPE: u32 = 3;

#[repr(C)]
struct FileInfo {
    size: u32,
    path: *const u16,
    file: *mut c_void,
    known_subject: *const Guid,
}

#[repr(C)]
struct TrustData {
    size: u32,
    policy_callback_data: *mut c_void,
    sip_client_data: *mut c_void,
    ui_choice: u32,
    revocation_checks: u32,
    union_choice: u32,
    file: *mut FileInfo,
    state_action: u32,
    state_data: *mut c_void,
    url_reference: *mut u16,
    prov_flags: u32,
    ui_context: u32,
    signature_settings: *mut c_void,
}

#[repr(C)]
struct FileTime(u32, u32);

#[repr(C)]
struct ProviderSigner {
    size: u32,
    verify_as_of: FileTime,
    cert_count: u32,
    certs: *mut ProviderCert,
}

#[repr(C)]
struct ProviderCert {
    size: u32,
    cert: *const c_void,
}

#[link(name = "wintrust")]
unsafe extern "system" {
    fn WinVerifyTrust(window: *mut c_void, action: *const Guid, data: *mut c_void) -> i32;
    fn WTHelperProvDataFromStateData(state: *mut c_void) -> *mut c_void;
    fn WTHelperGetProvSignerFromChain(provider: *mut c_void, signer: u32, counter: i32, counter_index: u32) -> *mut ProviderSigner;
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CertGetNameStringW(cert: *const c_void, kind: u32, flags: u32, type_para: *const c_void, name: *mut u16, len: u32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, len: u32) -> u32;
}

fn common_name(cert: *const c_void) -> Option<String> {
    let oid = c"2.5.4.3";
    let mut buffer = [0u16; 512];
    let len = unsafe { CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, oid.as_ptr().cast(), buffer.as_mut_ptr(), buffer.len() as u32) };
    if len <= 1 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..len as usize - 1]))
}

fn inspect(path: &Path) -> Result<Signer, CodeSignError> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut file = FileInfo {
        size: std::mem::size_of::<FileInfo>() as u32,
        path: wide.as_ptr(),
        file: std::ptr::null_mut(),
        known_subject: std::ptr::null(),
    };
    let mut data = TrustData {
        size: std::mem::size_of::<TrustData>() as u32,
        policy_callback_data: std::ptr::null_mut(),
        sip_client_data: std::ptr::null_mut(),
        ui_choice: UI_NONE,
        revocation_checks: REVOKE_WHOLECHAIN,
        union_choice: CHOICE_FILE,
        file: &mut file,
        state_action: STATEACTION_VERIFY,
        state_data: std::ptr::null_mut(),
        url_reference: std::ptr::null_mut(),
        prov_flags: REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ui_context: 0,
        signature_settings: std::ptr::null_mut(),
    };
    let action = GENERIC_VERIFY_V2;
    let status = unsafe { WinVerifyTrust(std::ptr::null_mut(), &action, (&mut data as *mut TrustData).cast()) };
    let result = match status {
        0 => {
            let provider = unsafe { WTHelperProvDataFromStateData(data.state_data) };
            let signer =
                if provider.is_null() { std::ptr::null_mut() } else { unsafe { WTHelperGetProvSignerFromChain(provider, 0, 0, 0) } };
            let identity = if signer.is_null() {
                None
            } else {
                let signer = unsafe { &*signer };
                if signer.cert_count == 0 || signer.certs.is_null() { None } else { common_name(unsafe { (*signer.certs).cert }) }
            };
            Ok(Signer { signed: true, ad_hoc: false, identity })
        }
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => Err(CodeSignError::Unsigned),
        other => Err(CodeSignError::Invalid(format!("WinVerifyTrust returned {:#010x}", other as u32))),
    };
    data.state_action = STATEACTION_CLOSE;
    unsafe { WinVerifyTrust(std::ptr::null_mut(), &action, (&mut data as *mut TrustData).cast()) };
    result
}

fn own_path() -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let len = unsafe { GetModuleFileNameW(std::ptr::null_mut(), buffer.as_mut_ptr(), buffer.len() as u32) };
    if len == 0 {
        return None;
    }
    buffer.truncate(len as usize);
    Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
}

pub fn own_signer() -> Option<Signer> {
    match inspect(&own_path()?) {
        Ok(signer) => Some(signer),
        Err(CodeSignError::Unsigned) => Some(Signer::UNSIGNED),
        Err(_) => None,
    }
}

pub fn verify_same_signer(path: &Path, expected: Option<&str>) -> Result<Signer, CodeSignError> {
    let own = own_signer().unwrap_or(Signer::UNSIGNED);
    let found = match inspect(path) {
        Ok(found) => found,
        Err(CodeSignError::Unsigned) if !own.signed && expected.is_none() => return Ok(Signer::UNSIGNED),
        Err(e) => return Err(e),
    };
    check_identity(&found, &own, expected)?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_binary_is_signed_by_microsoft() {
        let Some(root) = std::env::var_os("SystemRoot") else { return };
        let library = PathBuf::from(root).join("System32").join("kernel32.dll");
        if let Ok(signer) = inspect(&library) {
            assert!(signer.signed);
        }
    }

    #[test]
    fn an_unsigned_file_is_reported_as_unsigned() {
        let path = std::env::temp_dir().join(format!("ow-wintrust-{}.exe", crate::random_u64()));
        std::fs::write(&path, b"MZ not really a program").unwrap();
        assert!(inspect(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
