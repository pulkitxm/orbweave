use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{Exchange, Head, HttpsError, Sink};
use crate::dylib::Library;

const MESSAGE_NO_REDIRECT: c_uint = 1 << 1;
const IO_ERROR_CANCELLED: c_int = 19;
const IO_ERROR_TIMED_OUT: c_int = 24;
const WATCH: Duration = Duration::from_millis(100);

type Object = *mut c_void;
type HeaderVisitor = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void);

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

struct Api {
    session_new: unsafe extern "C" fn() -> Object,
    session_set_user_agent: unsafe extern "C" fn(Object, *const c_char),
    session_set_timeout: unsafe extern "C" fn(Object, c_uint),
    session_remove_feature_by_type: unsafe extern "C" fn(Object, usize),
    content_decoder_get_type: unsafe extern "C" fn() -> usize,
    message_new: unsafe extern "C" fn(*const c_char, *const c_char) -> Object,
    message_set_flags: unsafe extern "C" fn(Object, c_uint),
    message_get_request_headers: unsafe extern "C" fn(Object) -> Object,
    message_get_response_headers: unsafe extern "C" fn(Object) -> Object,
    message_get_status: unsafe extern "C" fn(Object) -> c_uint,
    headers_replace: unsafe extern "C" fn(Object, *const c_char, *const c_char),
    headers_foreach: unsafe extern "C" fn(Object, HeaderVisitor, *mut c_void),
    session_send: unsafe extern "C" fn(Object, Object, Object, *mut *mut GError) -> Object,
    stream_read: unsafe extern "C" fn(Object, *mut c_void, usize, Object, *mut *mut GError) -> isize,
    stream_close: unsafe extern "C" fn(Object, Object, *mut *mut GError) -> c_int,
    cancellable_new: unsafe extern "C" fn() -> Object,
    cancellable_cancel: unsafe extern "C" fn(Object),
    object_unref: unsafe extern "C" fn(Object),
    error_free: unsafe extern "C" fn(*mut GError),
    #[cfg_attr(not(debug_assertions), expect(dead_code))]
    library: Library,
}

#[cfg(debug_assertions)]
static ONLY_AUTHORITY: OnceLock<usize> = OnceLock::new();

#[cfg(debug_assertions)]
pub fn trust_only(authority: &CStr) -> Result<(), HttpsError> {
    type NewDatabase = unsafe extern "C" fn(*const c_char, *mut *mut GError) -> Object;
    let api = api()?;
    let new: NewDatabase = unsafe { api.library.symbol(c"g_tls_file_database_new") }.map_err(HttpsError::Unsupported)?;
    let mut error: *mut GError = std::ptr::null_mut();
    let database = unsafe { new(authority.as_ptr(), &mut error) };
    if database.is_null() {
        return Err(take_error(api, error, "g_tls_file_database_new"));
    }
    ONLY_AUTHORITY.get_or_init(|| database as usize);
    Ok(())
}

#[cfg(debug_assertions)]
fn apply_only_authority(api: &Api, session: &Unref<'_>) -> Result<(), HttpsError> {
    type SetDatabase = unsafe extern "C" fn(Object, Object);
    let Some(database) = ONLY_AUTHORITY.get() else { return Ok(()) };
    let set: SetDatabase = unsafe { api.library.symbol(c"soup_session_set_tls_database") }.map_err(HttpsError::Unsupported)?;
    unsafe { set(session.object, *database as Object) };
    Ok(())
}

fn load() -> Result<Api, String> {
    let library = Library::open(&[c"libsoup-3.0.so.0", c"libsoup-3.0.so"])?;
    unsafe {
        Ok(Api {
            session_new: library.symbol(c"soup_session_new")?,
            session_set_user_agent: library.symbol(c"soup_session_set_user_agent")?,
            session_set_timeout: library.symbol(c"soup_session_set_timeout")?,
            session_remove_feature_by_type: library.symbol(c"soup_session_remove_feature_by_type")?,
            content_decoder_get_type: library.symbol(c"soup_content_decoder_get_type")?,
            message_new: library.symbol(c"soup_message_new")?,
            message_set_flags: library.symbol(c"soup_message_set_flags")?,
            message_get_request_headers: library.symbol(c"soup_message_get_request_headers")?,
            message_get_response_headers: library.symbol(c"soup_message_get_response_headers")?,
            message_get_status: library.symbol(c"soup_message_get_status")?,
            headers_replace: library.symbol(c"soup_message_headers_replace")?,
            headers_foreach: library.symbol(c"soup_message_headers_foreach")?,
            session_send: library.symbol(c"soup_session_send")?,
            stream_read: library.symbol(c"g_input_stream_read")?,
            stream_close: library.symbol(c"g_input_stream_close")?,
            cancellable_new: library.symbol(c"g_cancellable_new")?,
            cancellable_cancel: library.symbol(c"g_cancellable_cancel")?,
            object_unref: library.symbol(c"g_object_unref")?,
            error_free: library.symbol(c"g_error_free")?,
            library,
        })
    }
}

fn api() -> Result<&'static Api, HttpsError> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| HttpsError::Unsupported(format!("libsoup: {e}")))
}

struct Unref<'a> {
    api: &'a Api,
    object: Object,
}

impl Drop for Unref<'_> {
    fn drop(&mut self) {
        if !self.object.is_null() {
            unsafe { (self.api.object_unref)(self.object) };
        }
    }
}

fn take_error(api: &Api, error: *mut GError, what: &str) -> HttpsError {
    if error.is_null() {
        return HttpsError::Network(format!("{what} failed"));
    }
    let (code, message) = unsafe {
        let e = &*error;
        let message = if e.message.is_null() { String::new() } else { CStr::from_ptr(e.message).to_string_lossy().into_owned() };
        (e.code, message)
    };
    unsafe { (api.error_free)(error) };
    match code {
        IO_ERROR_CANCELLED => HttpsError::Cancelled,
        IO_ERROR_TIMED_OUT => HttpsError::Timeout,
        _ => HttpsError::Network(format!("{what}: {message}")),
    }
}

unsafe extern "C" fn collect(name: *const c_char, value: *const c_char, out: *mut c_void) {
    let out = unsafe { &mut *out.cast::<Vec<(String, String)>>() };
    let text = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
    out.push((text(name).to_ascii_lowercase(), text(value)));
}

fn c_string(text: &str) -> Result<CString, HttpsError> {
    CString::new(text).map_err(|_| HttpsError::InvalidUrl(text.to_string()))
}

struct Watch<'a> {
    started: Instant,
    activity_ms: AtomicU64,
    done: AtomicBool,
    timed_out: AtomicBool,
    cancel: &'a AtomicBool,
}

impl Watch<'_> {
    fn touch(&self) {
        self.activity_ms.store(self.started.elapsed().as_millis() as u64, Ordering::Relaxed);
    }
}

pub(crate) fn exchange(exchange: &Exchange<'_>, sink: &mut dyn Sink) -> Result<(), HttpsError> {
    let api = api()?;
    let session = Unref { api, object: unsafe { (api.session_new)() } };
    if session.object.is_null() {
        return Err(HttpsError::Unsupported("soup_session_new failed".into()));
    }
    let agent = exchange.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.as_str()).unwrap_or("orbweave");
    let agent = c_string(agent)?;
    unsafe {
        (api.session_set_user_agent)(session.object, agent.as_ptr());
        (api.session_set_timeout)(session.object, exchange.timeout.as_secs().clamp(1, u32::MAX as u64) as c_uint);
        (api.session_remove_feature_by_type)(session.object, (api.content_decoder_get_type)());
    }
    #[cfg(debug_assertions)]
    apply_only_authority(api, &session)?;
    let url = c_string(&exchange.url.to_string())?;
    let message = Unref { api, object: unsafe { (api.message_new)(c"GET".as_ptr(), url.as_ptr()) } };
    if message.object.is_null() {
        return Err(HttpsError::InvalidUrl(exchange.url.to_string()));
    }
    unsafe { (api.message_set_flags)(message.object, MESSAGE_NO_REDIRECT) };
    let request_headers = unsafe { (api.message_get_request_headers)(message.object) };
    for (name, value) in exchange.headers {
        if name.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        let (name, value) = (c_string(name)?, c_string(value)?);
        unsafe { (api.headers_replace)(request_headers, name.as_ptr(), value.as_ptr()) };
    }
    if exchange.cancelled() {
        return Err(HttpsError::Cancelled);
    }
    let cancellable = Unref { api, object: unsafe { (api.cancellable_new)() } };
    let watch = Watch {
        started: Instant::now(),
        activity_ms: AtomicU64::new(0),
        done: AtomicBool::new(false),
        timed_out: AtomicBool::new(false),
        cancel: exchange.cancel,
    };
    let idle = exchange.timeout.as_millis() as u64;
    let target = cancellable.object as usize;
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !watch.done.load(Ordering::Relaxed) {
                std::thread::sleep(WATCH);
                let quiet = (watch.started.elapsed().as_millis() as u64).saturating_sub(watch.activity_ms.load(Ordering::Relaxed));
                let expired = quiet > idle;
                if watch.cancel.load(Ordering::Relaxed) || expired {
                    watch.timed_out.store(expired, Ordering::Relaxed);
                    unsafe { (api.cancellable_cancel)(target as Object) };
                    return;
                }
            }
        });
        let result = transfer(api, &session, &message, &cancellable, &watch, sink);
        watch.done.store(true, Ordering::Relaxed);
        match result {
            Err(HttpsError::Cancelled) if watch.timed_out.load(Ordering::Relaxed) => Err(HttpsError::Timeout),
            other => other,
        }
    })
}

fn transfer(
    api: &Api,
    session: &Unref<'_>,
    message: &Unref<'_>,
    cancellable: &Unref<'_>,
    watch: &Watch<'_>,
    sink: &mut dyn Sink,
) -> Result<(), HttpsError> {
    let mut error: *mut GError = std::ptr::null_mut();
    let stream = Unref { api, object: unsafe { (api.session_send)(session.object, message.object, cancellable.object, &mut error) } };
    if stream.object.is_null() {
        return Err(take_error(api, error, "soup_session_send"));
    }
    watch.touch();
    let status = unsafe { (api.message_get_status)(message.object) };
    let mut headers: Vec<(String, String)> = Vec::new();
    unsafe {
        (api.headers_foreach)(
            (api.message_get_response_headers)(message.object),
            collect,
            (&mut headers as *mut Vec<(String, String)>).cast(),
        )
    };
    let head = Head { status: u16::try_from(status).unwrap_or(0), headers, final_url: String::new() };
    let keep_reading = sink.head(&head)?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut outcome = Ok(());
    if keep_reading {
        loop {
            let mut error: *mut GError = std::ptr::null_mut();
            let n = unsafe { (api.stream_read)(stream.object, buffer.as_mut_ptr().cast(), buffer.len(), cancellable.object, &mut error) };
            if n < 0 {
                outcome = Err(take_error(api, error, "g_input_stream_read"));
                break;
            }
            if n == 0 {
                break;
            }
            watch.touch();
            if let Err(e) = sink.data(&buffer[..n as usize]) {
                outcome = Err(e);
                break;
            }
        }
    }
    let mut error: *mut GError = std::ptr::null_mut();
    unsafe { (api.stream_close)(stream.object, std::ptr::null_mut(), &mut error) };
    if !error.is_null() {
        unsafe { (api.error_free)(error) };
    }
    outcome
}
