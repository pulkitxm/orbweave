use super::framed::{Cipher, SALT_LEN, TAG_LEN};
use super::{CryptoError, RawCipher};
use crate::dylib::Library;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::sync::OnceLock;

const CIPHER_AES128: c_int = 7;
const CIPHER_AES256: c_int = 9;
const CIPHER_ARCFOUR: c_int = 301;
const MODE_CBC: c_int = 3;
const MODE_STREAM: c_int = 4;
const MODE_GCM: c_int = 9;
const KDF_PBKDF2: c_int = 34;
const MD_SHA256: c_int = 8;
const CTL_DISABLE_SECMEM: c_int = 37;
const CTL_INITIALIZATION_FINISHED: c_int = 38;
const CTL_INITIALIZATION_FINISHED_P: c_int = 39;
const ERR_CHECKSUM: c_uint = 10;
const ERR_CODE_MASK: c_uint = 0xffff;

type Handle = *mut c_void;

struct Api {
    cipher_open: unsafe extern "C" fn(*mut Handle, c_int, c_int, c_uint) -> c_uint,
    cipher_close: unsafe extern "C" fn(Handle),
    cipher_setkey: unsafe extern "C" fn(Handle, *const c_void, usize) -> c_uint,
    cipher_setiv: unsafe extern "C" fn(Handle, *const c_void, usize) -> c_uint,
    cipher_authenticate: unsafe extern "C" fn(Handle, *const c_void, usize) -> c_uint,
    cipher_encrypt: unsafe extern "C" fn(Handle, *mut c_void, usize, *const c_void, usize) -> c_uint,
    cipher_decrypt: unsafe extern "C" fn(Handle, *mut c_void, usize, *const c_void, usize) -> c_uint,
    cipher_gettag: unsafe extern "C" fn(Handle, *mut c_void, usize) -> c_uint,
    cipher_checktag: unsafe extern "C" fn(Handle, *const c_void, usize) -> c_uint,
    kdf_derive: unsafe extern "C" fn(*const c_void, usize, c_int, c_int, *const c_void, usize, c_ulong, usize, *mut c_void) -> c_uint,
    _library: Library,
}

fn load() -> Result<Api, String> {
    let library = Library::open(&[c"libgcrypt.so.20", c"libgcrypt.so"])?;
    unsafe {
        let check_version: unsafe extern "C" fn(*const c_char) -> *const c_char = library.symbol(c"gcry_check_version")?;
        let control: unsafe extern "C" fn(c_int, ...) -> c_uint = library.symbol(c"gcry_control")?;
        if check_version(std::ptr::null()).is_null() {
            return Err("gcry_check_version failed".into());
        }
        if control(CTL_INITIALIZATION_FINISHED_P, 0 as c_int) == 0 {
            control(CTL_DISABLE_SECMEM, 0 as c_int);
            control(CTL_INITIALIZATION_FINISHED, 0 as c_int);
        }
        Ok(Api {
            cipher_open: library.symbol(c"gcry_cipher_open")?,
            cipher_close: library.symbol(c"gcry_cipher_close")?,
            cipher_setkey: library.symbol(c"gcry_cipher_setkey")?,
            cipher_setiv: library.symbol(c"gcry_cipher_setiv")?,
            cipher_authenticate: library.symbol(c"gcry_cipher_authenticate")?,
            cipher_encrypt: library.symbol(c"gcry_cipher_encrypt")?,
            cipher_decrypt: library.symbol(c"gcry_cipher_decrypt")?,
            cipher_gettag: library.symbol(c"gcry_cipher_gettag")?,
            cipher_checktag: library.symbol(c"gcry_cipher_checktag")?,
            kdf_derive: library.symbol(c"gcry_kdf_derive")?,
            _library: library,
        })
    }
}

fn api() -> Result<&'static Api, CryptoError> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| CryptoError::Unsupported(format!("libgcrypt: {e}")))
}

fn check(err: c_uint, what: &str) -> Result<(), CryptoError> {
    if err == 0 { Ok(()) } else { Err(CryptoError::Os(format!("{what} failed with libgcrypt error {}", err & ERR_CODE_MASK))) }
}

struct CipherHandle<'a> {
    api: &'a Api,
    handle: Handle,
}

impl<'a> CipherHandle<'a> {
    fn open(api: &'a Api, algorithm: c_int, mode: c_int, key: &[u8], iv: &[u8]) -> Result<Self, CryptoError> {
        let mut handle = std::ptr::null_mut();
        check(unsafe { (api.cipher_open)(&mut handle, algorithm, mode, 0) }, "gcry_cipher_open")?;
        let cipher = CipherHandle { api, handle };
        check(unsafe { (api.cipher_setkey)(handle, key.as_ptr().cast(), key.len()) }, "gcry_cipher_setkey")?;
        if !iv.is_empty() {
            check(unsafe { (api.cipher_setiv)(handle, iv.as_ptr().cast(), iv.len()) }, "gcry_cipher_setiv")?;
        }
        Ok(cipher)
    }

    fn new(api: &'a Api, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8]) -> Result<Self, CryptoError> {
        let cipher = Self::open(api, CIPHER_AES256, MODE_GCM, key, nonce)?;
        check(unsafe { (api.cipher_authenticate)(cipher.handle, aad.as_ptr().cast(), aad.len()) }, "gcry_cipher_authenticate")?;
        Ok(cipher)
    }
}

impl Drop for CipherHandle<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.cipher_close)(self.handle) };
    }
}

pub fn raw_cipher(cipher: RawCipher, key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    let api = api()?;
    let (algorithm, mode) = match cipher {
        RawCipher::Rc4 => (CIPHER_ARCFOUR, MODE_STREAM),
        _ if key.len() == 16 => (CIPHER_AES128, MODE_CBC),
        _ => (CIPHER_AES256, MODE_CBC),
    };
    let handle = CipherHandle::open(api, algorithm, mode, key, iv)?;
    let run = if cipher == RawCipher::AesCbcEncrypt { api.cipher_encrypt } else { api.cipher_decrypt };
    check(unsafe { run(handle.handle, data.as_mut_ptr().cast(), data.len(), std::ptr::null(), 0) }, "the libgcrypt cipher")
}

pub struct AesGcm {
    key: [u8; 32],
}

impl Drop for AesGcm {
    fn drop(&mut self) {
        self.key.fill(0);
    }
}

pub fn pbkdf2_sha256(password: &[u8], salt: &[u8; SALT_LEN], iterations: u32) -> Result<[u8; 32], CryptoError> {
    let api = api()?;
    let mut key = [0u8; 32];
    check(
        unsafe {
            (api.kdf_derive)(
                password.as_ptr().cast(),
                password.len(),
                KDF_PBKDF2,
                MD_SHA256,
                salt.as_ptr().cast(),
                SALT_LEN,
                c_ulong::from(iterations),
                key.len(),
                key.as_mut_ptr().cast(),
            )
        },
        "gcry_kdf_derive",
    )?;
    Ok(key)
}

impl AesGcm {
    pub fn with_key(key: &[u8; 32]) -> Result<Self, CryptoError> {
        api()?;
        Ok(AesGcm { key: *key })
    }
}

impl Cipher for AesGcm {
    fn derive(password: &[u8], salt: &[u8; SALT_LEN], iterations: u32) -> Result<Self, CryptoError> {
        let mut key = pbkdf2_sha256(password, salt, iterations)?;
        let cipher = Self::with_key(&key);
        key.fill(0);
        cipher
    }

    fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> Result<[u8; TAG_LEN], CryptoError> {
        let api = api()?;
        let cipher = CipherHandle::new(api, &self.key, nonce, aad)?;
        let mut tag = [0u8; TAG_LEN];
        unsafe {
            check((api.cipher_encrypt)(cipher.handle, data.as_mut_ptr().cast(), data.len(), std::ptr::null(), 0), "gcry_cipher_encrypt")?;
            check((api.cipher_gettag)(cipher.handle, tag.as_mut_ptr().cast(), TAG_LEN), "gcry_cipher_gettag")?;
        }
        Ok(tag)
    }

    fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG_LEN]) -> Result<(), CryptoError> {
        let api = api()?;
        let cipher = CipherHandle::new(api, &self.key, nonce, aad)?;
        unsafe {
            check((api.cipher_decrypt)(cipher.handle, data.as_mut_ptr().cast(), data.len(), std::ptr::null(), 0), "gcry_cipher_decrypt")?;
            let verdict = (api.cipher_checktag)(cipher.handle, tag.as_ptr().cast(), TAG_LEN);
            if verdict & ERR_CODE_MASK == ERR_CHECKSUM {
                data.fill(0);
                return Err(CryptoError::WrongPassword);
            }
            check(verdict, "gcry_cipher_checktag")?;
        }
        Ok(())
    }
}
