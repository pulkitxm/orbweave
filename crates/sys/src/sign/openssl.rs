use super::SignError;
use super::der::{ecdsa_signature, p256_public_key_info};
use crate::dylib::Library;
use std::ffi::{c_int, c_long, c_void};
use std::sync::OnceLock;

struct Api {
    d2i_pubkey: unsafe extern "C" fn(*mut *mut c_void, *mut *const u8, c_long) -> *mut c_void,
    pkey_free: unsafe extern "C" fn(*mut c_void),
    pkey_verify_init: unsafe extern "C" fn(*mut c_void) -> c_int,
    pkey_verify: unsafe extern "C" fn(*mut c_void, *const u8, usize, *const u8, usize) -> c_int,
    pkey_ctx_new: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void,
    pkey_ctx_free: unsafe extern "C" fn(*mut c_void),
    _library: Library,
}

fn load() -> Result<Api, String> {
    let library = Library::open(&[c"libcrypto.so.3", c"libcrypto.so"])?;
    unsafe {
        Ok(Api {
            d2i_pubkey: library.symbol(c"d2i_PUBKEY")?,
            pkey_free: library.symbol(c"EVP_PKEY_free")?,
            pkey_verify_init: library.symbol(c"EVP_PKEY_verify_init")?,
            pkey_verify: library.symbol(c"EVP_PKEY_verify")?,
            pkey_ctx_new: library.symbol(c"EVP_PKEY_CTX_new")?,
            pkey_ctx_free: library.symbol(c"EVP_PKEY_CTX_free")?,
            _library: library,
        })
    }
}

fn api() -> Result<&'static Api, SignError> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| SignError::Unavailable(format!("libcrypto: {e}")))
}

pub fn verify(public_key: &[u8; 65], digest: &[u8; 32], signature: &[u8; 64]) -> Result<bool, SignError> {
    let api = api()?;
    let info = p256_public_key_info(public_key);
    let mut cursor = info.as_ptr();
    let pkey = unsafe { (api.d2i_pubkey)(std::ptr::null_mut(), &mut cursor, info.len() as c_long) };
    if pkey.is_null() {
        return Err(SignError::MalformedKey);
    }
    let der = ecdsa_signature(signature);
    let result = unsafe {
        let ctx = (api.pkey_ctx_new)(pkey, std::ptr::null_mut());
        let verdict = if ctx.is_null() || (api.pkey_verify_init)(ctx) != 1 {
            -1
        } else {
            (api.pkey_verify)(ctx, der.as_ptr(), der.len(), digest.as_ptr(), digest.len())
        };
        if !ctx.is_null() {
            (api.pkey_ctx_free)(ctx);
        }
        (api.pkey_free)(pkey);
        verdict
    };
    Ok(result == 1)
}
