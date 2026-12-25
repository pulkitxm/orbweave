use super::SignError;
use crate::dylib::Library;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

const CTL_DISABLE_SECMEM: c_int = 37;
const CTL_INITIALIZATION_FINISHED: c_int = 38;
const CTL_INITIALIZATION_FINISHED_P: c_int = 39;
const ERR_CODE_MASK: c_uint = 0xffff;

type Sexp = *mut c_void;

struct Api {
    sexp_sscan: unsafe extern "C" fn(*mut Sexp, *mut usize, *const c_char, usize) -> c_uint,
    sexp_release: unsafe extern "C" fn(Sexp),
    pk_verify: unsafe extern "C" fn(Sexp, Sexp, Sexp) -> c_uint,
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
            pk_verify: library.symbol(c"gcry_pk_verify")?,
            _library: library,
        })
    }
}

fn api() -> Result<&'static Api, SignError> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| SignError::Unavailable(format!("libgcrypt: {e}")))
}

struct Expression<'a> {
    api: &'a Api,
    sexp: Sexp,
}

impl Drop for Expression<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.sexp_release)(self.sexp) };
    }
}

fn atom(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(bytes);
}

pub fn unsigned(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if bytes.first().is_some_and(|b| b & 0x80 != 0) {
        out.push(0);
    }
    out.extend_from_slice(bytes);
    out
}

fn list(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![b'('];
    for part in parts {
        out.extend_from_slice(part);
    }
    out.push(b')');
    out
}

pub fn tagged(name: &[u8], value: &[u8]) -> Vec<u8> {
    let mut inner = Vec::new();
    atom(&mut inner, name);
    atom(&mut inner, value);
    list(&[&inner])
}

pub fn named(name: &[u8], children: &[&[u8]]) -> Vec<u8> {
    let mut head = Vec::new();
    atom(&mut head, name);
    let mut parts: Vec<&[u8]> = vec![&head];
    parts.extend_from_slice(children);
    list(&parts)
}

pub fn public_key_sexp(public_key: &[u8; 65]) -> Vec<u8> {
    let curve = tagged(b"curve", b"NIST P-256");
    let q = tagged(b"q", public_key);
    let ecc = named(b"ecc", &[&curve, &q]);
    named(b"public-key", &[&ecc])
}

pub fn data_sexp(digest: &[u8; 32]) -> Vec<u8> {
    let flags = tagged(b"flags", b"raw");
    let value = tagged(b"value", &unsigned(digest));
    named(b"data", &[&flags, &value])
}

pub fn signature_sexp(signature: &[u8; 64]) -> Vec<u8> {
    let r = tagged(b"r", &unsigned(&signature[..32]));
    let s = tagged(b"s", &unsigned(&signature[32..]));
    let ecdsa = named(b"ecdsa", &[&r, &s]);
    named(b"sig-val", &[&ecdsa])
}

fn scan<'a>(api: &'a Api, text: &[u8]) -> Result<Expression<'a>, SignError> {
    let mut sexp = std::ptr::null_mut();
    let mut offset = 0usize;
    let err = unsafe { (api.sexp_sscan)(&mut sexp, &mut offset, text.as_ptr().cast(), text.len()) };
    if err != 0 || sexp.is_null() {
        return Err(SignError::Os(format!("gcry_sexp_sscan failed at {offset} with error {}", err & ERR_CODE_MASK)));
    }
    Ok(Expression { api, sexp })
}

pub fn verify(public_key: &[u8; 65], digest: &[u8; 32], signature: &[u8; 64]) -> Result<bool, SignError> {
    let api = api()?;
    let key = scan(api, &public_key_sexp(public_key))?;
    let data = scan(api, &data_sexp(digest))?;
    let sig = scan(api, &signature_sexp(signature))?;
    let err = unsafe { (api.pk_verify)(sig.sexp, data.sexp, key.sexp) };
    Ok(err & ERR_CODE_MASK == 0)
}
