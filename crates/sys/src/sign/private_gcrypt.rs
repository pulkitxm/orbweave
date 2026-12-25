use super::SignError;
use super::gcrypt::{data_sexp, named, tagged};
use super::private_key::PRIVATE_KEY_LEN;
use crate::dylib::Library;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

const CTL_DISABLE_SECMEM: c_int = 37;
const CTL_INITIALIZATION_FINISHED: c_int = 38;
const CTL_INITIALIZATION_FINISHED_P: c_int = 39;
const ERR_CODE_MASK: c_uint = 0xffff;

type Sexp = *mut c_void;

struct Api {
    sexp_sscan: unsafe extern "C" fn(*mut Sexp, *mut usize, *const c_char, usize) -> c_uint,
    sexp_release: unsafe extern "C" fn(Sexp),
    sexp_find_token: unsafe extern "C" fn(Sexp, *const c_char, usize) -> Sexp,
    sexp_nth_data: unsafe extern "C" fn(Sexp, c_int, *mut usize) -> *const u8,
    pk_genkey: unsafe extern "C" fn(*mut Sexp, Sexp) -> c_uint,
    pk_sign: unsafe extern "C" fn(*mut Sexp, Sexp, Sexp) -> c_uint,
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
            sexp_sscan: library.symbol(c"gcry_sexp_sscan")?,
            sexp_release: library.symbol(c"gcry_sexp_release")?,
            sexp_find_token: library.symbol(c"gcry_sexp_find_token")?,
            sexp_nth_data: library.symbol(c"gcry_sexp_nth_data")?,
            pk_genkey: library.symbol(c"gcry_pk_genkey")?,
            pk_sign: library.symbol(c"gcry_pk_sign")?,
            _library: library,
        })
    }
}

fn api() -> Result<&'static Api, SignError> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| SignError::Unavailable(format!("libgcrypt: {e}")))
}

struct Expression {
    api: &'static Api,
    sexp: Sexp,
}

impl Drop for Expression {
    fn drop(&mut self) {
        unsafe { (self.api.sexp_release)(self.sexp) };
    }
}

fn produced(api: &'static Api, call: &str, run: impl FnOnce(*mut Sexp) -> c_uint) -> Result<Expression, SignError> {
    let mut sexp = std::ptr::null_mut();
    let code = run(&mut sexp) & ERR_CODE_MASK;
    let made = Expression { api, sexp };
    if code != 0 || sexp.is_null() { Err(SignError::Os(format!("{call} failed with error {code}"))) } else { Ok(made) }
}

fn scan(api: &'static Api, text: &[u8]) -> Result<Expression, SignError> {
    produced(api, "gcry_sexp_sscan", |out| unsafe { (api.sexp_sscan)(out, std::ptr::null_mut(), text.as_ptr().cast(), text.len()) })
}

impl Expression {
    fn number<const N: usize>(&self, name: &CStr) -> Result<[u8; N], SignError> {
        let missing = || SignError::Os(format!("libgcrypt returned no {}", name.to_string_lossy()));
        let list = unsafe { (self.api.sexp_find_token)(self.sexp, name.as_ptr(), 0) };
        if list.is_null() {
            return Err(missing());
        }
        let list = Expression { api: self.api, sexp: list };
        let mut len = 0usize;
        let data = unsafe { (self.api.sexp_nth_data)(list.sexp, 1, &mut len) };
        if data.is_null() {
            return Err(missing());
        }
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        let digits = &bytes[bytes.iter().position(|&b| b != 0).unwrap_or(len)..];
        let start = N.checked_sub(digits.len()).ok_or_else(missing)?;
        let mut out = [0u8; N];
        out[start..].copy_from_slice(digits);
        Ok(out)
    }
}

pub fn generate() -> Result<[u8; PRIVATE_KEY_LEN], SignError> {
    let api = api()?;
    let curve = tagged(b"curve", b"NIST P-256");
    let request = scan(api, &named(b"genkey", &[&named(b"ecc", &[&curve])]))?;
    let pair = produced(api, "gcry_pk_genkey", |out| unsafe { (api.pk_genkey)(out, request.sexp) })?;
    let mut key = [0u8; PRIVATE_KEY_LEN];
    key[..65].copy_from_slice(&pair.number::<65>(c"q")?);
    key[65..].copy_from_slice(&pair.number::<32>(c"d")?);
    Ok(key)
}

pub fn sign(key: &[u8; PRIVATE_KEY_LEN], digest: &[u8; 32]) -> Result<[u8; 64], SignError> {
    let api = api()?;
    let curve = tagged(b"curve", b"NIST P-256");
    let q = tagged(b"q", &key[..65]);
    let d = tagged(b"d", &super::gcrypt::unsigned(&key[65..]));
    let private = scan(api, &named(b"private-key", &[&named(b"ecc", &[&curve, &q, &d])]))?;
    let data = scan(api, &data_sexp(digest))?;
    let signed = produced(api, "gcry_pk_sign", |out| unsafe { (api.pk_sign)(out, data.sexp, private.sexp) })?;
    let mut signature = [0u8; 64];
    signature[..32].copy_from_slice(&signed.number::<32>(c"r")?);
    signature[32..].copy_from_slice(&signed.number::<32>(c"s")?);
    Ok(signature)
}
