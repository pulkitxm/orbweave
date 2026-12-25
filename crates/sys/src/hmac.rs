#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
}

impl Algorithm {
    pub const fn len(self) -> usize {
        match self {
            Algorithm::Sha1 => 20,
            Algorithm::Sha256 => 32,
        }
    }

    pub const fn is_empty(self) -> bool {
        false
    }
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn CCHmac(algorithm: u32, key: *const u8, key_len: usize, data: *const u8, data_len: usize, out: *mut u8);
}

#[cfg(target_vendor = "apple")]
pub fn hmac(algorithm: Algorithm, key: &[u8], data: &[u8]) -> Vec<u8> {
    let code = match algorithm {
        Algorithm::Sha1 => 0,
        Algorithm::Sha256 => 2,
    };
    let mut out = vec![0u8; algorithm.len()];
    unsafe { CCHmac(code, key.as_ptr(), key.len(), data.as_ptr(), data.len(), out.as_mut_ptr()) };
    out
}

#[cfg(target_os = "windows")]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptHash(
        algorithm: *mut std::ffi::c_void,
        secret: *const u8,
        secret_len: u32,
        input: *const u8,
        input_len: u32,
        output: *mut u8,
        output_len: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
pub fn hmac(algorithm: Algorithm, key: &[u8], data: &[u8]) -> Vec<u8> {
    let handle: usize = match algorithm {
        Algorithm::Sha1 => 0xa1,
        Algorithm::Sha256 => 0xb1,
    };
    let mut out = vec![0u8; algorithm.len()];
    let key_len = u32::try_from(key.len()).expect("hmac key over 4 GiB");
    let data_len = u32::try_from(data.len()).expect("hmac input over 4 GiB");
    let status = unsafe {
        BCryptHash(handle as *mut std::ffi::c_void, key.as_ptr(), key_len, data.as_ptr(), data_len, out.as_mut_ptr(), out.len() as u32)
    };
    assert!(status >= 0, "BCryptHash failed: {status:#x}");
    out
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_hmac_new(kind: i32, key: *const u8, key_len: usize) -> *mut std::ffi::c_void;
    fn g_hmac_update(hmac: *mut std::ffi::c_void, data: *const u8, len: isize);
    fn g_hmac_get_digest(hmac: *mut std::ffi::c_void, buffer: *mut u8, len: *mut usize);
    fn g_hmac_unref(hmac: *mut std::ffi::c_void);
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn hmac(algorithm: Algorithm, key: &[u8], data: &[u8]) -> Vec<u8> {
    let kind = match algorithm {
        Algorithm::Sha1 => 1,
        Algorithm::Sha256 => 2,
    };
    let mut out = vec![0u8; algorithm.len()];
    let mut len = out.len();
    unsafe {
        let state = g_hmac_new(kind, key.as_ptr(), key.len());
        assert!(!state.is_null(), "g_hmac_new failed");
        g_hmac_update(state, data.as_ptr(), data.len() as isize);
        g_hmac_get_digest(state, out.as_mut_ptr(), &mut len);
        g_hmac_unref(state);
    }
    assert_eq!(len, algorithm.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha1_matches_rfc_2202() {
        assert_eq!(hex(&hmac(Algorithm::Sha1, &[0x0b; 20], b"Hi There")), "b617318655057264e28bc0b6fb378c8ef146be00");
        assert_eq!(hex(&hmac(Algorithm::Sha1, b"Jefe", b"what do ya want for nothing?")), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
    }

    #[test]
    fn sha256_matches_rfc_4231() {
        assert_eq!(
            hex(&hmac(Algorithm::Sha256, b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn lengths_follow_the_algorithm() {
        assert_eq!(Algorithm::Sha1.len(), 20);
        assert_eq!(Algorithm::Sha256.len(), 32);
        assert!(!Algorithm::Sha1.is_empty());
    }
}
