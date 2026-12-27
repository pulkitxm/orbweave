use super::KeychainError;
use crate::dylib::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::OnceLock;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(120);
const BUS_TIMEOUTS: [c_int; 3] = [4, 12, 20];
const IO_CANCELLED: c_int = 19;
const IO_TIMED_OUT: c_int = 24;

#[repr(C)]
#[derive(Clone, Copy)]
struct SchemaAttribute {
    name: *const c_char,
    kind: c_int,
}

#[repr(C)]
#[allow(dead_code)]
struct Schema {
    name: *const c_char,
    flags: c_int,
    attributes: [SchemaAttribute; 32],
    reserved: c_int,
    reserved_pointers: [*mut c_void; 7],
}

struct SharedSchema(Schema);

unsafe impl Sync for SharedSchema {}

const EMPTY_ATTRIBUTE: SchemaAttribute = SchemaAttribute { name: std::ptr::null(), kind: 0 };
const ATTRIBUTE_STRING: c_int = 0;

const fn attributes() -> [SchemaAttribute; 32] {
    let mut list = [EMPTY_ATTRIBUTE; 32];
    list[0] = SchemaAttribute { name: c"service".as_ptr(), kind: ATTRIBUTE_STRING };
    list[1] = SchemaAttribute { name: c"account".as_ptr(), kind: ATTRIBUTE_STRING };
    list
}

static SCHEMA: SharedSchema = SharedSchema(Schema {
    name: c"app.orbweave.Secret".as_ptr(),
    flags: 0,
    attributes: attributes(),
    reserved: 0,
    reserved_pointers: [std::ptr::null_mut(); 7],
});

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

type StoreFn =
    unsafe extern "C" fn(*const Schema, *const c_char, *const c_char, *const c_char, *mut c_void, *mut *mut GError, ...) -> c_int;
type LookupFn = unsafe extern "C" fn(*const Schema, *mut c_void, *mut *mut GError, ...) -> *mut c_char;
type ClearFn = unsafe extern "C" fn(*const Schema, *mut c_void, *mut *mut GError, ...) -> c_int;

struct Api {
    store: StoreFn,
    lookup: LookupFn,
    clear: ClearFn,
    free_password: unsafe extern "C" fn(*mut c_char),
    free_error: unsafe extern "C" fn(*mut GError),
    error_matches: unsafe extern "C" fn(*const GError, u32, c_int) -> c_int,
    bus_errors: unsafe extern "C" fn() -> u32,
    io_errors: unsafe extern "C" fn() -> u32,
    secret_errors: unsafe extern "C" fn() -> u32,
    new_cancellable: unsafe extern "C" fn() -> *mut c_void,
    cancel: unsafe extern "C" fn(*mut c_void),
    release: unsafe extern "C" fn(*mut c_void),
    _library: Library,
}

fn load() -> Result<Api, String> {
    let library = Library::open(&[c"libsecret-1.so.0", c"libsecret-1.so"])?;
    unsafe {
        Ok(Api {
            store: library.symbol(c"secret_password_store_sync")?,
            lookup: library.symbol(c"secret_password_lookup_sync")?,
            clear: library.symbol(c"secret_password_clear_sync")?,
            free_password: library.symbol(c"secret_password_free")?,
            free_error: library.symbol(c"g_error_free")?,
            error_matches: library.symbol(c"g_error_matches")?,
            bus_errors: library.symbol(c"g_dbus_error_quark")?,
            io_errors: library.symbol(c"g_io_error_quark")?,
            secret_errors: library.symbol(c"secret_error_get_quark")?,
            new_cancellable: library.symbol(c"g_cancellable_new")?,
            cancel: library.symbol(c"g_cancellable_cancel")?,
            release: library.symbol(c"g_object_unref")?,
            _library: library,
        })
    }
}

fn api() -> Result<&'static Api, KeychainError> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| KeychainError::Unsupported(format!("libsecret: {e}")))
}

fn take_error(api: &Api, error: *mut GError) -> Option<KeychainError> {
    if error.is_null() {
        return None;
    }
    unsafe {
        let is = |domain: u32, codes: &[c_int]| codes.iter().any(|code| (api.error_matches)(error, domain, *code) != 0);
        let silent = is((api.bus_errors)(), &BUS_TIMEOUTS) || is((api.io_errors)(), &[IO_TIMED_OUT, IO_CANCELLED]);
        let refused = (*error).domain == (api.secret_errors)();
        let message = if (*error).message.is_null() {
            "unknown error".into()
        } else {
            CStr::from_ptr((*error).message).to_string_lossy().into_owned()
        };
        (api.free_error)(error);
        Some(match (silent, refused) {
            (true, _) => KeychainError::NoAnswer,
            (_, true) => KeychainError::Os(message),
            _ => KeychainError::Unsupported(format!("Secret Service: {message}")),
        })
    }
}

struct Deadline {
    cancellable: *mut c_void,
    api: &'static Api,
    done: Option<Sender<()>>,
    watcher: Option<JoinHandle<()>>,
}

impl Deadline {
    fn start(api: &'static Api) -> Deadline {
        let cancellable = unsafe { (api.new_cancellable)() };
        let (done, ended) = channel();
        let address = cancellable as usize;
        let watch = move || {
            if ended.recv_timeout(PATIENCE) == Err(RecvTimeoutError::Timeout) {
                unsafe { (api.cancel)(address as *mut c_void) };
            }
        };
        let watcher = std::thread::Builder::new().name("keyring-deadline".into()).spawn(watch).ok();
        Deadline { cancellable, api, done: Some(done), watcher }
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        drop(self.done.take());
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        unsafe { (self.api.release)(self.cancellable) };
    }
}

fn c_string(value: &str) -> Result<CString, KeychainError> {
    CString::new(value).map_err(|_| KeychainError::InvalidName("contains a NUL byte".into()))
}

pub fn set(service: &str, account: &str, secret: &[u8]) -> Result<(), KeychainError> {
    let api = api()?;
    let service_c = c_string(service)?;
    let account_c = c_string(account)?;
    let label = c_string(&format!("{service} ({account})"))?;
    let encoded = c_string(&crate::base64::encode(secret))?;
    let deadline = Deadline::start(api);
    let mut error: *mut GError = std::ptr::null_mut();
    let stored = unsafe {
        (api.store)(
            &SCHEMA.0,
            std::ptr::null(),
            label.as_ptr(),
            encoded.as_ptr(),
            deadline.cancellable,
            &mut error,
            c"service".as_ptr(),
            service_c.as_ptr(),
            c"account".as_ptr(),
            account_c.as_ptr(),
            std::ptr::null::<c_char>(),
        )
    };
    if let Some(err) = take_error(api, error) {
        return Err(err);
    }
    if stored == 0 {
        return Err(KeychainError::Os("secret_password_store_sync failed".into()));
    }
    Ok(())
}

pub fn get(service: &str, account: &str) -> Result<Option<Vec<u8>>, KeychainError> {
    let api = api()?;
    let service_c = c_string(service)?;
    let account_c = c_string(account)?;
    let deadline = Deadline::start(api);
    let mut error: *mut GError = std::ptr::null_mut();
    let found = unsafe {
        (api.lookup)(
            &SCHEMA.0,
            deadline.cancellable,
            &mut error,
            c"service".as_ptr(),
            service_c.as_ptr(),
            c"account".as_ptr(),
            account_c.as_ptr(),
            std::ptr::null::<c_char>(),
        )
    };
    if let Some(err) = take_error(api, error) {
        return Err(err);
    }
    if found.is_null() {
        return Ok(None);
    }
    let text = unsafe {
        let text = CStr::from_ptr(found).to_string_lossy().into_owned();
        (api.free_password)(found);
        text
    };
    crate::base64::decode(&text).map(Some).map_err(|_| KeychainError::Os("stored secret is not valid base64".into()))
}

pub fn delete(service: &str, account: &str) -> Result<bool, KeychainError> {
    let api = api()?;
    let service_c = c_string(service)?;
    let account_c = c_string(account)?;
    let deadline = Deadline::start(api);
    let mut error: *mut GError = std::ptr::null_mut();
    let removed = unsafe {
        (api.clear)(
            &SCHEMA.0,
            deadline.cancellable,
            &mut error,
            c"service".as_ptr(),
            service_c.as_ptr(),
            c"account".as_ptr(),
            account_c.as_ptr(),
            std::ptr::null::<c_char>(),
        )
    };
    if let Some(err) = take_error(api, error) {
        return Err(err);
    }
    Ok(removed != 0)
}

pub fn allow_prompts(_allowed: bool) {}
