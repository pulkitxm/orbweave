use super::SignError;
use super::private_key::PRIVATE_KEY_LEN;
use std::ffi::c_void;

const ECDSA_P256_ALG_HANDLE: usize = 0x2E1;
const ECDSA_PRIVATE_P256_MAGIC: u32 = 0x3253_4345;
const HEADER_LEN: usize = 8;
const BLOB_LEN: usize = HEADER_LEN + 96;

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenerateKeyPair(algorithm: *mut c_void, key: *mut *mut c_void, bits: u32, flags: u32) -> i32;
    fn BCryptFinalizeKeyPair(key: *mut c_void, flags: u32) -> i32;
    fn BCryptExportKey(
        key: *mut c_void,
        export_key: *mut c_void,
        blob_type: *const u16,
        output: *mut u8,
        output_len: u32,
        written: *mut u32,
        flags: u32,
    ) -> i32;
    fn BCryptImportKeyPair(
        algorithm: *mut c_void,
        import_key: *mut c_void,
        blob_type: *const u16,
        key: *mut *mut c_void,
        input: *const u8,
        input_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptSignHash(
        key: *mut c_void,
        padding: *const c_void,
        hash: *const u8,
        hash_len: u32,
        signature: *mut u8,
        signature_len: u32,
        written: *mut u32,
        flags: u32,
    ) -> i32;
    fn BCryptDestroyKey(key: *mut c_void) -> i32;
}

struct Key(*mut c_void);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { BCryptDestroyKey(self.0) };
    }
}

fn check(status: i32, call: &str) -> Result<(), SignError> {
    if status < 0 { Err(SignError::Os(format!("{call} returned {:#010x}", status as u32))) } else { Ok(()) }
}

fn blob_type() -> Vec<u16> {
    "ECCPRIVATEBLOB".encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn generate() -> Result<[u8; PRIVATE_KEY_LEN], SignError> {
    let mut handle = std::ptr::null_mut();
    check(unsafe { BCryptGenerateKeyPair(ECDSA_P256_ALG_HANDLE as *mut c_void, &mut handle, 256, 0) }, "BCryptGenerateKeyPair")?;
    let key = Key(handle);
    check(unsafe { BCryptFinalizeKeyPair(key.0, 0) }, "BCryptFinalizeKeyPair")?;
    let mut blob = [0u8; BLOB_LEN];
    let mut written = 0;
    let kind = blob_type();
    let status =
        unsafe { BCryptExportKey(key.0, std::ptr::null_mut(), kind.as_ptr(), blob.as_mut_ptr(), blob.len() as u32, &mut written, 0) };
    check(status, "BCryptExportKey")?;
    if written as usize != BLOB_LEN {
        return Err(SignError::Os(format!("BCryptExportKey wrote {written} bytes")));
    }
    let mut out = [0u8; PRIVATE_KEY_LEN];
    out[0] = 0x04;
    out[1..].copy_from_slice(&blob[HEADER_LEN..]);
    Ok(out)
}

pub fn sign(key: &[u8; PRIVATE_KEY_LEN], digest: &[u8; 32]) -> Result<[u8; 64], SignError> {
    let mut blob = Vec::with_capacity(BLOB_LEN);
    blob.extend_from_slice(&ECDSA_PRIVATE_P256_MAGIC.to_le_bytes());
    blob.extend_from_slice(&32u32.to_le_bytes());
    blob.extend_from_slice(&key[1..]);
    let kind = blob_type();
    let mut handle = std::ptr::null_mut();
    let status = unsafe {
        BCryptImportKeyPair(
            ECDSA_P256_ALG_HANDLE as *mut c_void,
            std::ptr::null_mut(),
            kind.as_ptr(),
            &mut handle,
            blob.as_ptr(),
            blob.len() as u32,
            0,
        )
    };
    if status < 0 {
        return Err(SignError::MalformedKey);
    }
    let key = Key(handle);
    let mut signature = [0u8; 64];
    let mut written = 0;
    let status = unsafe { BCryptSignHash(key.0, std::ptr::null(), digest.as_ptr(), 32, signature.as_mut_ptr(), 64, &mut written, 0) };
    check(status, "BCryptSignHash")?;
    if written as usize == signature.len() { Ok(signature) } else { Err(SignError::Os(format!("BCryptSignHash wrote {written} bytes"))) }
}
