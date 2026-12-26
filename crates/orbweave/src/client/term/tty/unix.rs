use std::io;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use super::Size;

pub const SIZE_QUERY: &str = "\x1b[16t";
pub const REPORTS_PIXELS: bool = true;

const STDIN: i32 = 0;
const STDOUT: i32 = 1;
const TCSANOW: i32 = 0;
const POLLIN: i16 = 1;
const EINTR: i32 = 4;
#[cfg(target_vendor = "apple")]
const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
#[cfg(not(target_vendor = "apple"))]
const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGQUIT: i32 = 3;
const SIGTERM: i32 = 15;
const SIGTTOU: i32 = 22;
const SIGWINCH: i32 = 28;
const DEFAULT: usize = 0;
const IGNORE: usize = 1;
const ENDINGS: [i32; 4] = [SIGHUP, SIGINT, SIGQUIT, SIGTERM];
const CLEANUP_SECONDS: u32 = 3;

static ENDED_BY: AtomicI32 = AtomicI32::new(0);
static GUARD: Mutex<Option<Guard>> = Mutex::new(None);

#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Termios([u8; 256]);

#[repr(C)]
#[derive(Default)]
struct WinSize {
    rows: u16,
    cols: u16,
    width: u16,
    height: u16,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn isatty(fd: i32) -> i32;
    fn tcgetattr(fd: i32, termios: *mut Termios) -> i32;
    fn tcsetattr(fd: i32, action: i32, termios: *const Termios) -> i32;
    fn cfmakeraw(termios: *mut Termios);
    fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    fn poll(fds: *mut PollFd, count: std::ffi::c_ulong, timeout: i32) -> i32;
    fn read(fd: i32, buffer: *mut std::ffi::c_void, count: usize) -> isize;
    fn write(fd: i32, buffer: *const std::ffi::c_void, count: usize) -> isize;
    fn close(fd: i32) -> i32;
    fn pipe(ends: *mut [i32; 2]) -> i32;
    fn fork() -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn setpgid(pid: i32, group: i32) -> i32;
    fn signal(signal: i32, handler: usize) -> usize;
    fn raise(signal: i32) -> i32;
    fn alarm(seconds: u32) -> u32;
    fn _exit(code: i32) -> !;
}

struct Guard {
    pid: i32,
    release: i32,
}

extern "C" fn on_ending(signal_number: i32) {
    ENDED_BY.store(signal_number, Ordering::SeqCst);
    unsafe {
        alarm(CLEANUP_SECONDS);
        signal(signal_number, DEFAULT);
    }
}

extern "C" fn on_resize(_signal: i32) {}

pub fn asked_to_end() -> bool {
    ENDED_BY.load(Ordering::SeqCst) != 0
}

pub fn end_as_asked() {
    let signal_number = ENDED_BY.load(Ordering::SeqCst);
    if signal_number != 0 {
        unsafe {
            signal(signal_number, DEFAULT);
            raise(signal_number);
        }
    }
}

fn restore(saved: &Termios) {
    unsafe { tcsetattr(STDIN, TCSANOW, saved) };
}

pub struct Raw {
    saved: Termios,
}

impl Raw {
    pub fn enter() -> io::Result<Raw> {
        if unsafe { isatty(STDIN) } != 1 {
            return Err(io::Error::other("standard input is not a terminal"));
        }
        let mut saved = Termios([0; 256]);
        if unsafe { tcgetattr(STDIN, &mut saved) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = saved;
        unsafe { cfmakeraw(&mut raw) };
        if unsafe { tcsetattr(STDIN, TCSANOW, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for signal_number in ENDINGS {
            unsafe { signal(signal_number, on_ending as *const () as usize) };
        }
        unsafe { signal(SIGWINCH, on_resize as *const () as usize) };
        Ok(Raw { saved })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        restore(&self.saved);
        if let Some(guard) = GUARD.lock().unwrap_or_else(PoisonError::into_inner).take() {
            unsafe {
                write(guard.release, [1u8].as_ptr().cast(), 1);
                close(guard.release);
                waitpid(guard.pid, std::ptr::null_mut(), 0);
            }
        }
    }
}

pub fn size() -> Option<Size> {
    let mut size = WinSize::default();
    if unsafe { ioctl(STDOUT, TIOCGWINSZ, &mut size as *mut WinSize) } != 0 || size.cols == 0 || size.rows == 0 {
        return None;
    }
    Some(Size { cols: size.cols, rows: size.rows, width: size.width, height: size.height })
}

pub fn is_terminal() -> bool {
    unsafe { isatty(STDIN) == 1 && isatty(STDOUT) == 1 }
}

pub fn read_input(timeout: Duration, buffer: &mut [u8]) -> io::Result<usize> {
    let mut fd = PollFd { fd: STDIN, events: POLLIN, revents: 0 };
    let wait = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let ready = unsafe { poll(&mut fd, 1, wait) };
    if ready < 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(EINTR) { Ok(0) } else { Err(error) };
    }
    if ready == 0 {
        return Ok(0);
    }
    let count = unsafe { read(STDIN, buffer.as_mut_ptr().cast(), buffer.len()) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    if count == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "standard input closed"));
    }
    Ok(count as usize)
}

fn wait_for_release(ends: [i32; 2]) -> bool {
    let mut byte = [0u8; 1];
    unsafe {
        close(ends[1]);
        loop {
            let count = read(ends[0], byte.as_mut_ptr().cast(), 1);
            if count >= 0 || io::Error::last_os_error().raw_os_error() != Some(EINTR) {
                return count > 0;
            }
        }
    }
}

pub fn on_abrupt_exit(raw: &Raw, leave: fn()) {
    let mut ends = [0; 2];
    if unsafe { pipe(&mut ends) } != 0 {
        return;
    }
    match unsafe { fork() } {
        0 => {
            unsafe { setpgid(0, 0) };
            for signal_number in ENDINGS.into_iter().chain([SIGTTOU]) {
                unsafe { signal(signal_number, IGNORE) };
            }
            if !wait_for_release(ends) {
                leave();
                restore(&raw.saved);
            }
            unsafe { _exit(0) }
        }
        pid => {
            unsafe { close(ends[0]) };
            if pid > 0 {
                *GUARD.lock().unwrap_or_else(PoisonError::into_inner) = Some(Guard { pid, release: ends[1] });
            } else {
                unsafe { close(ends[1]) };
            }
        }
    }
}
