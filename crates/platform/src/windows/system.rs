use std::path::Path;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::w;

use super::dispatch::message_window;
use super::strings::hstring;
use crate::launch::launchable_external;

const CLIPBOARD_ATTEMPTS: u32 = 10;
const CLIPBOARD_RETRY: std::time::Duration = std::time::Duration::from_millis(10);

pub(crate) fn open_external(url: &str) {
    if !launchable_external(url) {
        return;
    }
    unsafe {
        ShellExecuteW(None, w!("open"), &hstring(url), None, None, SW_SHOWNORMAL);
    }
}

pub(crate) fn reveal_path(path: &Path) {
    let item = unsafe { ILCreateFromPathW(&hstring(&path.to_string_lossy())) };
    if item.is_null() {
        if let Some(parent) = path.parent() {
            open_external(&parent.to_string_lossy());
        }
        return;
    }
    unsafe {
        let _ = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
    }
}

struct Clipboard;

impl Clipboard {
    fn open() -> Option<Self> {
        let owner = message_window();
        for attempt in 0..CLIPBOARD_ATTEMPTS {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Clipboard);
            }
            if attempt + 1 < CLIPBOARD_ATTEMPTS {
                std::thread::sleep(CLIPBOARD_RETRY);
            }
        }
        None
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub(crate) fn clipboard_set(text: &str) {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let Some(_clipboard) = Clipboard::open() else {
        return;
    };
    unsafe {
        if EmptyClipboard().is_err() {
            return;
        }
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) else {
            return;
        };
        let target = GlobalLock(memory).cast::<u16>();
        if target.is_null() {
            let _ = GlobalFree(Some(memory));
            return;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
        let _ = GlobalUnlock(memory);
        if SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))).is_err() {
            let _ = GlobalFree(Some(memory));
        }
    }
}

pub(crate) fn clipboard_get() -> Option<String> {
    let _clipboard = Clipboard::open()?;
    unsafe {
        let handle = GetClipboardData(u32::from(CF_UNICODETEXT.0)).ok()?;
        let memory = HGLOBAL(handle.0);
        let source = GlobalLock(memory).cast::<u16>();
        if source.is_null() {
            return None;
        }
        let capacity = GlobalSize(memory) / 2;
        let units = std::slice::from_raw_parts(source, capacity);
        let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        let _ = GlobalUnlock(memory);
        Some(text)
    }
}
