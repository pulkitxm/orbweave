use super::SignError;
use std::ffi::c_void;

const ECDSA_P256_ALG_HANDLE: usize = 0x2E1;
const ECDSA_PUBLIC_P256_MAGIC: u32 = 0x3153_4345;
const STATUS_INVALID_SIGNATURE: i32 = 0xC000_A000_u32 as i32;

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptImportKeyPair(
        algorithm: *mut c_void,
        import_key: *mut c_void,
        blob_type: *const u16,
        key: *mut *mut c_void,
        input: *const u8,
        input_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptVerifySignature(
        key: *mut c_void,
        padding: *const c_void,
        hash: *const u8,
        hash_len: u32,
        signature: *const u8,
        signature_len: u32,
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

pub fn verify(public_key: &[u8; 65], digest: &[u8; 32], signature: &[u8; 64]) -> Result<bool, SignError> {
    let mut blob = Vec::with_capacity(8 + 64);
    blob.extend_from_slice(&ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob.extend_from_slice(&32u32.to_le_bytes());
    blob.extend_from_slice(&public_key[1..]);
    let blob_type: Vec<u16> = "ECCPUBLICBLOB".encode_utf16().chain(std::iter::once(0)).collect();
    let mut handle = std::ptr::null_mut();
    let status = unsafe {
        BCryptImportKeyPair(
            ECDSA_P256_ALG_HANDLE as *mut c_void,
            std::ptr::null_mut(),
            blob_type.as_ptr(),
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
    let status = unsafe { BCryptVerifySignature(key.0, std::ptr::null(), digest.as_ptr(), 32, signature.as_ptr(), 64, 0) };
    match status {
        0 => Ok(true),
        STATUS_INVALID_SIGNATURE => Ok(false),
        other if other < 0 => Ok(false),
        other => Err(SignError::Os(format!("BCryptVerifySignature returned {:#010x}", other as u32))),
    }
}
