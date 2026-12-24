use super::SignError;
use std::ffi::c_void;

type CFTypeRef = *const c_void;
type CFIndex = isize;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFTypeRef;
    fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, len: CFIndex) -> CFTypeRef;
    fn CFRelease(value: CFTypeRef);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrKeyType: CFTypeRef;
    static kSecAttrKeyTypeECSECPrimeRandom: CFTypeRef;
    static kSecAttrKeyClass: CFTypeRef;
    static kSecAttrKeyClassPublic: CFTypeRef;
    static kSecKeyAlgorithmECDSASignatureDigestRFC4754: CFTypeRef;
    fn SecKeyCreateWithData(data: CFTypeRef, attributes: CFTypeRef, error: *mut CFTypeRef) -> CFTypeRef;
    fn SecKeyVerifySignature(key: CFTypeRef, algorithm: CFTypeRef, signed: CFTypeRef, signature: CFTypeRef, error: *mut CFTypeRef) -> u8;
}

struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn data(bytes: &[u8]) -> Owned {
    Owned(unsafe { CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as CFIndex) })
}

pub fn verify(public_key: &[u8; 65], digest: &[u8; 32], signature: &[u8; 64]) -> Result<bool, SignError> {
    let key_data = data(public_key);
    let keys = unsafe { [kSecAttrKeyType, kSecAttrKeyClass] };
    let values = unsafe { [kSecAttrKeyTypeECSECPrimeRandom, kSecAttrKeyClassPublic] };
    let attributes = Owned(unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    });
    if key_data.0.is_null() || attributes.0.is_null() {
        return Err(SignError::Os("CoreFoundation allocation failed".into()));
    }
    let mut error: CFTypeRef = std::ptr::null();
    let key = Owned(unsafe { SecKeyCreateWithData(key_data.0, attributes.0, &mut error) });
    let _error = Owned(error);
    if key.0.is_null() {
        return Err(SignError::MalformedKey);
    }
    let digest = data(digest);
    let signature = data(signature);
    let mut error: CFTypeRef = std::ptr::null();
    let ok = unsafe { SecKeyVerifySignature(key.0, kSecKeyAlgorithmECDSASignatureDigestRFC4754, digest.0, signature.0, &mut error) };
    let _error = Owned(error);
    Ok(ok != 0)
}
