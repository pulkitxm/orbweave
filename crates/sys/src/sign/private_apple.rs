use super::SignError;
use super::private_key::PRIVATE_KEY_LEN;
use std::ffi::c_void;

type CFTypeRef = *const c_void;
type CFIndex = isize;

const NUMBER_SINT32: CFIndex = 3;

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
    fn CFNumberCreate(allocator: CFTypeRef, kind: CFIndex, value: *const c_void) -> CFTypeRef;
    fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, len: CFIndex) -> CFTypeRef;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFRelease(value: CFTypeRef);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrKeyType: CFTypeRef;
    static kSecAttrKeyTypeECSECPrimeRandom: CFTypeRef;
    static kSecAttrKeySizeInBits: CFTypeRef;
    static kSecAttrKeyClass: CFTypeRef;
    static kSecAttrKeyClassPrivate: CFTypeRef;
    static kSecKeyAlgorithmECDSASignatureDigestRFC4754: CFTypeRef;
    fn SecKeyCreateRandomKey(attributes: CFTypeRef, error: *mut CFTypeRef) -> CFTypeRef;
    fn SecKeyCopyExternalRepresentation(key: CFTypeRef, error: *mut CFTypeRef) -> CFTypeRef;
    fn SecKeyCreateWithData(data: CFTypeRef, attributes: CFTypeRef, error: *mut CFTypeRef) -> CFTypeRef;
    fn SecKeyCreateSignature(key: CFTypeRef, algorithm: CFTypeRef, data: CFTypeRef, error: *mut CFTypeRef) -> CFTypeRef;
}

struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn made(value: CFTypeRef, call: &str) -> Result<Owned, SignError> {
    if value.is_null() { Err(SignError::Os(format!("{call} failed"))) } else { Ok(Owned(value)) }
}

fn produced(call: &str, run: impl FnOnce(*mut CFTypeRef) -> CFTypeRef) -> Result<Owned, SignError> {
    let mut error: CFTypeRef = std::ptr::null();
    let value = run(&mut error);
    let _error = Owned(error);
    made(value, call)
}

fn data(bytes: &[u8]) -> Result<Owned, SignError> {
    made(unsafe { CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as CFIndex) }, "CFDataCreate")
}

fn attributes(pairs: [(CFTypeRef, CFTypeRef); 2]) -> Result<Owned, SignError> {
    let keys = pairs.map(|(key, _)| key);
    let values = pairs.map(|(_, value)| value);
    let dictionary = unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    };
    made(dictionary, "CFDictionaryCreate")
}

fn contents<const N: usize>(value: &Owned, call: &str) -> Result<[u8; N], SignError> {
    let len = usize::try_from(unsafe { CFDataGetLength(value.0) }).unwrap_or(0);
    if len != N {
        return Err(SignError::Os(format!("{call} gave {len} bytes")));
    }
    let mut out = [0u8; N];
    out.copy_from_slice(unsafe { std::slice::from_raw_parts(CFDataGetBytePtr(value.0), N) });
    Ok(out)
}

pub fn generate() -> Result<[u8; PRIVATE_KEY_LEN], SignError> {
    let bits: i32 = 256;
    let bits = made(unsafe { CFNumberCreate(std::ptr::null(), NUMBER_SINT32, (&raw const bits).cast()) }, "CFNumberCreate")?;
    let wanted = attributes(unsafe { [(kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom), (kSecAttrKeySizeInBits, bits.0)] })?;
    let key = produced("SecKeyCreateRandomKey", |error| unsafe { SecKeyCreateRandomKey(wanted.0, error) })?;
    let call = "SecKeyCopyExternalRepresentation";
    let bytes = produced(call, |error| unsafe { SecKeyCopyExternalRepresentation(key.0, error) })?;
    contents(&bytes, call)
}

pub fn sign(key: &[u8; PRIVATE_KEY_LEN], digest: &[u8; 32]) -> Result<[u8; 64], SignError> {
    let bytes = data(key)?;
    let kind = attributes(unsafe { [(kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom), (kSecAttrKeyClass, kSecAttrKeyClassPrivate)] })?;
    let key = produced("SecKeyCreateWithData", |error| unsafe { SecKeyCreateWithData(bytes.0, kind.0, error) })
        .map_err(|_| SignError::MalformedKey)?;
    let digest = data(digest)?;
    let call = "SecKeyCreateSignature";
    let signature =
        produced(call, |error| unsafe { SecKeyCreateSignature(key.0, kSecKeyAlgorithmECDSASignatureDigestRFC4754, digest.0, error) })?;
    contents(&signature, call)
}
