#[cfg(target_os = "linux")]
mod x11 {
    use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};

    type Handle = *mut c_void;

    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> Handle;
        fn dlsym(handle: Handle, symbol: *const c_char) -> Handle;
    }

    const RTLD_LAZY: c_int = 1;
    const LEFT_BUTTON: c_uint = 1;
    const CONTROL: c_ulong = 0xffe3;
    const TAB: c_ulong = 0xff09;

    pub struct Keyboard {
        display: Handle,
        close: unsafe extern "C" fn(Handle) -> c_int,
        flush: unsafe extern "C" fn(Handle) -> c_int,
        keycode: unsafe extern "C" fn(Handle, c_ulong) -> u8,
        key: unsafe extern "C" fn(Handle, c_uint, c_int, c_ulong) -> c_int,
        button: unsafe extern "C" fn(Handle, c_uint, c_int, c_ulong) -> c_int,
        motion: unsafe extern "C" fn(Handle, c_int, c_int, c_int, c_ulong) -> c_int,
    }

    unsafe impl Send for Keyboard {}

    fn library(name: &CStr) -> Result<Handle, String> {
        let handle = unsafe { dlopen(name.as_ptr(), RTLD_LAZY) };
        if handle.is_null() { Err(format!("{} is not installed", name.to_string_lossy())) } else { Ok(handle) }
    }

    fn symbol(library: Handle, name: &CStr) -> Result<Handle, String> {
        let symbol = unsafe { dlsym(library, name.as_ptr()) };
        if symbol.is_null() { Err(format!("{} is missing", name.to_string_lossy())) } else { Ok(symbol) }
    }

    impl Keyboard {
        pub fn open() -> Result<Keyboard, String> {
            let (x11, xtst) = (library(c"libX11.so.6")?, library(c"libXtst.so.6")?);
            let open = symbol(x11, c"XOpenDisplay")?;
            let display = unsafe { std::mem::transmute::<Handle, unsafe extern "C" fn(*const c_char) -> Handle>(open)(std::ptr::null()) };
            if display.is_null() {
                return Err("no X11 display takes key events".into());
            }
            unsafe {
                Ok(Keyboard {
                    display,
                    close: std::mem::transmute::<Handle, unsafe extern "C" fn(Handle) -> c_int>(symbol(x11, c"XCloseDisplay")?),
                    flush: std::mem::transmute::<Handle, unsafe extern "C" fn(Handle) -> c_int>(symbol(x11, c"XFlush")?),
                    keycode: std::mem::transmute::<Handle, unsafe extern "C" fn(Handle, c_ulong) -> u8>(symbol(x11, c"XKeysymToKeycode")?),
                    key: std::mem::transmute::<Handle, unsafe extern "C" fn(Handle, c_uint, c_int, c_ulong) -> c_int>(symbol(
                        xtst,
                        c"XTestFakeKeyEvent",
                    )?),
                    button: std::mem::transmute::<Handle, unsafe extern "C" fn(Handle, c_uint, c_int, c_ulong) -> c_int>(symbol(
                        xtst,
                        c"XTestFakeButtonEvent",
                    )?),
                    motion: std::mem::transmute::<Handle, unsafe extern "C" fn(Handle, c_int, c_int, c_int, c_ulong) -> c_int>(symbol(
                        xtst,
                        c"XTestFakeMotionEvent",
                    )?),
                })
            }
        }

        fn stroke(&self, keysym: c_ulong, down: bool) {
            unsafe {
                let code = (self.keycode)(self.display, keysym);
                (self.key)(self.display, c_uint::from(code), c_int::from(down), 0);
            }
        }

        fn send(&self) {
            unsafe { (self.flush)(self.display) };
        }

        pub fn letter(&self, letter: u8) {
            self.stroke(c_ulong::from(letter), true);
            self.stroke(c_ulong::from(letter), false);
            self.send();
        }

        pub fn next_tab(&self) {
            self.stroke(CONTROL, true);
            self.stroke(TAB, true);
            self.stroke(TAB, false);
            self.stroke(CONTROL, false);
            self.send();
        }

        pub fn click(&self, x: i32, y: i32) {
            unsafe {
                (self.motion)(self.display, -1, x, y, 0);
                (self.button)(self.display, LEFT_BUTTON, 1, 0);
                (self.button)(self.display, LEFT_BUTTON, 0, 0);
            }
            self.send();
        }
    }

    impl Drop for Keyboard {
        fn drop(&mut self) {
            unsafe { (self.close)(self.display) };
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod x11 {
    pub struct Keyboard;

    impl Keyboard {
        pub fn open() -> Result<Keyboard, String> {
            Err("the harness sends key events on Linux with X11 only".into())
        }

        pub fn letter(&self, _letter: u8) {}

        pub fn next_tab(&self) {}

        pub fn click(&self, _x: i32, _y: i32) {}
    }
}

pub use x11::Keyboard;
