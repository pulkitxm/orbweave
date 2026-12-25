#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn is_public_suffix(domain: &str) -> Option<bool> {
    use crate::dylib::Library;
    use std::ffi::{CString, c_char, c_int};
    use std::sync::OnceLock;

    type Check = unsafe extern "C" fn(*const c_char) -> c_int;
    static CHECK: OnceLock<Option<(Library, Check)>> = OnceLock::new();
    let (_, check) = CHECK
        .get_or_init(|| {
            let library = Library::open(&[c"libsoup-3.0.so.0", c"libsoup-3.0.so"]).ok()?;
            let check = unsafe { library.symbol::<Check>(c"soup_tld_domain_is_public_suffix") }.ok()?;
            Some((library, check))
        })
        .as_ref()?;
    let domain = CString::new(domain).ok()?;
    Some(unsafe { check(domain.as_ptr()) } != 0)
}

#[cfg(target_vendor = "apple")]
pub fn is_public_suffix(domain: &str) -> Option<bool> {
    use std::ffi::{c_char, c_void};

    type Check = unsafe extern "C" fn(*const c_void) -> u8;
    const UTF8: u32 = 0x0800_0100;
    const DEFAULT_SCOPE: isize = -2;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(allocator: *const c_void, bytes: *const u8, len: isize, encoding: u32, external: u8) -> *const c_void;
        fn CFRelease(value: *const c_void);
    }
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    let symbol = unsafe { dlsym(DEFAULT_SCOPE as *mut c_void, c"_CFHostIsDomainTopLevel".as_ptr()) };
    if symbol.is_null() {
        return None;
    }
    let check = unsafe { std::mem::transmute::<*mut c_void, Check>(symbol) };
    let text = unsafe { CFStringCreateWithBytes(std::ptr::null(), domain.as_ptr(), domain.len() as isize, UTF8, 0) };
    if text.is_null() {
        return None;
    }
    let verdict = unsafe { check(text) } != 0;
    unsafe { CFRelease(text) };
    Some(verdict)
}

#[cfg(target_os = "windows")]
pub fn is_public_suffix(domain: &str) -> Option<bool> {
    #[link(name = "wininet")]
    unsafe extern "system" {
        fn IsDomainLegalCookieDomainW(domain: *const u16, full_domain: *const u16) -> i32;
    }

    let wide = |text: &str| text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (parent, child) = (wide(domain), wide(&format!("www.{domain}")));
    Some(unsafe { IsDomainLegalCookieDomainW(parent.as_ptr(), child.as_ptr()) } == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_suffixes_are_told_from_sites() {
        if is_public_suffix("com").is_none() {
            return eprintln!("skipping: this system has no public suffix list");
        }
        for suffix in ["com", "co.uk"] {
            assert_eq!(is_public_suffix(suffix), Some(true), "{suffix}");
        }
        for site in ["example.com", "example.co.uk", "login.example.com"] {
            assert_eq!(is_public_suffix(site), Some(false), "{site}");
        }
    }
}
