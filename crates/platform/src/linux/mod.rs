mod accessible;
mod address;
mod app;
mod asked;
mod browse;
mod capture;
mod cookies;
mod data;
pub(crate) mod default_browser;
mod desktop;
mod dispatch;
mod download;
mod env;
mod ffi;
mod ffi_env;
mod ffi_filters;
mod ffi_page;
mod filters;
mod fullscreen;
mod identity;
mod input;
mod layout;
mod main_loop;
mod memory_pressure;
mod menu;
mod messages;
mod navigation;
mod page;
mod page_process;
mod pdf;
mod pick;
mod presented;
mod private;
mod reader;
mod record;
mod registry;
mod runtime;
mod sandbox;
mod scheme;
mod session_bus;
mod settle;
mod test_network;
mod theme;
mod ui;
mod upgrade;
mod webview;
mod window;

use std::ffi::c_int;
use std::io::Write;

pub use app::App;

pub use dispatch::Proxy;
pub(crate) use main_loop::watch as watch_main_loop;
pub(crate) use pdf::text as pdf_text;
pub(crate) use record::find_encoder_when_asked;
pub use scheme::set_chrome_resolver;

use crate::types::Event;
use ffi::{FALSE, Ptr, TRUE, g_main_loop_new, g_main_loop_run, g_unix_signal_add, gtk_init_check, webkit_web_context_get_default};

const CORES_VARIABLE: &str = "WTF_numberOfProcessorCores";
const SIGNAL_INTERRUPT: c_int = 2;
const SIGNAL_TERMINATE: c_int = 15;

unsafe extern "C" {
    fn _exit(status: c_int) -> !;
}

unsafe extern "C" fn on_quit_signal(_data: Ptr) -> c_int {
    runtime::emit(Event::QuitRequested);
    TRUE
}

fn common_core_count(cores: usize) -> usize {
    match cores {
        0..4 => 2,
        4..8 => 4,
        _ => 8,
    }
}

fn report_common_core_count() {
    let cores = common_core_count(std::thread::available_parallelism().map_or(1, usize::from));
    unsafe { std::env::set_var(CORES_VARIABLE, cores.to_string()) };
}

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    sandbox::prepare();
    if crate::protections().fingerprint_protection {
        report_common_core_count();
    }
    if let Err(error) = ffi::load() {
        eprintln!("orbweave-platform: {error}");
        std::process::exit(1);
    }
    identity::before_display();
    if unsafe { gtk_init_check() } == FALSE {
        eprintln!("orbweave-platform: GTK could not open a display; set DISPLAY or WAYLAND_DISPLAY");
        std::process::exit(1);
    }
    identity::after_display();
    reader::expect_one_later();
    let context = unsafe { webkit_web_context_get_default() };
    scheme::register(context);
    page_process::install(context);
    let main_loop = unsafe { g_main_loop_new(std::ptr::null_mut(), FALSE) };
    runtime::install(App::new(main_loop), Box::new(handler));
    unsafe {
        g_unix_signal_add(SIGNAL_INTERRUPT, on_quit_signal, std::ptr::null_mut());
        g_unix_signal_add(SIGNAL_TERMINATE, on_quit_signal, std::ptr::null_mut());
    }
    dispatch::idle(move || {
        runtime::emit(Event::Ready);
        theme::watch();
        theme::report();
    });
    unsafe { g_main_loop_run(main_loop) };
    let _ = std::io::stdout().flush();
    unsafe { _exit(0) }
}

#[cfg(test)]
mod tests {
    use super::common_core_count;

    #[test]
    fn pages_see_one_of_three_core_counts() {
        assert_eq!([1, 2, 3, 4, 6, 8, 12, 64].map(common_core_count), [2, 2, 2, 4, 4, 8, 8, 8]);
    }
}
