use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use crate::types::Event;

use super::app::App;
use super::taskbar;

enum Work {
    Event(Event),
    Job(Box<dyn FnOnce(&mut App)>),
}

type Handler = Box<dyn FnMut(&mut App, Event)>;

struct Runtime {
    app: App,
    handler: Handler,
}

thread_local! {
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Work>> = const { RefCell::new(VecDeque::new()) };
    static DRAINING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn install(app: App, handler: Handler) {
    RUNTIME.set(Some(Runtime { app, handler }));
}

pub(crate) fn emit(event: Event) {
    taskbar::observe(&event);
    push(Work::Event(event));
}

pub(crate) fn schedule(job: impl FnOnce(&mut App) + 'static) {
    push(Work::Job(Box::new(job)));
}

fn push(work: Work) {
    QUEUE.with_borrow_mut(|queue| queue.push_back(work));
    drain();
}

pub(crate) fn drain() {
    if DRAINING.replace(true) {
        return;
    }
    let Some(mut runtime) = RUNTIME.take() else {
        DRAINING.set(false);
        return;
    };
    while let Some(work) = QUEUE.with_borrow_mut(VecDeque::pop_front) {
        match work {
            Work::Event(event) => (runtime.handler)(&mut runtime.app, event),
            Work::Job(job) => job(&mut runtime.app),
        }
    }
    RUNTIME.set(Some(runtime));
    DRAINING.set(false);
}

pub(crate) fn shutdown() -> Option<App> {
    std::mem::forget(QUEUE.take());
    RUNTIME.take().map(|runtime| {
        std::mem::forget(runtime.handler);
        runtime.app
    })
}
