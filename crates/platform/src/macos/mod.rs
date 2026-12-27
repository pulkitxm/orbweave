mod app;
mod app_delegate;
mod browse;
mod capture;
mod cookies;
mod data;
pub(crate) mod default_browser;
mod dispatch;
mod download;
mod env;
mod input;
mod launch;
mod memory_pressure;
mod menu;
mod messages;
mod navigation;
mod observer;
mod page;
mod page_dialog;
mod page_script;
mod pick;
mod runtime;
mod scheme;
mod session;
mod settle;
mod sign_in;
mod strings;
mod surfaces;
mod test_network;
#[cfg(orbweave_translation)]
mod translation;
mod ui_delegate;
mod usage;
mod views;
mod waiting;
mod webview;
mod window;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

pub use app::App;
pub use dispatch::Proxy;
pub(crate) use env::pdf_text;
pub use scheme::set_chrome_resolver;
#[cfg(orbweave_translation)]
pub(crate) use translation::translate;

use crate::types::Event;

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("orbweave-platform: run must be called on the main thread");
        std::process::exit(70);
    };
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(if crate::hidden::is_hidden() {
        NSApplicationActivationPolicy::Accessory
    } else {
        NSApplicationActivationPolicy::Regular
    });
    runtime::install(App::new(mtm), Box::new(handler));
    let delegate = app_delegate::AppDelegate::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.run();
    drop(delegate);
    std::process::exit(0)
}
