use std::any::Any;
use std::collections::HashMap;

use orbweave_platform::App;

use crate::browser::{self, Browser};

type Finish = Box<dyn FnOnce(&mut Browser, &mut App, Box<dyn Any + Send>)>;

#[derive(Default)]
pub struct Jobs {
    next: u64,
    waiting: HashMap<u64, Finish>,
}

impl Jobs {
    pub fn pending(&self) -> usize {
        self.waiting.len()
    }
}

pub fn background<T: Send + 'static>(
    browser: &mut Browser,
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(&mut Browser, &mut App, T) + 'static,
) {
    start(browser, name, work, finish);
}

pub fn start<T: Send + 'static>(
    browser: &mut Browser,
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(&mut Browser, &mut App, T) + 'static,
) -> bool {
    browser.data.jobs.next += 1;
    let id = browser.data.jobs.next;
    let finish: Finish = Box::new(move |browser, app, value| match value.downcast::<T>() {
        Ok(value) => finish(browser, app, *value),
        Err(_) => eprintln!("orbweave: a background job returned the wrong type"),
    });
    browser.data.jobs.waiting.insert(id, finish);
    let proxy = browser.proxy();
    let spawned = std::thread::Builder::new().name(format!("data-{name}")).spawn(move || {
        let value: Box<dyn Any + Send> = Box::new(work());
        proxy.send(Box::new(move |app| {
            browser::with(app, move |browser, app| {
                if let Some(finish) = browser.data.jobs.waiting.remove(&id) {
                    finish(browser, app, value);
                }
            });
        }));
    });
    if let Err(error) = &spawned {
        browser.data.jobs.waiting.remove(&id);
        eprintln!("orbweave: cannot start the {name} job: {error}");
    }
    spawned.is_ok()
}
