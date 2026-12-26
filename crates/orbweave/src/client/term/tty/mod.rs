#[cfg(any(windows, test))]
mod console;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::{REPORTS_PIXELS, Raw, SIZE_QUERY, asked_to_end, end_as_asked, is_terminal, on_abrupt_exit, read_input, size};
#[cfg(windows)]
pub use windows::{REPORTS_PIXELS, Raw, SIZE_QUERY, asked_to_end, end_as_asked, is_terminal, on_abrupt_exit, read_input, size};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}
