use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;
use std::time::Duration;

use super::app::App;
use super::ffi::{FALSE, Ptr, g_idle_add_full, g_main_context_invoke, g_timeout_add_full};
use super::runtime;
use crate::types::Reply;

const PRIORITY_DEFAULT: c_int = 0;

type SendJob = Box<dyn FnOnce(&mut App) + Send>;
type MainJob = Box<dyn FnOnce()>;

unsafe extern "C" fn run_send_job(data: Ptr) -> c_int {
    let job = unsafe { Box::from_raw(data.cast::<SendJob>()) };
    runtime::schedule(*job);
    FALSE
}

unsafe extern "C" fn run_main_job(data: Ptr) -> c_int {
    let job = unsafe { Box::from_raw(data.cast::<MainJob>()) };
    job();
    FALSE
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
        let data = Box::into_raw(Box::new(job)).cast();
        unsafe { g_main_context_invoke(std::ptr::null_mut(), run_send_job, data) };
    }
}

fn main_job(job: impl FnOnce() + 'static) -> Ptr {
    let boxed: MainJob = Box::new(job);
    Box::into_raw(Box::new(boxed)).cast()
}

pub(crate) fn after(delay: Duration, job: impl FnOnce() + 'static) {
    let millis = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
    unsafe { g_timeout_add_full(PRIORITY_DEFAULT, millis, run_main_job, main_job(job), std::ptr::null_mut()) };
}

pub(crate) fn idle(job: impl FnOnce() + 'static) {
    unsafe { g_idle_add_full(PRIORITY_DEFAULT, run_main_job, main_job(job), std::ptr::null_mut()) };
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
    pub(crate) fn new(reply: Reply<T>, timeout: Duration) -> Self {
        let slot = Rc::new(RefCell::new(Some(reply)));
        let expiring = Pending { slot: Rc::clone(&slot) };
        after(timeout, move || {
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

    pub(crate) fn into_raw(self) -> Ptr {
        Box::into_raw(Box::new(self)).cast()
    }

    pub(crate) unsafe fn from_raw(data: Ptr) -> Self {
        *unsafe { Box::from_raw(data.cast::<Self>()) }
    }
}

pub(crate) fn fail_later<T: 'static>(reply: Reply<T>, message: impl Into<String>) {
    let message = message.into();
    runtime::schedule(move |app| reply(app, Err(message)));
}
