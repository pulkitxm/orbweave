mod app;
mod capture;
mod cdp;
mod cookies;
mod dispatch;
mod download;
mod environment;
mod events;
mod input;
mod menu;
mod runtime;
mod scheme;
mod scripting;
mod settle;
mod strings;
mod system;
mod webview;
mod window;

use std::io::Write;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GA_ROOT, GetAncestor, GetMessageW, MSG, TranslateMessage, WM_KEYDOWN, WM_SYSKEYDOWN,
};

pub use app::App;
pub use dispatch::Proxy;
pub use scheme::set_chrome_resolver;

use crate::types::Event;

fn shortcut(message: &MSG) -> bool {
    if message.message != WM_KEYDOWN && message.message != WM_SYSKEYDOWN {
        return false;
    }
    let Some(action) = u16::try_from(message.wParam.0).ok().and_then(menu::find_pressed) else {
        return false;
    };
    let root = unsafe { GetAncestor(message.hwnd, GA_ROOT) };
    menu::perform(root, action);
    true
}

fn pump() {
    let mut message = MSG::default();
    loop {
        let status = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if status.0 == 0 || status.0 == -1 {
            return;
        }
        if shortcut(&message) {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(error) = window::register_classes().and_then(|()| dispatch::create_message_window()) {
        eprintln!("orbweave-platform: {error}");
        std::process::exit(70);
    }
    runtime::install(App::new(), Box::new(handler));
    environment::create(|result| runtime::schedule(move |app| app.environment_ready(result)));
    pump();
    if let Some(app) = runtime::shutdown() {
        app.close_all();
    }
    dispatch::forget_timers();
    download::forget();
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::exit(0)
}
