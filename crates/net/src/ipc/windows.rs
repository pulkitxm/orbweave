use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::sync::lock;

type Handle = *mut c_void;
type Bool = i32;

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
const PIPE_TYPE_MESSAGE: u32 = 0x0000_0004;
const PIPE_READMODE_BYTE: u32 = 0;
const PIPE_WAIT: u32 = 0;
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
const BUFFER_SIZE: u32 = 64 * 1024;

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_BROKEN_PIPE: i32 = 109;
const ERROR_PIPE_BUSY: i32 = 231;
const ERROR_NO_DATA: i32 = 232;
const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
const ERROR_PIPE_CONNECTED: i32 = 535;
const ERROR_IO_PENDING: i32 = 997;

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: Handle,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer_size: u32,
        in_buffer_size: u32,
        default_timeout: u32,
        security: *const c_void,
    ) -> Handle;
    fn ConnectNamedPipe(pipe: Handle, overlapped: *mut Overlapped) -> Bool;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share_mode: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn WaitNamedPipeW(name: *const u16, timeout_ms: u32) -> Bool;
    fn ReadFile(file: Handle, buffer: *mut c_void, len: u32, read: *mut u32, overlapped: *mut Overlapped) -> Bool;
    fn WriteFile(file: Handle, buffer: *const c_void, len: u32, written: *mut u32, overlapped: *mut Overlapped) -> Bool;
    fn GetOverlappedResult(file: Handle, overlapped: *const Overlapped, transferred: *mut u32, wait: Bool) -> Bool;
    fn FlushFileBuffers(file: Handle) -> Bool;
    fn CreateEventW(security: *const c_void, manual_reset: Bool, initial_state: Bool, name: *const u16) -> Handle;
    fn GetNamedPipeClientProcessId(pipe: Handle, pid: *mut u32) -> Bool;
    fn GetNamedPipeServerProcessId(pipe: Handle, pid: *mut u32) -> Bool;
}

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain(std::iter::once(0)).collect()
}

fn new_event() -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn overlapped_for(event: &OwnedHandle) -> Overlapped {
    Overlapped { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event: event.as_raw_handle() }
}

fn finish_overlapped(handle: Handle, started: Bool, overlapped: &Overlapped) -> io::Result<usize> {
    if started == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING) {
            return Err(error);
        }
    }
    wait_overlapped(handle, overlapped)
}

fn wait_overlapped(handle: Handle, overlapped: &Overlapped) -> io::Result<usize> {
    let mut transferred = 0u32;
    let ok = unsafe { GetOverlappedResult(handle, overlapped, &mut transferred, 1) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(transferred as usize)
}

fn create_instance(name: &[u16], first: bool) -> io::Result<OwnedHandle> {
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_MESSAGE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let handle = unsafe {
        CreateNamedPipeW(name.as_ptr(), open_mode, pipe_mode, PIPE_UNLIMITED_INSTANCES, BUFFER_SIZE, BUFFER_SIZE, 0, ptr::null())
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        if first && matches!(error.raw_os_error(), Some(ERROR_ACCESS_DENIED) | Some(ERROR_PIPE_BUSY)) {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "another process owns this named pipe"));
        }
        return Err(error);
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub struct IpcListener {
    name: String,
    wide_name: Vec<u16>,
    pending: Mutex<Option<OwnedHandle>>,
}

impl IpcListener {
    pub fn bind(name: &str) -> io::Result<IpcListener> {
        let wide_name = wide(name);
        let first = create_instance(&wide_name, true)?;
        Ok(IpcListener { name: name.to_owned(), wide_name, pending: Mutex::new(Some(first)) })
    }

    pub fn name(&self) -> String {
        self.name.clone()
    }

    pub fn accept(&self) -> io::Result<IpcStream> {
        let instance = match lock(&self.pending).take() {
            Some(handle) => handle,
            None => create_instance(&self.wide_name, false)?,
        };
        *lock(&self.pending) = create_instance(&self.wide_name, false).ok();
        let event = new_event()?;
        let mut overlapped = overlapped_for(&event);
        let raw = instance.as_raw_handle();
        let started = unsafe { ConnectNamedPipe(raw, &mut overlapped) };
        if started == 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(ERROR_PIPE_CONNECTED) => {}
                Some(ERROR_IO_PENDING) => {
                    wait_overlapped(raw, &overlapped)?;
                }
                _ => return Err(error),
            }
        }
        IpcStream::from_handle(instance, Side::Server)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Server,
    Client,
}

#[derive(Debug)]
struct Pipe {
    handle: OwnedHandle,
    read_event: Mutex<OwnedHandle>,
    write_event: Mutex<OwnedHandle>,
    side: Side,
}

impl Pipe {
    fn raw(&self) -> Handle {
        self.handle.as_raw_handle()
    }

    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let event = lock(&self.read_event);
        let mut overlapped = overlapped_for(&event);
        let len = buf.len().min(u32::MAX as usize) as u32;
        let started = unsafe { ReadFile(self.raw(), buf.as_mut_ptr().cast(), len, ptr::null_mut(), &mut overlapped) };
        match finish_overlapped(self.raw(), started, &overlapped) {
            Err(e) if matches!(e.raw_os_error(), Some(ERROR_BROKEN_PIPE) | Some(ERROR_PIPE_NOT_CONNECTED)) => Ok(0),
            other => other,
        }
    }

    fn write(&self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.send(buf)
    }

    fn send(&self, buf: &[u8]) -> io::Result<usize> {
        let event = lock(&self.write_event);
        let mut overlapped = overlapped_for(&event);
        let len = buf.len().min(u32::MAX as usize) as u32;
        let started = unsafe { WriteFile(self.raw(), buf.as_ptr().cast(), len, ptr::null_mut(), &mut overlapped) };
        match finish_overlapped(self.raw(), started, &overlapped) {
            Err(e) if matches!(e.raw_os_error(), Some(ERROR_NO_DATA) | Some(ERROR_BROKEN_PIPE)) => {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, e))
            }
            other => other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct IpcStream {
    pipe: Arc<Pipe>,
}

impl IpcStream {
    fn from_handle(handle: OwnedHandle, side: Side) -> io::Result<IpcStream> {
        let pipe = Pipe { handle, read_event: Mutex::new(new_event()?), write_event: Mutex::new(new_event()?), side };
        Ok(IpcStream { pipe: Arc::new(pipe) })
    }

    pub fn connect(name: &str) -> io::Result<IpcStream> {
        Self::connect_timeout(name, Duration::from_secs(5))
    }

    pub fn connect_timeout(name: &str, timeout: Duration) -> io::Result<IpcStream> {
        let wide_name = wide(name);
        let deadline = Instant::now() + timeout;
        loop {
            let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
            let handle = unsafe {
                CreateFileW(wide_name.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, ptr::null(), OPEN_EXISTING, flags, ptr::null_mut())
            };
            if handle != INVALID_HANDLE_VALUE {
                return IpcStream::from_handle(unsafe { OwnedHandle::from_raw_handle(handle) }, Side::Client);
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_PIPE_BUSY) || Instant::now() >= deadline {
                return Err(error);
            }
            let wait_ms = deadline.saturating_duration_since(Instant::now()).as_millis().clamp(1, 1000) as u32;
            unsafe { WaitNamedPipeW(wide_name.as_ptr(), wait_ms) };
        }
    }

    pub fn try_clone(&self) -> io::Result<IpcStream> {
        Ok(self.clone())
    }

    pub fn shutdown_write(&self) -> io::Result<()> {
        if unsafe { FlushFileBuffers(self.pipe.raw()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        self.pipe.send(&[]).map(|_| ())
    }

    pub fn peer_process_id(&self) -> io::Result<u32> {
        let mut pid = 0u32;
        let ok = match self.pipe.side {
            Side::Server => unsafe { GetNamedPipeClientProcessId(self.pipe.raw(), &mut pid) },
            Side::Client => unsafe { GetNamedPipeServerProcessId(self.pipe.raw(), &mut pid) },
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }
}

impl Read for IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.pipe.read(buf)
    }
}

impl Write for IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pipe.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for &IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.pipe.read(buf)
    }
}

impl Write for &IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pipe.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
