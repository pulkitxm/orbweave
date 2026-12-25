use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_MESSAGE, KillTimer, PostMessageW, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_TIMER,
};
use windows::core::w;

use super::app::App;
use super::runtime;
use super::window::{instance, register_class};
use crate::types::Reply;

pub(crate) const WM_RUN_JOB: u32 = WM_APP + 1;

type SendJob = Box<dyn FnOnce(&mut App) + Send>;
type MainJob = Box<dyn FnOnce()>;

static MESSAGE_WINDOW: AtomicIsize = AtomicIsize::new(0);
static SENT: Mutex<VecDeque<SendJob>> = Mutex::new(VecDeque::new());

thread_local! {
    static TIMERS: RefCell<HashMap<usize, MainJob>> = RefCell::new(HashMap::new());
    static NEXT_TIMER: Cell<usize> = const { Cell::new(0) };
}

unsafe extern "system" fn message_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_RUN_JOB => {
            while let Some(job) = take_sent() {
                runtime::schedule(job);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let key = wparam.0;
            let _ = unsafe { KillTimer(Some(hwnd), key) };
            if let Some(job) = TIMERS.with_borrow_mut(|timers| timers.remove(&key)) {
                job();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub(crate) fn create_message_window() -> Result<(), String> {
    let class = w!("OrbweaveDispatch");
    register_class(class, Some(message_proc), false)?;
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance()),
            None,
        )
    }
    .map_err(|error| format!("message window: {error}"))?;
    MESSAGE_WINDOW.store(hwnd.0 as isize, Ordering::SeqCst);
    Ok(())
}

fn take_sent() -> Option<SendJob> {
    SENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop_front()
}

pub(crate) fn message_window() -> Option<HWND> {
    let raw = MESSAGE_WINDOW.load(Ordering::SeqCst);
    (raw != 0).then_some(HWND(raw as *mut _))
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
        let Some(hwnd) = message_window() else {
            return;
        };
        SENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push_back(job);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_RUN_JOB, WPARAM(0), LPARAM(0)) };
    }
}

pub(crate) fn after(delay: Duration, job: impl FnOnce() + 'static) {
    let Some(hwnd) = message_window() else {
        return;
    };
    let key = NEXT_TIMER.get() + 1;
    NEXT_TIMER.set(key);
    TIMERS.with_borrow_mut(|timers| timers.insert(key, Box::new(job)));
    let millis = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX).max(1);
    if unsafe { SetTimer(Some(hwnd), key, millis, None) } == 0 {
        TIMERS.with_borrow_mut(|timers| timers.remove(&key));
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
}

pub(crate) fn fail_later<T: 'static>(reply: Reply<T>, message: impl Into<String>) {
    let message = message.into();
    runtime::schedule(move |app| reply(app, Err(message)));
}

pub(crate) fn settle_later<T: 'static>(reply: Reply<T>, value: T) {
    runtime::schedule(move |app| reply(app, Ok(value)));
}
