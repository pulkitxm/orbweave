use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Duration;

use objc2::MainThreadMarker;

use super::app::App;
use super::runtime;
use crate::types::Reply;

#[repr(C)]
struct DispatchQueue {
    opaque: [u8; 0],
}

type DispatchFunction = extern "C" fn(*mut c_void);

const DISPATCH_TIME_NOW: u64 = 0;

unsafe extern "C" {
    static _dispatch_main_q: DispatchQueue;
    fn dispatch_async_f(queue: *const DispatchQueue, context: *mut c_void, work: DispatchFunction);
    fn dispatch_after_f(when: u64, queue: *const DispatchQueue, context: *mut c_void, work: DispatchFunction);
    fn dispatch_time(when: u64, delta: i64) -> u64;
}

fn main_queue() -> *const DispatchQueue {
    &raw const _dispatch_main_q
}

type SendJob = Box<dyn FnOnce(&mut App) + Send>;

extern "C" fn run_send_job(context: *mut c_void) {
    let job = unsafe { Box::from_raw(context.cast::<SendJob>()) };
    runtime::schedule(*job);
}

#[derive(Clone, Debug)]
pub struct Proxy {
    _private: (),
}

impl Proxy {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }

    pub fn send(&self, job: Box<dyn FnOnce(&mut App) + Send>) {
        let context = Box::into_raw(Box::new(job)).cast::<c_void>();
        unsafe { dispatch_async_f(main_queue(), context, run_send_job) };
    }
}

type MainJob = Box<dyn FnOnce()>;

extern "C" fn run_main_job(context: *mut c_void) {
    let job = unsafe { Box::from_raw(context.cast::<MainJob>()) };
    job();
}

pub(crate) fn after(_mtm: MainThreadMarker, delay: Duration, job: impl FnOnce() + 'static) {
    let boxed: MainJob = Box::new(job);
    let context = Box::into_raw(Box::new(boxed)).cast::<c_void>();
    let nanos = i64::try_from(delay.as_nanos()).unwrap_or(i64::MAX);
    unsafe {
        let when = dispatch_time(DISPATCH_TIME_NOW, nanos);
        dispatch_after_f(when, main_queue(), context, run_main_job);
    }
}

pub(crate) struct Pending<T: 'static> {
    slot: Rc<RefCell<Option<Reply<T>>>>,
}

impl<T: 'static> Clone for Pending<T> {
    fn clone(&self) -> Self {
        Self { slot: Rc::clone(&self.slot) }
    }
}

impl<T: 'static> Pending<T> {
    pub(crate) fn new(mtm: MainThreadMarker, reply: Reply<T>, timeout: Duration) -> Self {
        let slot = Rc::new(RefCell::new(Some(reply)));
        let expiring = Pending { slot: Rc::clone(&slot) };
        after(mtm, timeout, move || {
            expiring.settle(Err(format!("timed out after {} ms", timeout.as_millis())));
        });
        Self { slot }
    }

    pub(crate) fn settle(&self, result: Result<T, String>) {
        let reply = self.slot.borrow_mut().take();
        if let Some(reply) = reply {
            runtime::schedule(move |app| reply(app, result));
        }
    }
}

pub(crate) fn fail_later<T: 'static>(reply: Reply<T>, message: impl Into<String>) {
    let message = message.into();
    runtime::schedule(move |app| reply(app, Err(message)));
}
