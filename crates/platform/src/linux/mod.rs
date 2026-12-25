mod address;
mod app;
mod capture;
mod cookies;
mod desktop;
mod dispatch;
mod download;
mod ffi;
mod fullscreen;
mod input;
mod layout;
mod menu;
mod messages;
mod navigation;
mod private;
mod registry;
mod runtime;
mod sandbox;
mod scheme;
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
mod theme;
mod ui;
mod webview;
mod window;

use std::ffi::c_int;
use std::io::Write;

pub use app::App;

const UNSUPPORTED: &str = "unsupported_on_platform: this feature is not built for this platform yet";
pub use dispatch::Proxy;
pub use scheme::set_chrome_resolver;

use crate::launch::{LaunchItem, launch_items};
use crate::types::Event;
use ffi::{
    FALSE, Ptr, TRUE, cstring, g_file_get_uri, g_file_new_for_commandline_arg, g_main_loop_new, g_main_loop_run, g_object_unref,
    g_unix_signal_add, gtk_init_check, owned, webkit_web_context_get_default,
};

const SIGNAL_INTERRUPT: c_int = 2;
const SIGNAL_TERMINATE: c_int = 15;

unsafe extern "C" {
    fn _exit(status: c_int) -> !;
}

unsafe extern "C" fn on_quit_signal(_data: Ptr) -> c_int {
    runtime::emit(Event::QuitRequested);
    TRUE
}

fn commandline_uri(arg: &str) -> Option<String> {
    let arg = cstring(arg);
    let file = unsafe { g_file_new_for_commandline_arg(arg.as_ptr()) };
    if file.is_null() {
        return None;
    }
    let uri = owned(unsafe { g_file_get_uri(file) });
    unsafe { g_object_unref(file) };
    uri
}

fn launch_urls() -> Vec<String> {
    launch_items(std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()), |path| std::path::Path::new(path).exists())
        .into_iter()
        .filter_map(|item| match item {
            LaunchItem::Url(url) => Some(url),
            LaunchItem::Path(path) => commandline_uri(&path),
        })
        .collect()
}

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    sandbox::prepare();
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
    let urls = launch_urls();
    dispatch::idle(move || {
        runtime::emit(Event::Ready);
        theme::watch();
        theme::report();
        if !urls.is_empty() {
            runtime::emit(Event::OpenUrls(urls));
        }
    });
    unsafe { g_main_loop_run(main_loop) };
    let _ = std::io::stdout().flush();
    unsafe { _exit(0) }
}
