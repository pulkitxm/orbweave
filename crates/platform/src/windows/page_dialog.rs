use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DLGTEMPLATE, DialogBoxIndirectParamW, EndDialog, GetDlgItemTextW, GetWindowLongPtrW, IDCANCEL, IDOK, MB_OK, MB_OKCANCEL, MessageBoxW,
    SetDlgItemTextW, SetWindowLongPtrW, SetWindowTextW, WINDOW_LONG_PTR_INDEX, WM_COMMAND, WM_INITDIALOG,
};

use super::dispatch;
use super::strings::hstring;
use super::window::instance;
use crate::page_question::{self, Question};
use crate::prompt_template::{FIELD, MESSAGE, template};
use crate::types::{DialogKind, Parent, WebViewId};

const LONGEST_ANSWER: usize = 32 * 1024;
const USER_DATA: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(16);

struct Prompt {
    title: String,
    message: String,
    text: String,
}

unsafe extern "system" fn prompt_proc(dialog: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    match message {
        WM_INITDIALOG => {
            unsafe { SetWindowLongPtrW(dialog, USER_DATA, lparam.0) };
            if let Some(prompt) = unsafe { (lparam.0 as *const Prompt).as_ref() } {
                unsafe {
                    let _ = SetWindowTextW(dialog, &hstring(&prompt.title));
                    let _ = SetDlgItemTextW(dialog, i32::from(MESSAGE), &hstring(&prompt.message));
                    let _ = SetDlgItemTextW(dialog, i32::from(FIELD), &hstring(&prompt.text));
                }
            }
            1
        }
        WM_COMMAND => {
            let command = (wparam.0 & 0xFFFF) as i32;
            if command != IDOK.0 && command != IDCANCEL.0 {
                return 0;
            }
            if command == IDOK.0
                && let Some(prompt) = unsafe { (GetWindowLongPtrW(dialog, USER_DATA) as *mut Prompt).as_mut() }
            {
                let mut text = vec![0u16; LONGEST_ANSWER];
                let length = unsafe { GetDlgItemTextW(dialog, i32::from(FIELD), &mut text) } as usize;
                prompt.text = String::from_utf16_lossy(&text[..length]);
            }
            let _ = unsafe { EndDialog(dialog, command as isize) };
            1
        }
        _ => 0,
    }
}

fn show(owner: HWND, title: String, question: Question) {
    let Question { kind, message, default, answer } = question;
    if kind == DialogKind::Prompt {
        let mut prompt = Prompt { title, message, text: default };
        let template = template();
        let closed = unsafe {
            DialogBoxIndirectParamW(
                Some(instance()),
                template.as_ptr().cast::<DLGTEMPLATE>(),
                Some(owner),
                Some(prompt_proc),
                LPARAM(std::ptr::from_mut(&mut prompt) as isize),
            )
        };
        return answer((closed == IDOK.0 as isize).then_some(prompt.text));
    }
    let buttons = if kind == DialogKind::Alert { MB_OK } else { MB_OKCANCEL };
    let chosen = unsafe { MessageBoxW(Some(owner), &hstring(&message), &hstring(&title), buttons) };
    answer((chosen == IDOK).then(String::new));
}

impl super::App {
    pub fn show_dialog_in_page(&mut self, page: WebViewId) -> bool {
        let owner = match self.webviews.get(&page).map(|entry| entry.parent) {
            Some(Parent::Window(window)) if !crate::hidden::is_hidden() => self.windows.get(&window).copied(),
            _ => None,
        };
        let Some((owner, question)) = owner.and_then(|owner| Some((owner, page_question::take(page)?))) else {
            return false;
        };
        let title = page_question::title(question.kind, &self.url(page).unwrap_or_default());
        dispatch::after(Duration::ZERO, move || show(owner, title, question));
        true
    }
}
