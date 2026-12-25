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
#[path = "../unsupported/browse.rs"]
mod slice_browse;
#[path = "../unsupported/data.rs"]
mod slice_data;
#[path = "../unsupported/env.rs"]
mod slice_env;
#[path = "../unsupported/page.rs"]
mod slice_page;
#[path = "../unsupported/surfaces.rs"]
mod slice_surfaces;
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

const UNSUPPORTED: &str = "unsupported_on_platform: this feature is not built for this platform yet";
pub use dispatch::Proxy;
pub use scheme::set_chrome_resolver;

use crate::launch::{LaunchItem, launch_items, windows_file_url};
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

fn launch_urls() -> Vec<String> {
    launch_items(std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()), |path| std::path::Path::new(path).exists())
        .into_iter()
        .filter_map(|item| match item {
            LaunchItem::Url(url) => Some(url),
            LaunchItem::Path(path) => std::path::absolute(&path).ok().map(|path| windows_file_url(&path.to_string_lossy())),
        })
        .collect()
}

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(error) = window::register_classes().and_then(|()| dispatch::create_message_window()) {
        eprintln!("orbweave-platform: {error}");
        std::process::exit(70);
    }
    runtime::install(App::new(), Box::new(handler));
    let urls = launch_urls();
    environment::create(move |result| {
        runtime::schedule(move |app| {
            app.environment_ready(result);
            if !urls.is_empty() {
                runtime::emit(Event::OpenUrls(urls));
            }
        })
    });
    pump();
    std::mem::forget(runtime::shutdown());
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::exit(0)
}
