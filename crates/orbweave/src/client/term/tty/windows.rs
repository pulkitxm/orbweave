use std::io;
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Console::{
    CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, GetConsoleCP, GetConsoleMode, GetConsoleOutputCP, GetConsoleScreenBufferInfo,
    GetNumberOfConsoleInputEvents, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_HANDLE, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleCP, SetConsoleCtrlHandler, SetConsoleMode, SetConsoleOutputCP, WINDOW_BUFFER_SIZE_EVENT,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::BOOL;

use super::Size;
use super::console::{self, Keys};

pub const SIZE_QUERY: &str = "\x1b[14t\x1b[16t";
pub const REPORTS_PIXELS: bool = false;
const RECORDS: usize = 128;
const UTF8_PAGE: u32 = 65001;
const TOO_OLD: &str = "this console does not understand terminal sequences; it needs Windows 10 version 1703 or later";

struct Saved {
    input: CONSOLE_MODE,
    output: CONSOLE_MODE,
    input_page: u32,
    output_page: u32,
    leave: Option<fn()>,
}

static SAVED: Mutex<Option<Saved>> = Mutex::new(None);
static KEYS: Mutex<Keys> = Mutex::new(Keys::new());
static WATCH: Once = Once::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn console(which: STD_HANDLE) -> io::Result<(HANDLE, CONSOLE_MODE)> {
    let handle = unsafe { GetStdHandle(which) }?;
    let mut mode = CONSOLE_MODE::default();
    unsafe { GetConsoleMode(handle, &mut mode) }?;
    Ok((handle, mode))
}

fn set_mode(which: STD_HANDLE, mode: CONSOLE_MODE) -> io::Result<()> {
    unsafe { SetConsoleMode(GetStdHandle(which)?, mode) }?;
    Ok(())
}

fn restore() {
    let Some(saved) = lock(&SAVED).take() else { return };
    if let Some(leave) = saved.leave {
        leave();
    }
    let _ = set_mode(STD_OUTPUT_HANDLE, saved.output);
    let _ = set_mode(STD_INPUT_HANDLE, saved.input);
    unsafe {
        let _ = SetConsoleOutputCP(saved.output_page);
        let _ = SetConsoleCP(saved.input_page);
    }
}

unsafe extern "system" fn restore_before_exit(_event: u32) -> BOOL {
    if lock(&SAVED).is_some() {
        std::mem::forget(io::stdout().lock());
        restore();
    }
    false.into()
}

fn watch_abrupt_exits() {
    WATCH.call_once(|| {
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            restore();
            report(panic);
        }));
        let _ = unsafe { SetConsoleCtrlHandler(Some(restore_before_exit), true) };
    });
}

pub fn asked_to_end() -> bool {
    false
}

pub fn end_as_asked() {}

pub fn on_abrupt_exit(_raw: &Raw, leave: fn()) {
    if let Some(saved) = lock(&SAVED).as_mut() {
        saved.leave = Some(leave);
    }
}

pub struct Raw;

impl Raw {
    pub fn enter() -> io::Result<Raw> {
        let (_, input) = console(STD_INPUT_HANDLE)?;
        let (_, output) = console(STD_OUTPUT_HANDLE)?;
        let (input_page, output_page) = unsafe { (GetConsoleCP(), GetConsoleOutputCP()) };
        *lock(&SAVED) = Some(Saved { input, output, input_page, output_page, leave: None });
        watch_abrupt_exits();
        let raw = Raw;
        set_mode(STD_OUTPUT_HANDLE, CONSOLE_MODE(console::raw_output(output.0))).map_err(|_| io::Error::other(TOO_OLD))?;
        set_mode(STD_INPUT_HANDLE, CONSOLE_MODE(console::raw_input(input.0))).map_err(|_| io::Error::other(TOO_OLD))?;
        unsafe {
            SetConsoleOutputCP(UTF8_PAGE)?;
            SetConsoleCP(UTF8_PAGE)?;
        }
        Ok(raw)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        restore();
    }
}

pub fn size() -> Option<Size> {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE).ok()?, &mut info) }.ok()?;
    let window = info.srWindow;
    console::window_size(window.Left, window.Top, window.Right, window.Bottom)
}

pub fn is_terminal() -> bool {
    console(STD_INPUT_HANDLE).is_ok() && console(STD_OUTPUT_HANDLE).is_ok()
}

fn read_records(input: HANDLE, keys: &mut Keys) -> io::Result<bool> {
    let mut records = [INPUT_RECORD::default(); RECORDS];
    let mut resized = false;
    loop {
        let (mut read, mut waiting) = (0, 0);
        unsafe { ReadConsoleInputW(input, &mut records, &mut read) }?;
        for record in &records[..read as usize] {
            match u32::from(record.EventType) {
                KEY_EVENT => {
                    let key = unsafe { record.Event.KeyEvent };
                    let unit = unsafe { key.uChar.UnicodeChar };
                    keys.press(key.bKeyDown.as_bool(), key.wVirtualKeyCode, unit, key.wRepeatCount);
                }
                WINDOW_BUFFER_SIZE_EVENT => resized = true,
                _ => {}
            }
        }
        unsafe { GetNumberOfConsoleInputEvents(input, &mut waiting) }?;
        if waiting == 0 {
            return Ok(resized);
        }
    }
}

pub fn read_input(timeout: Duration, buffer: &mut [u8]) -> io::Result<usize> {
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) }?;
    let started = Instant::now();
    let mut keys = lock(&KEYS);
    loop {
        let count = keys.take(buffer);
        if count > 0 {
            return Ok(count);
        }
        let left = timeout.saturating_sub(started.elapsed());
        match unsafe { WaitForSingleObject(input, u32::try_from(left.as_millis()).unwrap_or(u32::MAX - 1)) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(0),
            _ => return Err(io::Error::last_os_error()),
        }
        if read_records(input, &mut keys)? && keys.is_empty() {
            return Ok(0);
        }
    }
}
