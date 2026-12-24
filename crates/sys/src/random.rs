use std::ffi::c_void;

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn CCRandomGenerateBytes(bytes: *mut c_void, count: usize) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
}

#[cfg(all(unix, not(target_vendor = "apple")))]
unsafe extern "C" {
    fn getrandom(buf: *mut c_void, len: usize, flags: u32) -> isize;
}

pub fn random_bytes(buf: &mut [u8]) {
    if buf.is_empty() {
        return;
    }
    fill(buf);
}

#[cfg(target_vendor = "apple")]
fn fill(buf: &mut [u8]) {
    let status = unsafe { CCRandomGenerateBytes(buf.as_mut_ptr().cast(), buf.len()) };
    assert_eq!(status, 0, "CCRandomGenerateBytes failed");
}

#[cfg(target_os = "windows")]
fn fill(buf: &mut [u8]) {
    const SYSTEM_PREFERRED_RNG: u32 = 0x2;
    for chunk in buf.chunks_mut(u32::MAX as usize) {
        let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), chunk.as_mut_ptr(), chunk.len() as u32, SYSTEM_PREFERRED_RNG) };
        assert!(status >= 0, "BCryptGenRandom failed: {status:#x}");
    }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn fill(buf: &mut [u8]) {
    let mut filled = 0;
    while filled < buf.len() {
        let rest = &mut buf[filled..];
        let n = unsafe { getrandom(rest.as_mut_ptr().cast(), rest.len(), 0) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            assert_eq!(err.kind(), std::io::ErrorKind::Interrupted, "getrandom failed: {err}");
            continue;
        }
        filled += n as usize;
    }
}

pub fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    random_bytes(&mut b);
    u64::from_le_bytes(b)
}

pub fn random_below(bound: u64) -> u64 {
    assert!(bound > 0);
    let zone = u64::MAX - (u64::MAX % bound);
    loop {
        let v = random_u64();
        if v < zone {
            return v % bound;
        }
    }
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    random_bytes(&mut b);
    crate::base64::encode_url(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_filled_and_differ() {
        let mut a = [0u8; 64];
        let mut b = [0u8; 64];
        random_bytes(&mut a);
        random_bytes(&mut b);
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 64]);
    }

    #[test]
    fn below_respects_bound() {
        for _ in 0..1000 {
            assert!(random_below(7) < 7);
        }
    }

    #[test]
    fn token_is_43_url_safe_chars() {
        let t = random_token();
        assert_eq!(t.len(), 43);
        assert!(t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
    }
}
