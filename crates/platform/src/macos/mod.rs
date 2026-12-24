mod app;
mod app_delegate;
mod capture;
mod cookies;
mod dispatch;
mod download;
mod input;
mod launch;
mod menu;
mod messages;
mod navigation;
mod observer;
mod runtime;
mod scheme;
mod session;
mod settle;
mod strings;
mod ui_delegate;
mod views;
mod webview;
mod window;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

pub use app::App;
pub use dispatch::Proxy;
pub use scheme::set_chrome_resolver;

use crate::types::Event;

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("orbweave-platform: run must be called on the main thread");
        std::process::exit(70);
    };
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    runtime::install(App::new(mtm), Box::new(handler));
    let delegate = app_delegate::AppDelegate::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.run();
    drop(delegate);
    std::process::exit(0)
}
