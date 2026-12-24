use super::Engine;
use crate::dylib::Library;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::io;
use std::sync::OnceLock;

const Z_OK: c_int = 0;
const Z_STREAM_END: c_int = 1;
const Z_BUF_ERROR: c_int = -5;
const Z_NO_FLUSH: c_int = 0;
const Z_FINISH: c_int = 4;
const Z_DEFLATED: c_int = 8;
const Z_DEFAULT_STRATEGY: c_int = 0;
const RAW_WINDOW_BITS: c_int = -15;
const MEM_LEVEL: c_int = 8;
const LEVEL: c_int = 6;
const OUTPUT_CHUNK: usize = 64 * 1024;
const VERSION: &std::ffi::CStr = c"1.2.11";

#[repr(C)]
#[allow(dead_code)]
struct ZStream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: c_ulong,
    next_out: *mut u8,
    avail_out: c_uint,
    total_out: c_ulong,
    msg: *const c_char,
    state: *mut c_void,
    zalloc: *mut c_void,
    zfree: *mut c_void,
    opaque: *mut c_void,
    data_type: c_int,
    adler: c_ulong,
    reserved: c_ulong,
}

struct Api {
    deflate_init: unsafe extern "C" fn(*mut ZStream, c_int, c_int, c_int, c_int, c_int, *const c_char, c_int) -> c_int,
    deflate: unsafe extern "C" fn(*mut ZStream, c_int) -> c_int,
    deflate_end: unsafe extern "C" fn(*mut ZStream) -> c_int,
    inflate_init: unsafe extern "C" fn(*mut ZStream, c_int, *const c_char, c_int) -> c_int,
    inflate: unsafe extern "C" fn(*mut ZStream, c_int) -> c_int,
    inflate_end: unsafe extern "C" fn(*mut ZStream) -> c_int,
    _library: Library,
}

fn load() -> Result<Api, String> {
    let library = Library::open(&[c"libz.so.1", c"libz.so"])?;
    unsafe {
        Ok(Api {
            deflate_init: library.symbol(c"deflateInit2_")?,
            deflate: library.symbol(c"deflate")?,
            deflate_end: library.symbol(c"deflateEnd")?,
            inflate_init: library.symbol(c"inflateInit2_")?,
            inflate: library.symbol(c"inflate")?,
            inflate_end: library.symbol(c"inflateEnd")?,
            _library: library,
        })
    }
}

fn api() -> io::Result<&'static Api> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(|e| io::Error::new(io::ErrorKind::Unsupported, format!("zlib: {e}")))
}

pub struct Stream {
    api: &'static Api,
    raw: Box<ZStream>,
    encode: bool,
    ended: bool,
}

fn empty_stream() -> Box<ZStream> {
    Box::new(ZStream {
        next_in: std::ptr::null(),
        avail_in: 0,
        total_in: 0,
        next_out: std::ptr::null_mut(),
        avail_out: 0,
        total_out: 0,
        msg: std::ptr::null(),
        state: std::ptr::null_mut(),
        zalloc: std::ptr::null_mut(),
        zfree: std::ptr::null_mut(),
        opaque: std::ptr::null_mut(),
        data_type: 0,
        adler: 0,
        reserved: 0,
    })
}

impl Stream {
    pub fn encoder() -> io::Result<Self> {
        let api = api()?;
        let mut raw = empty_stream();
        let size = std::mem::size_of::<ZStream>() as c_int;
        let status = unsafe {
            (api.deflate_init)(&mut *raw, LEVEL, Z_DEFLATED, RAW_WINDOW_BITS, MEM_LEVEL, Z_DEFAULT_STRATEGY, VERSION.as_ptr(), size)
        };
        if status != Z_OK {
            return Err(io::Error::other(format!("deflateInit2 returned {status}")));
        }
        Ok(Stream { api, raw, encode: true, ended: false })
    }

    pub fn decoder() -> io::Result<Self> {
        let api = api()?;
        let mut raw = empty_stream();
        let size = std::mem::size_of::<ZStream>() as c_int;
        let status = unsafe { (api.inflate_init)(&mut *raw, RAW_WINDOW_BITS, VERSION.as_ptr(), size) };
        if status != Z_OK {
            return Err(io::Error::other(format!("inflateInit2 returned {status}")));
        }
        Ok(Stream { api, raw, encode: false, ended: false })
    }
}

impl Engine for Stream {
    fn process(&mut self, input: &[u8], finish: bool, out: &mut Vec<u8>) -> io::Result<bool> {
        if self.ended {
            return Ok(true);
        }
        let mut chunk = vec![0u8; OUTPUT_CHUNK];
        let mut offset = 0usize;
        loop {
            let take = (input.len() - offset).min(c_uint::MAX as usize);
            self.raw.next_in = input[offset..].as_ptr();
            self.raw.avail_in = take as c_uint;
            self.raw.next_out = chunk.as_mut_ptr();
            self.raw.avail_out = chunk.len() as c_uint;
            let flush = if self.encode && finish && offset + take == input.len() { Z_FINISH } else { Z_NO_FLUSH };
            let status = unsafe {
                if self.encode { (self.api.deflate)(&mut *self.raw, flush) } else { (self.api.inflate)(&mut *self.raw, Z_NO_FLUSH) }
            };
            let consumed = take - self.raw.avail_in as usize;
            offset += consumed;
            let produced = chunk.len() - self.raw.avail_out as usize;
            out.extend_from_slice(&chunk[..produced]);
            match status {
                Z_STREAM_END => {
                    self.ended = true;
                    return Ok(true);
                }
                Z_OK | Z_BUF_ERROR => {
                    let out_room = self.raw.avail_out > 0;
                    if offset == input.len() && out_room && !(self.encode && finish) {
                        return Ok(false);
                    }
                    if status == Z_BUF_ERROR && consumed == 0 && produced == 0 {
                        return Ok(false);
                    }
                }
                other => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("zlib returned {other}"))),
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            if self.encode {
                (self.api.deflate_end)(&mut *self.raw);
            } else {
                (self.api.inflate_end)(&mut *self.raw);
            }
        }
    }
}
