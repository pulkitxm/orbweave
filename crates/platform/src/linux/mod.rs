mod address;
mod app;
mod capture;
mod cookies;
mod desktop;
mod dispatch;
mod download;
mod ffi;
mod input;
mod layout;
mod menu;
mod messages;
mod navigation;
mod private;
mod registry;
mod runtime;
mod scheme;
mod settle;
mod theme;
mod ui;
mod webview;
mod window;

use std::ffi::c_int;

pub use app::App;
pub use dispatch::Proxy;
pub use scheme::set_chrome_resolver;

use crate::types::Event;
use ffi::{FALSE, Ptr, TRUE, g_main_loop_new, g_main_loop_run, g_unix_signal_add, gtk_init_check, webkit_web_context_get_default};

const SIGNAL_INTERRUPT: c_int = 2;
const SIGNAL_TERMINATE: c_int = 15;

unsafe extern "C" fn on_quit_signal(_data: Ptr) -> c_int {
    runtime::emit(Event::QuitRequested);
    TRUE
}

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    if let Err(error) = ffi::load() {
        eprintln!("orbweave-platform: {error}");
        std::process::exit(1);
    }
    if unsafe { gtk_init_check() } == FALSE {
        eprintln!("orbweave-platform: GTK could not open a display; set DISPLAY or WAYLAND_DISPLAY");
        std::process::exit(1);
    }
    scheme::register(unsafe { webkit_web_context_get_default() });
    let main_loop = unsafe { g_main_loop_new(std::ptr::null_mut(), FALSE) };
    runtime::install(App::new(main_loop), Box::new(handler));
    unsafe {
        g_unix_signal_add(SIGNAL_INTERRUPT, on_quit_signal, std::ptr::null_mut());
        g_unix_signal_add(SIGNAL_TERMINATE, on_quit_signal, std::ptr::null_mut());
    }
    dispatch::idle(|| {
        runtime::emit(Event::Ready);
        theme::watch();
        theme::report();
    });
    unsafe { g_main_loop_run(main_loop) };
    std::process::exit(0)
}
