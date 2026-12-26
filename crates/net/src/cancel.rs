use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::sync::lock;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Hooks {
    next: u64,
    waiting: Vec<(u64, Job)>,
}

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    hooks: Mutex<Hooks>,
}

#[derive(Clone, Default)]
pub struct CancelFlag(Arc<Shared>);

impl std::fmt::Debug for CancelFlag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CancelFlag").field(&self.is_cancelled()).finish()
    }
}

#[must_use]
pub struct CancelHook {
    flag: CancelFlag,
    id: u64,
}

impl Drop for CancelHook {
    fn drop(&mut self) {
        let mut hooks = lock(&self.flag.0.hooks);
        let found = hooks.waiting.iter().position(|(id, _)| *id == self.id);
        let job = found.map(|at| hooks.waiting.swap_remove(at));
        drop(hooks);
        drop(job);
    }
}

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        let waiting = std::mem::take(&mut lock(&self.0.hooks).waiting);
        for (_, job) in waiting {
            job();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub fn on_cancel(&self, job: impl FnOnce() + Send + 'static) -> CancelHook {
        let mut hooks = lock(&self.0.hooks);
        hooks.next += 1;
        let id = hooks.next;
        if self.is_cancelled() {
            drop(hooks);
            job();
        } else {
            hooks.waiting.push((id, Box::new(job)));
        }
        CancelHook { flag: self.clone(), id }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{TryRecvError, channel};

    use super::*;

    #[test]
    fn clones_share_state() {
        let flag = CancelFlag::new();
        let other = flag.clone();
        assert!(!other.is_cancelled());
        flag.cancel();
        assert!(other.is_cancelled());
    }

    #[test]
    fn hooks_run_once_on_cancel_or_at_once_when_already_cancelled() {
        let flag = CancelFlag::new();
        let (sender, receiver) = channel();
        let early = sender.clone();
        let _early = flag.on_cancel(move || early.send("early").unwrap());
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
        flag.cancel();
        flag.cancel();
        let _late = flag.on_cancel(move || sender.send("late").unwrap());
        assert_eq!(receiver.iter().take(2).collect::<Vec<_>>(), ["early", "late"]);
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn a_dropped_hook_never_runs() {
        let flag = CancelFlag::new();
        let (sender, receiver) = channel::<()>();
        drop(flag.on_cancel(move || sender.send(()).unwrap()));
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Disconnected));
        flag.cancel();
    }
}
