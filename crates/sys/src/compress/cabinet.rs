use super::Engine;
use std::ffi::c_void;
use std::io;

const ALGORITHM_XPRESS_HUFF: u32 = 4;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const FRAME: usize = 1 << 20;
const MAX_FRAME: usize = 64 << 20;

#[link(name = "Cabinet")]
unsafe extern "system" {
    fn CreateCompressor(algorithm: u32, allocation: *const c_void, handle: *mut *mut c_void) -> i32;
    fn Compress(handle: *mut c_void, data: *const c_void, len: usize, buffer: *mut c_void, buffer_len: usize, written: *mut usize) -> i32;
    fn CloseCompressor(handle: *mut c_void) -> i32;
    fn CreateDecompressor(algorithm: u32, allocation: *const c_void, handle: *mut *mut c_void) -> i32;
    fn Decompress(handle: *mut c_void, data: *const c_void, len: usize, buffer: *mut c_void, buffer_len: usize, written: *mut usize)
    -> i32;
    fn CloseDecompressor(handle: *mut c_void) -> i32;
}

fn os_error(what: &str) -> io::Error {
    let err = io::Error::last_os_error();
    io::Error::new(err.kind(), format!("{what}: {err}"))
}

pub struct FrameEncoder {
    handle: *mut c_void,
    pending: Vec<u8>,
    ended: bool,
}

impl FrameEncoder {
    pub fn new() -> io::Result<Self> {
        let mut handle = std::ptr::null_mut();
        if unsafe { CreateCompressor(ALGORITHM_XPRESS_HUFF, std::ptr::null(), &mut handle) } == 0 {
            return Err(os_error("CreateCompressor"));
        }
        Ok(FrameEncoder { handle, pending: Vec::new(), ended: false })
    }

    fn emit(&mut self, len: usize, out: &mut Vec<u8>) -> io::Result<()> {
        let frame: Vec<u8> = self.pending.drain(..len).collect();
        let mut needed = 0usize;
        let ok = unsafe { Compress(self.handle, frame.as_ptr().cast(), frame.len(), std::ptr::null_mut(), 0, &mut needed) };
        if ok == 0 && io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) {
            return Err(os_error("Compress size query"));
        }
        let mut buffer = vec![0u8; needed.max(1)];
        let mut written = 0usize;
        if unsafe { Compress(self.handle, frame.as_ptr().cast(), frame.len(), buffer.as_mut_ptr().cast(), buffer.len(), &mut written) } == 0
        {
            return Err(os_error("Compress"));
        }
        let len = u32::try_from(written).map_err(|_| io::Error::other("compressed frame over 4 GiB"))?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&buffer[..written]);
        Ok(())
    }
}

impl Engine for FrameEncoder {
    fn process(&mut self, input: &[u8], finish: bool, out: &mut Vec<u8>) -> io::Result<bool> {
        if self.ended {
            return Ok(true);
        }
        self.pending.extend_from_slice(input);
        while self.pending.len() >= FRAME {
            self.emit(FRAME, out)?;
        }
        if finish {
            if !self.pending.is_empty() {
                let len = self.pending.len();
                self.emit(len, out)?;
            }
            out.extend_from_slice(&0u32.to_le_bytes());
            self.ended = true;
        }
        Ok(self.ended)
    }
}

impl Drop for FrameEncoder {
    fn drop(&mut self) {
        unsafe { CloseCompressor(self.handle) };
    }
}

pub struct FrameDecoder {
    handle: *mut c_void,
    pending: Vec<u8>,
    ended: bool,
}

impl FrameDecoder {
    pub fn new() -> io::Result<Self> {
        let mut handle = std::ptr::null_mut();
        if unsafe { CreateDecompressor(ALGORITHM_XPRESS_HUFF, std::ptr::null(), &mut handle) } == 0 {
            return Err(os_error("CreateDecompressor"));
        }
        Ok(FrameDecoder { handle, pending: Vec::new(), ended: false })
    }

    fn decode_frame(&self, frame: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
        let mut needed = 0usize;
        let ok = unsafe { Decompress(self.handle, frame.as_ptr().cast(), frame.len(), std::ptr::null_mut(), 0, &mut needed) };
        if ok == 0 && io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "xpress frame is damaged"));
        }
        if needed > MAX_FRAME {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "xpress frame is too large"));
        }
        let start = out.len();
        out.resize(start + needed, 0);
        let mut written = 0usize;
        let ok =
            unsafe { Decompress(self.handle, frame.as_ptr().cast(), frame.len(), out[start..].as_mut_ptr().cast(), needed, &mut written) };
        if ok == 0 {
            out.truncate(start);
            return Err(io::Error::new(io::ErrorKind::InvalidData, "xpress frame is damaged"));
        }
        out.truncate(start + written);
        Ok(())
    }
}

impl Engine for FrameDecoder {
    fn process(&mut self, input: &[u8], _finish: bool, out: &mut Vec<u8>) -> io::Result<bool> {
        if self.ended {
            return Ok(true);
        }
        self.pending.extend_from_slice(input);
        loop {
            if self.pending.len() < 4 {
                return Ok(false);
            }
            let len = u32::from_le_bytes([self.pending[0], self.pending[1], self.pending[2], self.pending[3]]) as usize;
            if len == 0 {
                self.pending.clear();
                self.ended = true;
                return Ok(true);
            }
            if len > MAX_FRAME {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "xpress frame length is out of range"));
            }
            if self.pending.len() < 4 + len {
                return Ok(false);
            }
            let frame: Vec<u8> = self.pending.drain(..4 + len).skip(4).collect();
            self.decode_frame(&frame, out)?;
        }
    }
}

impl Drop for FrameDecoder {
    fn drop(&mut self) {
        unsafe { CloseDecompressor(self.handle) };
    }
}
