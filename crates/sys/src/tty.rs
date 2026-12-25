use std::io;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

#[cfg(unix)]
mod imp {
    use super::Size;
    use std::io;
    use std::time::Duration;

    const STDIN: i32 = 0;
    const STDOUT: i32 = 1;
    const TCSANOW: i32 = 0;
    const POLLIN: i16 = 1;
    const EINTR: i32 = 4;
    #[cfg(target_vendor = "apple")]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
    #[cfg(not(target_vendor = "apple"))]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;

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
            Ok(Raw { saved })
        }
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            unsafe { tcsetattr(STDIN, TCSANOW, &self.saved) };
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
}

#[cfg(not(unix))]
mod imp {
    use super::Size;
    use std::io;
    use std::time::Duration;

    pub struct Raw;

    impl Raw {
        pub fn enter() -> io::Result<Raw> {
            Err(io::Error::other("terminal mode needs macOS or Linux for now"))
        }
    }

    pub fn size() -> Option<Size> {
        None
    }

    pub fn is_terminal() -> bool {
        false
    }

    pub fn read_input(_timeout: Duration, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("terminal mode needs macOS or Linux for now"))
    }
}

pub use imp::Raw;

pub fn size() -> Option<Size> {
    imp::size()
}

pub fn is_terminal() -> bool {
    imp::is_terminal()
}

pub fn read_input(timeout: Duration, buffer: &mut [u8]) -> io::Result<usize> {
    imp::read_input(timeout, buffer)
}
