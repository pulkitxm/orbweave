use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_int;
use std::time::Duration;

use crate::types::Event;

use super::app::App;
use super::dispatch::{self, Timer};

enum Work {
    Event(Event),
    Job(Box<dyn FnOnce(&mut App)>),
}

const MALLOC_MMAP_THRESHOLD: c_int = -3;
const MALLOC_TRIM_THRESHOLD: c_int = -1;
const LARGE_ALLOCATION: c_int = 128 * 1024;
const LARGE_ALLOCATION_WHILE_BUSY: c_int = 16 * 1024 * 1024;
const KEPT: c_int = 128 * 1024;
const KEPT_WHILE_BUSY: c_int = 32 * 1024 * 1024;
const QUIET: Duration = Duration::from_secs(2);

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
    static RETURNING: Cell<Option<Timer>> = const { Cell::new(None) };
}

pub(crate) fn return_free_memory() {
    unsafe { malloc_trim(0) };
}

fn keep_freed_memory(own_mapping_from: c_int, kept: c_int) {
    unsafe {
        mallopt(MALLOC_MMAP_THRESHOLD, own_mapping_from);
        mallopt(MALLOC_TRIM_THRESHOLD, kept);
    }
}

pub(crate) fn reuse_memory_until_quiet() {
    let quiet = dispatch::after(QUIET, || {
        RETURNING.take();
        keep_freed_memory(LARGE_ALLOCATION, KEPT);
        return_free_memory();
    });
    match RETURNING.replace(Some(quiet)) {
        Some(timer) => timer.cancel(),
        None => keep_freed_memory(LARGE_ALLOCATION_WHILE_BUSY, KEPT_WHILE_BUSY),
    }
}

pub(crate) fn install(app: App, handler: Handler) {
    keep_freed_memory(LARGE_ALLOCATION, KEPT);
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

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: usize = 1280 * 800 * 4;
    const PAGE: usize = 4096;

    fn faults() -> u64 {
        let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
        stat.rsplit(')').next().unwrap().split_whitespace().nth(7).unwrap().parse().unwrap()
    }

    fn faults_of_a_picture() -> u64 {
        let before = faults();
        std::hint::black_box(vec![1_u8; PICTURE]);
        faults() - before
    }

    #[test]
    fn pictures_reuse_memory_only_while_pages_come_and_go() {
        let pages = (PICTURE / PAGE) as u64;
        keep_freed_memory(LARGE_ALLOCATION_WHILE_BUSY, KEPT_WHILE_BUSY);
        faults_of_a_picture();
        let busy = faults_of_a_picture();
        keep_freed_memory(LARGE_ALLOCATION, KEPT);
        faults_of_a_picture();
        let quiet = faults_of_a_picture();
        assert!(busy < pages / 10, "{busy} of {pages} pages were new");
        assert!(quiet >= pages, "{quiet} of {pages} pages were new");
    }
}
