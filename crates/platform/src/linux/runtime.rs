use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_int;

use crate::types::Event;

use super::app::App;

enum Work {
    Event(Event),
    Job(Box<dyn FnOnce(&mut App)>),
}

const MALLOC_MMAP_THRESHOLD: c_int = -3;
const LARGE_ALLOCATION: c_int = 128 * 1024;

unsafe extern "C" {
    fn mallopt(parameter: c_int, value: c_int) -> c_int;
    fn malloc_trim(keep: usize) -> c_int;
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

pub(crate) fn return_free_memory() {
    unsafe { malloc_trim(0) };
}

pub(crate) fn install(app: App, handler: Handler) {
    unsafe { mallopt(MALLOC_MMAP_THRESHOLD, LARGE_ALLOCATION) };
    RUNTIME.set(Some(Runtime { app, handler }));
}

pub(crate) fn emit(event: Event) {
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
