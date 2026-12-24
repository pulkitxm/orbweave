use std::ffi::c_void;

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn CC_SHA1(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    fn CC_SHA256(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
}

#[cfg(target_vendor = "apple")]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut out = [0u8; 20];
    let len = u32::try_from(data.len()).expect("sha1 input over 4 GiB");
    unsafe { CC_SHA1(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_vendor = "apple")]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let len = u32::try_from(data.len()).expect("sha256 input over 4 GiB");
    unsafe { CC_SHA256(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_os = "windows")]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptHash(
        algorithm: *mut c_void,
        secret: *const u8,
        secret_len: u32,
        input: *const u8,
        input_len: u32,
        output: *mut u8,
        output_len: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
fn bcrypt_hash<const N: usize>(handle: usize, data: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let len = u32::try_from(data.len()).expect("hash input over 4 GiB");
    let status = unsafe { BCryptHash(handle as *mut c_void, std::ptr::null(), 0, data.as_ptr(), len, out.as_mut_ptr(), N as u32) };
    assert!(status >= 0, "BCryptHash failed: {status:#x}");
    out
}

#[cfg(target_os = "windows")]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    bcrypt_hash(0x31, data)
}

#[cfg(target_os = "windows")]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    bcrypt_hash(0x41, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_checksum_new(kind: i32) -> *mut c_void;
    fn g_checksum_update(checksum: *mut c_void, data: *const u8, len: isize);
    fn g_checksum_get_digest(checksum: *mut c_void, buffer: *mut u8, len: *mut usize);
    fn g_checksum_free(checksum: *mut c_void);
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn glib_hash<const N: usize>(kind: i32, data: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let mut len = N;
    unsafe {
        let ck = g_checksum_new(kind);
        assert!(!ck.is_null(), "g_checksum_new failed");
        g_checksum_update(ck, data.as_ptr(), data.len() as isize);
        g_checksum_get_digest(ck, out.as_mut_ptr(), &mut len);
        g_checksum_free(ck);
    }
    assert_eq!(len, N);
    out
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    glib_hash(1, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    glib_hash(2, data)
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_vector() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
}
