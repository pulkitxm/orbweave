use super::Engine;
use std::ffi::c_void;
use std::io;

const ALGORITHM_ZLIB: u32 = 0x205;
const OPERATION_ENCODE: u32 = 0;
const OPERATION_DECODE: u32 = 1;
const FLAG_FINALIZE: i32 = 1;
const STATUS_OK: i32 = 0;
const STATUS_END: i32 = 1;
const OUTPUT_CHUNK: usize = 64 * 1024;

#[repr(C)]
struct RawStream {
    dst_ptr: *mut u8,
    dst_size: usize,
    src_ptr: *const u8,
    src_size: usize,
    state: *mut c_void,
}

#[link(name = "compression")]
unsafe extern "C" {
    fn compression_stream_init(stream: *mut RawStream, operation: u32, algorithm: u32) -> i32;
    fn compression_stream_process(stream: *mut RawStream, flags: i32) -> i32;
    fn compression_stream_destroy(stream: *mut RawStream) -> i32;
}

pub struct Stream {
    raw: Box<RawStream>,
    ended: bool,
}

impl Stream {
    fn new(operation: u32) -> io::Result<Self> {
        let mut raw = Box::new(RawStream {
            dst_ptr: std::ptr::null_mut(),
            dst_size: 0,
            src_ptr: std::ptr::null(),
            src_size: 0,
            state: std::ptr::null_mut(),
        });
        if unsafe { compression_stream_init(&mut *raw, operation, ALGORITHM_ZLIB) } != STATUS_OK {
            return Err(io::Error::other("compression_stream_init failed"));
        }
        Ok(Stream { raw, ended: false })
    }

    pub fn encoder() -> io::Result<Self> {
        Self::new(OPERATION_ENCODE)
    }

    pub fn decoder() -> io::Result<Self> {
        Self::new(OPERATION_DECODE)
    }
}

impl Engine for Stream {
    fn process(&mut self, input: &[u8], finish: bool, out: &mut Vec<u8>) -> io::Result<bool> {
        if self.ended {
            return Ok(true);
        }
        let flags = if finish { FLAG_FINALIZE } else { 0 };
        let mut chunk = vec![0u8; OUTPUT_CHUNK];
        self.raw.src_ptr = input.as_ptr();
        self.raw.src_size = input.len();
        loop {
            self.raw.dst_ptr = chunk.as_mut_ptr();
            self.raw.dst_size = chunk.len();
            let status = unsafe { compression_stream_process(&mut *self.raw, flags) };
            let produced = chunk.len() - self.raw.dst_size;
            out.extend_from_slice(&chunk[..produced]);
            match status {
                STATUS_END => {
                    self.ended = true;
                    return Ok(true);
                }
                STATUS_OK => {
                    if self.raw.src_size == 0 && self.raw.dst_size > 0 {
                        return Ok(false);
                    }
                }
                _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "deflate stream is damaged")),
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { compression_stream_destroy(&mut *self.raw) };
    }
}
