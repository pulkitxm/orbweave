use super::{CryptoError, RawCipher};
use std::ffi::c_void;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

type Stream = *mut c_void;
type Context = *mut c_void;
type ReadProc = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> isize;
type PWriteProc = unsafe extern "C" fn(*mut c_void, *const c_void, usize, i64) -> isize;
type CloseProc = unsafe extern "C" fn(*mut c_void) -> i32;

const PROFILE_SCRYPT_PASSWORD: u32 = 5;
const FIELD_COMPRESSION_ALGORITHM: u32 = 3;
const FIELD_PASSWORD: u32 = 19;
const REPRESENTATION_RAW: u32 = 0;
const COMPRESSION_NONE: u64 = 0;

#[link(name = "AppleArchive")]
unsafe extern "C" {
    fn AACustomByteStreamOpen() -> Stream;
    fn AACustomByteStreamSetData(stream: Stream, data: *mut c_void);
    fn AACustomByteStreamSetCloseProc(stream: Stream, close: Option<CloseProc>);
    fn AACustomByteStreamSetReadProc(stream: Stream, read: Option<ReadProc>);
    fn AACustomByteStreamSetPWriteProc(stream: Stream, pwrite: Option<PWriteProc>);
    fn AAByteStreamWrite(stream: Stream, buf: *const c_void, len: usize) -> isize;
    fn AAByteStreamRead(stream: Stream, buf: *mut c_void, len: usize) -> isize;
    fn AAByteStreamClose(stream: Stream) -> i32;
    fn AEAContextCreateWithProfile(profile: u32) -> Context;
    fn AEAContextCreateWithEncryptedStream(stream: Stream) -> Context;
    fn AEAContextDestroy(context: Context);
    fn AEAContextSetFieldUInt(context: Context, field: u32, value: u64) -> i32;
    fn AEAContextSetFieldBlob(context: Context, field: u32, representation: u32, buf: *const u8, len: usize) -> i32;
    fn AEAEncryptionOutputStreamOpen(stream: Stream, context: Context, flags: u64, threads: i32) -> Stream;
    fn AEADecryptionInputStreamOpen(stream: Stream, context: Context, flags: u64, threads: i32) -> Stream;
}

const CC_ENCRYPT: u32 = 0;
const CC_DECRYPT: u32 = 1;
const CC_ALGORITHM_AES: u32 = 0;
const CC_ALGORITHM_RC4: u32 = 4;

unsafe extern "C" {
    fn CCCrypt(
        operation: u32,
        algorithm: u32,
        options: u32,
        key: *const u8,
        key_len: usize,
        iv: *const u8,
        input: *const u8,
        input_len: usize,
        output: *mut u8,
        output_len: usize,
        written: *mut usize,
    ) -> i32;
}

pub fn raw_cipher(cipher: RawCipher, key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    let operation = if cipher == RawCipher::AesCbcEncrypt { CC_ENCRYPT } else { CC_DECRYPT };
    let algorithm = if cipher == RawCipher::Rc4 { CC_ALGORITHM_RC4 } else { CC_ALGORITHM_AES };
    let iv = if iv.is_empty() { std::ptr::null() } else { iv.as_ptr() };
    let mut out = vec![0u8; data.len()];
    let mut written = 0usize;
    let status = unsafe {
        CCCrypt(operation, algorithm, 0, key.as_ptr(), key.len(), iv, data.as_ptr(), data.len(), out.as_mut_ptr(), out.len(), &mut written)
    };
    if status != 0 || written != data.len() {
        return Err(CryptoError::Os(format!("CCCrypt failed with {status}")));
    }
    data.copy_from_slice(&out);
    Ok(())
}

struct Sink<W> {
    writer: W,
    base: u64,
    error: Option<io::Error>,
}

struct Source<R> {
    reader: R,
    error: Option<io::Error>,
}

unsafe extern "C" fn close_nothing(_: *mut c_void) -> i32 {
    0
}

unsafe extern "C" fn pwrite_into<W: Write + Seek>(arg: *mut c_void, buf: *const c_void, len: usize, offset: i64) -> isize {
    let shared = unsafe { &*arg.cast::<Mutex<Sink<W>>>() };
    let mut sink = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let data = unsafe { std::slice::from_raw_parts(buf.cast::<u8>(), len) };
    let Ok(offset) = u64::try_from(offset) else { return -1 };
    let target = sink.base + offset;
    let result = sink.writer.seek(SeekFrom::Start(target)).and_then(|_| sink.writer.write_all(data));
    match result {
        Ok(()) => len as isize,
        Err(e) => {
            sink.error = Some(e);
            -1
        }
    }
}

unsafe extern "C" fn read_from<R: Read>(arg: *mut c_void, buf: *mut c_void, len: usize) -> isize {
    let shared = unsafe { &*arg.cast::<Mutex<Source<R>>>() };
    let mut source = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let out = unsafe { std::slice::from_raw_parts_mut(buf.cast::<u8>(), len) };
    loop {
        match source.reader.read(out) {
            Ok(n) => return n as isize,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                source.error = Some(e);
                return -1;
            }
        }
    }
}

fn aea_password(password: &str) -> String {
    crate::hash::hex(&crate::sha256(password.as_bytes()))
}

fn password_context(context: Context, password: &str) -> Result<(), CryptoError> {
    let fitted = aea_password(password);
    let status = unsafe { AEAContextSetFieldBlob(context, FIELD_PASSWORD, REPRESENTATION_RAW, fitted.as_ptr(), fitted.len()) };
    if status < 0 {
        return Err(CryptoError::Os(format!("AEAContextSetFieldBlob(password) returned {status}")));
    }
    Ok(())
}

pub struct Sealer<W: Write + Seek> {
    sink: Option<Box<Mutex<Sink<W>>>>,
    raw: Stream,
    encrypted: Stream,
    context: Context,
}

unsafe impl<W: Write + Seek + Send> Send for Sealer<W> {}

impl<W: Write + Seek> Sealer<W> {
    pub fn new(mut writer: W, password: &str) -> Result<Self, CryptoError> {
        let base = writer.stream_position()?;
        let mut sealer = Sealer {
            sink: Some(Box::new(Mutex::new(Sink { writer, base, error: None }))),
            raw: std::ptr::null_mut(),
            encrypted: std::ptr::null_mut(),
            context: std::ptr::null_mut(),
        };
        sealer.context = unsafe { AEAContextCreateWithProfile(PROFILE_SCRYPT_PASSWORD) };
        if sealer.context.is_null() {
            return Err(CryptoError::Os("AEAContextCreateWithProfile failed".into()));
        }
        if unsafe { AEAContextSetFieldUInt(sealer.context, FIELD_COMPRESSION_ALGORITHM, COMPRESSION_NONE) } < 0 {
            return Err(CryptoError::Os("AEAContextSetFieldUInt(compression) failed".into()));
        }
        password_context(sealer.context, password)?;
        sealer.raw = unsafe { AACustomByteStreamOpen() };
        if sealer.raw.is_null() {
            return Err(CryptoError::Os("AACustomByteStreamOpen failed".into()));
        }
        let data = sealer.sink.as_deref().map_or(std::ptr::null(), |m| m as *const Mutex<Sink<W>>);
        unsafe {
            AACustomByteStreamSetData(sealer.raw, data.cast_mut().cast());
            AACustomByteStreamSetCloseProc(sealer.raw, Some(close_nothing));
            AACustomByteStreamSetPWriteProc(sealer.raw, Some(pwrite_into::<W>));
        }
        sealer.encrypted = unsafe { AEAEncryptionOutputStreamOpen(sealer.raw, sealer.context, 0, 0) };
        if sealer.encrypted.is_null() {
            return Err(sealer.take_error().unwrap_or_else(|| CryptoError::Os("AEAEncryptionOutputStreamOpen failed".into())));
        }
        Ok(sealer)
    }

    fn take_error(&self) -> Option<CryptoError> {
        let sink = self.sink.as_ref()?;
        let mut guard = sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.error.take().map(CryptoError::Io)
    }

    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = unsafe { AAByteStreamWrite(self.encrypted, buf.as_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = self.take_error().unwrap_or_else(|| CryptoError::Os(format!("AAByteStreamWrite returned {n}")));
            return Err(err.into());
        }
        Ok(n as usize)
    }

    fn close_streams(&mut self) -> i32 {
        let mut status = 0;
        if !self.encrypted.is_null() {
            status = unsafe { AAByteStreamClose(self.encrypted) };
            self.encrypted = std::ptr::null_mut();
        }
        if !self.raw.is_null() {
            unsafe { AAByteStreamClose(self.raw) };
            self.raw = std::ptr::null_mut();
        }
        if !self.context.is_null() {
            unsafe { AEAContextDestroy(self.context) };
            self.context = std::ptr::null_mut();
        }
        status
    }

    pub fn finish(mut self) -> Result<W, CryptoError> {
        let status = self.close_streams();
        if let Some(err) = self.take_error() {
            return Err(err);
        }
        if status < 0 {
            return Err(CryptoError::Os(format!("closing the encrypted stream returned {status}")));
        }
        let sink = self.sink.take().ok_or_else(|| CryptoError::Os("sealer already finished".into()))?;
        let mut sink = sink.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
        sink.writer.seek(SeekFrom::End(0))?;
        sink.writer.flush()?;
        Ok(sink.writer)
    }
}

impl<W: Write + Seek> Drop for Sealer<W> {
    fn drop(&mut self) {
        self.close_streams();
    }
}

pub struct Opener<R: Read> {
    source: Box<Mutex<Source<R>>>,
    raw: Stream,
    decrypted: Stream,
    context: Context,
}

unsafe impl<R: Read + Send> Send for Opener<R> {}

impl<R: Read> Opener<R> {
    pub fn new(reader: R, password: &str) -> Result<Self, CryptoError> {
        let mut opener = Opener {
            source: Box::new(Mutex::new(Source { reader, error: None })),
            raw: std::ptr::null_mut(),
            decrypted: std::ptr::null_mut(),
            context: std::ptr::null_mut(),
        };
        opener.raw = unsafe { AACustomByteStreamOpen() };
        if opener.raw.is_null() {
            return Err(CryptoError::Os("AACustomByteStreamOpen failed".into()));
        }
        let data: *const Mutex<Source<R>> = &*opener.source;
        unsafe {
            AACustomByteStreamSetData(opener.raw, data.cast_mut().cast());
            AACustomByteStreamSetCloseProc(opener.raw, Some(close_nothing));
            AACustomByteStreamSetReadProc(opener.raw, Some(read_from::<R>));
        }
        opener.context = unsafe { AEAContextCreateWithEncryptedStream(opener.raw) };
        if opener.context.is_null() {
            return Err(opener.take_error().unwrap_or_else(|| CryptoError::Corrupt("not a readable Apple Encrypted Archive".into())));
        }
        password_context(opener.context, password)?;
        opener.decrypted = unsafe { AEADecryptionInputStreamOpen(opener.raw, opener.context, 0, 0) };
        if opener.decrypted.is_null() {
            return Err(opener.take_error().unwrap_or(CryptoError::WrongPassword));
        }
        Ok(opener)
    }

    fn take_error(&self) -> Option<CryptoError> {
        let mut guard = self.source.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.error.take().map(CryptoError::Io)
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = unsafe { AAByteStreamRead(self.decrypted, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = self.take_error().unwrap_or_else(|| CryptoError::Corrupt(format!("decryption failed ({n})")));
            return Err(err.into());
        }
        Ok(n as usize)
    }
}

impl<R: Read> Drop for Opener<R> {
    fn drop(&mut self) {
        unsafe {
            if !self.decrypted.is_null() {
                AAByteStreamClose(self.decrypted);
            }
            if !self.raw.is_null() {
                AAByteStreamClose(self.raw);
            }
            if !self.context.is_null() {
                AEAContextDestroy(self.context);
            }
        }
    }
}
