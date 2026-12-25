use super::KeychainError;
use std::ffi::c_void;

type CFTypeRef = *const c_void;
type CFIndex = isize;

const UTF8: u32 = 0x0800_0100;
const ERR_ITEM_NOT_FOUND: i32 = -25300;
const ERR_DUPLICATE_ITEM: i32 = -25299;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: CFTypeRef;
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
    fn CFStringCreateWithBytes(allocator: CFTypeRef, bytes: *const u8, len: CFIndex, encoding: u32, external: u8) -> CFTypeRef;
    fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, len: CFIndex) -> CFTypeRef;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFGetTypeID(value: CFTypeRef) -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFRelease(value: CFTypeRef);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: CFTypeRef;
    static kSecClassGenericPassword: CFTypeRef;
    static kSecAttrService: CFTypeRef;
    static kSecAttrAccount: CFTypeRef;
    static kSecAttrLabel: CFTypeRef;
    static kSecValueData: CFTypeRef;
    static kSecReturnData: CFTypeRef;
    static kSecMatchLimit: CFTypeRef;
    static kSecMatchLimitOne: CFTypeRef;
    fn SecItemAdd(attributes: CFTypeRef, result: *mut CFTypeRef) -> i32;
    fn SecItemUpdate(query: CFTypeRef, changes: CFTypeRef) -> i32;
    fn SecItemCopyMatching(query: CFTypeRef, result: *mut CFTypeRef) -> i32;
    fn SecItemDelete(query: CFTypeRef) -> i32;
    fn SecKeychainSetUserInteractionAllowed(state: u8) -> i32;
}

struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn string(value: &str) -> Owned {
    Owned(unsafe { CFStringCreateWithBytes(std::ptr::null(), value.as_ptr(), value.len() as CFIndex, UTF8, 0) })
}

fn data(value: &[u8]) -> Owned {
    Owned(unsafe { CFDataCreate(std::ptr::null(), value.as_ptr(), value.len() as CFIndex) })
}

fn dictionary(pairs: &[(CFTypeRef, CFTypeRef)]) -> Owned {
    let keys: Vec<CFTypeRef> = pairs.iter().map(|p| p.0).collect();
    let values: Vec<CFTypeRef> = pairs.iter().map(|p| p.1).collect();
    Owned(unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            pairs.len() as CFIndex,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    })
}

fn status_error(what: &str, status: i32) -> KeychainError {
    KeychainError::Os(format!("{what} returned OSStatus {status}"))
}

struct Names {
    service: Owned,
    account: Owned,
}

impl Names {
    fn new(service: &str, account: &str) -> Result<Self, KeychainError> {
        let names = Names { service: string(service), account: string(account) };
        if names.service.0.is_null() || names.account.0.is_null() {
            return Err(KeychainError::Os("CFStringCreateWithBytes failed".into()));
        }
        Ok(names)
    }

    fn base(&self) -> Vec<(CFTypeRef, CFTypeRef)> {
        unsafe { vec![(kSecClass, kSecClassGenericPassword), (kSecAttrService, self.service.0), (kSecAttrAccount, self.account.0)] }
    }
}

pub fn set(service: &str, account: &str, secret: &[u8]) -> Result<(), KeychainError> {
    let names = Names::new(service, account)?;
    let value = data(secret);
    let label = string(&format!("{service} ({account})"));
    let mut attributes = names.base();
    unsafe {
        attributes.push((kSecValueData, value.0));
        attributes.push((kSecAttrLabel, label.0));
    }
    let add = dictionary(&attributes);
    let status = unsafe { SecItemAdd(add.0, std::ptr::null_mut()) };
    match status {
        0 => Ok(()),
        ERR_DUPLICATE_ITEM => {
            let query = dictionary(&names.base());
            let change = unsafe { [(kSecValueData, value.0)] };
            let changes = dictionary(&change);
            match unsafe { SecItemUpdate(query.0, changes.0) } {
                0 => Ok(()),
                other => Err(status_error("SecItemUpdate", other)),
            }
        }
        other => Err(status_error("SecItemAdd", other)),
    }
}

pub fn get(service: &str, account: &str) -> Result<Option<Vec<u8>>, KeychainError> {
    let names = Names::new(service, account)?;
    let mut query = names.base();
    unsafe {
        query.push((kSecReturnData, kCFBooleanTrue));
        query.push((kSecMatchLimit, kSecMatchLimitOne));
    }
    let query = dictionary(&query);
    let mut result: CFTypeRef = std::ptr::null();
    let status = unsafe { SecItemCopyMatching(query.0, &mut result) };
    let result = Owned(result);
    match status {
        0 => {}
        ERR_ITEM_NOT_FOUND => return Ok(None),
        other => return Err(status_error("SecItemCopyMatching", other)),
    }
    if result.0.is_null() || unsafe { CFGetTypeID(result.0) != CFDataGetTypeID() } {
        return Err(KeychainError::Os("keychain returned a non-data value".into()));
    }
    let bytes = unsafe {
        let len = CFDataGetLength(result.0) as usize;
        let ptr = CFDataGetBytePtr(result.0);
        if len == 0 || ptr.is_null() { Vec::new() } else { std::slice::from_raw_parts(ptr, len).to_vec() }
    };
    Ok(Some(bytes))
}

pub fn delete(service: &str, account: &str) -> Result<bool, KeychainError> {
    let names = Names::new(service, account)?;
    let query = dictionary(&names.base());
    match unsafe { SecItemDelete(query.0) } {
        0 => Ok(true),
        ERR_ITEM_NOT_FOUND => Ok(false),
        other => Err(status_error("SecItemDelete", other)),
    }
}

pub fn allow_prompts(allowed: bool) {
    unsafe { SecKeychainSetUserInteractionAllowed(u8::from(allowed)) };
}
