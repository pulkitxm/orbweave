use std::time::Duration;

use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::Memory::{CreateMemoryResourceNotification, LowMemoryResourceNotification};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};

use super::dispatch::Proxy;
use super::runtime;
use crate::slices::browse::{BrowseEvent, MemoryPressure};
use crate::types::{Event, WebViewId};

const REPEAT: Duration = Duration::from_secs(2);

fn wait_for_low_memory(proxy: &Proxy) {
    let Ok(low) = (unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) }) else {
        return;
    };
    while unsafe { WaitForSingleObject(low, INFINITE) } == WAIT_OBJECT_0 {
        proxy.send(Box::new(|_| runtime::emit(Event::Browse(BrowseEvent::MemoryPressure(MemoryPressure::Low)))));
        std::thread::sleep(REPEAT);
    }
}

impl super::App {
    pub fn watch_memory_pressure(&mut self) {
        let proxy = self.proxy();
        let _ = std::thread::Builder::new().name("memory-pressure".into()).spawn(move || wait_for_low_memory(&proxy));
    }

    pub fn end_page_process(&mut self, _id: WebViewId, _hung: bool) {}
}
