use super::framed::{Cipher, SALT_LEN, TAG_LEN};
use super::{CryptoError, RawCipher};
use std::ffi::c_void;

const STATUS_AUTH_TAG_MISMATCH: i32 = 0xC000_A002_u32 as i32;
const ALG_HANDLE_HMAC_FLAG: u32 = 0x8;
const AUTH_MODE_INFO_VERSION: u32 = 1;
const RC4_ALG_HANDLE: usize = 0x71;
const AES_CBC_ALG_HANDLE: usize = 0x1a1;

#[repr(C)]
struct AuthenticatedCipherModeInfo {
    size: u32,
    version: u32,
    nonce: *mut u8,
    nonce_len: u32,
    auth_data: *mut u8,
    auth_data_len: u32,
    tag: *mut u8,
    tag_len: u32,
    mac_context: *mut u8,
    mac_context_len: u32,
    aad_len: u32,
    data_len: u64,
    flags: u32,
}

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptOpenAlgorithmProvider(handle: *mut *mut c_void, algorithm: *const u16, implementation: *const u16, flags: u32) -> i32;
    fn BCryptCloseAlgorithmProvider(handle: *mut c_void, flags: u32) -> i32;
    fn BCryptSetProperty(handle: *mut c_void, property: *const u16, input: *const u8, input_len: u32, flags: u32) -> i32;
    fn BCryptGenerateSymmetricKey(
        algorithm: *mut c_void,
        key: *mut *mut c_void,
        key_object: *mut u8,
        key_object_len: u32,
        secret: *const u8,
        secret_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptDestroyKey(key: *mut c_void) -> i32;
    fn BCryptEncrypt(
        key: *mut c_void,
        input: *const u8,
        input_len: u32,
        padding: *const c_void,
        iv: *mut u8,
        iv_len: u32,
        output: *mut u8,
        output_len: u32,
        result: *mut u32,
        flags: u32,
    ) -> i32;
    fn BCryptDecrypt(
        key: *mut c_void,
        input: *const u8,
        input_len: u32,
        padding: *const c_void,
        iv: *mut u8,
        iv_len: u32,
        output: *mut u8,
        output_len: u32,
        result: *mut u32,
        flags: u32,
    ) -> i32;
    fn BCryptDeriveKeyPBKDF2(
        prf: *mut c_void,
        password: *const u8,
        password_len: u32,
        salt: *const u8,
        salt_len: u32,
        iterations: u64,
        derived: *mut u8,
        derived_len: u32,
        flags: u32,
    ) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check(status: i32, what: &str) -> Result<(), CryptoError> {
    if status < 0 { Err(CryptoError::Os(format!("{what} failed: {:#010x}", status as u32))) } else { Ok(()) }
}

struct Provider(*mut c_void);

impl Provider {
    fn open(algorithm: &str, flags: u32) -> Result<Self, CryptoError> {
        let mut handle = std::ptr::null_mut();
        let name = wide(algorithm);
        check(unsafe { BCryptOpenAlgorithmProvider(&mut handle, name.as_ptr(), std::ptr::null(), flags) }, "BCryptOpenAlgorithmProvider")?;
        Ok(Provider(handle))
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        unsafe { BCryptCloseAlgorithmProvider(self.0, 0) };
    }
}

fn len32(len: usize) -> Result<u32, CryptoError> {
    u32::try_from(len).map_err(|_| CryptoError::Unsupported("buffer over 4 GiB".into()))
}

struct Key(*mut c_void);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { BCryptDestroyKey(self.0) };
    }
}

pub fn raw_cipher(cipher: RawCipher, key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    let algorithm = if cipher == RawCipher::Rc4 { RC4_ALG_HANDLE } else { AES_CBC_ALG_HANDLE };
    let run = if cipher == RawCipher::AesCbcEncrypt { BCryptEncrypt } else { BCryptDecrypt };
    let (len, key_len) = (len32(data.len())?, len32(key.len())?);
    let mut handle = std::ptr::null_mut();
    check(
        unsafe { BCryptGenerateSymmetricKey(algorithm as *mut c_void, &mut handle, std::ptr::null_mut(), 0, key.as_ptr(), key_len, 0) },
        "BCryptGenerateSymmetricKey",
    )?;
    let handle = Key(handle);
    let mut iv = iv.to_vec();
    let iv_pointer = if iv.is_empty() { std::ptr::null_mut() } else { iv.as_mut_ptr() };
    let output = data.as_mut_ptr();
    let mut written = 0u32;
    let status = unsafe { run(handle.0, output, len, std::ptr::null(), iv_pointer, iv.len() as u32, output, len, &mut written, 0) };
    check(status, "the CNG cipher")?;
    if written == len { Ok(()) } else { Err(CryptoError::Os("the CNG cipher wrote a short buffer".into())) }
}

pub struct AesGcm {
    key: *mut c_void,
    _provider: Provider,
}

unsafe impl Send for AesGcm {}

impl Drop for AesGcm {
    fn drop(&mut self) {
        unsafe { BCryptDestroyKey(self.key) };
    }
}

impl AesGcm {
    fn info(nonce: &mut [u8; 12], aad: &mut [u8], tag: &mut [u8; TAG_LEN]) -> Result<AuthenticatedCipherModeInfo, CryptoError> {
        Ok(AuthenticatedCipherModeInfo {
            size: std::mem::size_of::<AuthenticatedCipherModeInfo>() as u32,
            version: AUTH_MODE_INFO_VERSION,
            nonce: nonce.as_mut_ptr(),
            nonce_len: 12,
            auth_data: aad.as_mut_ptr(),
            auth_data_len: len32(aad.len())?,
            tag: tag.as_mut_ptr(),
            tag_len: TAG_LEN as u32,
            mac_context: std::ptr::null_mut(),
            mac_context_len: 0,
            aad_len: 0,
            data_len: 0,
            flags: 0,
        })
    }
}

pub fn pbkdf2_sha256(password: &[u8], salt: &[u8; SALT_LEN], iterations: u32) -> Result<[u8; 32], CryptoError> {
    let hmac = Provider::open("SHA256", ALG_HANDLE_HMAC_FLAG)?;
    let mut derived = [0u8; 32];
    check(
        unsafe {
            BCryptDeriveKeyPBKDF2(
                hmac.0,
                password.as_ptr(),
                len32(password.len())?,
                salt.as_ptr(),
                SALT_LEN as u32,
                u64::from(iterations),
                derived.as_mut_ptr(),
                32,
                0,
            )
        },
        "BCryptDeriveKeyPBKDF2",
    )?;
    Ok(derived)
}

impl AesGcm {
    pub fn with_key(secret: &[u8; 32]) -> Result<Self, CryptoError> {
        let provider = Provider::open("AES", 0)?;
        let property = wide("ChainingMode");
        let mode = wide("ChainingModeGCM");
        let mode_bytes: Vec<u8> = mode.iter().flat_map(|u| u.to_le_bytes()).collect();
        check(
            unsafe { BCryptSetProperty(provider.0, property.as_ptr(), mode_bytes.as_ptr(), len32(mode_bytes.len())?, 0) },
            "BCryptSetProperty(ChainingMode)",
        )?;
        let mut key = std::ptr::null_mut();
        check(
            unsafe { BCryptGenerateSymmetricKey(provider.0, &mut key, std::ptr::null_mut(), 0, secret.as_ptr(), 32, 0) },
            "BCryptGenerateSymmetricKey",
        )?;
        Ok(AesGcm { key, _provider: provider })
    }
}

impl Cipher for AesGcm {
    fn derive(password: &[u8], salt: &[u8; SALT_LEN], iterations: u32) -> Result<Self, CryptoError> {
        let mut derived = pbkdf2_sha256(password, salt, iterations)?;
        let cipher = Self::with_key(&derived);
        derived.fill(0);
        cipher
    }

    fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> Result<[u8; TAG_LEN], CryptoError> {
        let mut nonce = *nonce;
        let mut aad = aad.to_vec();
        let mut tag = [0u8; TAG_LEN];
        let info = Self::info(&mut nonce, &mut aad, &mut tag)?;
        let len = len32(data.len())?;
        let mut out = vec![0u8; data.len()];
        let mut written = 0u32;
        check(
            unsafe {
                BCryptEncrypt(
                    self.key,
                    data.as_ptr(),
                    len,
                    (&info as *const AuthenticatedCipherModeInfo).cast(),
                    std::ptr::null_mut(),
                    0,
                    out.as_mut_ptr(),
                    len,
                    &mut written,
                    0,
                )
            },
            "BCryptEncrypt",
        )?;
        if written != len {
            return Err(CryptoError::Os("BCryptEncrypt wrote a short buffer".into()));
        }
        data.copy_from_slice(&out);
        Ok(tag)
    }

    fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG_LEN]) -> Result<(), CryptoError> {
        let mut nonce = *nonce;
        let mut aad = aad.to_vec();
        let mut tag = *tag;
        let info = Self::info(&mut nonce, &mut aad, &mut tag)?;
        let len = len32(data.len())?;
        let mut out = vec![0u8; data.len()];
        let mut written = 0u32;
        let status = unsafe {
            BCryptDecrypt(
                self.key,
                data.as_ptr(),
                len,
                (&info as *const AuthenticatedCipherModeInfo).cast(),
                std::ptr::null_mut(),
                0,
                out.as_mut_ptr(),
                len,
                &mut written,
                0,
            )
        };
        if status == STATUS_AUTH_TAG_MISMATCH {
            return Err(CryptoError::WrongPassword);
        }
        check(status, "BCryptDecrypt")?;
        data.copy_from_slice(&out);
        Ok(())
    }
}
