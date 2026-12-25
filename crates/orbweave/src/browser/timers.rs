use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use orbweave_platform::{App, Proxy};

use super::Browser;

pub type TimerJob = Box<dyn FnOnce(&mut Browser, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimerId(pub u64);

#[derive(Default)]
pub struct Timers {
    jobs: HashMap<u64, TimerJob>,
    next: u64,
    sender: Option<Sender<(Instant, u64)>>,
    early: Vec<(Instant, u64)>,
}

impl Timers {
    pub fn start(&mut self, proxy: Proxy) {
        if self.sender.is_some() {
            return;
        }
        let (sender, receiver) = channel();
        for entry in self.early.drain(..) {
            let _ = sender.send(entry);
        }
        self.sender = Some(sender);
        let spawned = std::thread::Builder::new().name("timers".into()).spawn(move || run(&receiver, &proxy));
        if let Err(error) = spawned {
            eprintln!("orbweave: cannot start the timer thread: {error}");
        }
    }

    pub fn after(&mut self, delay: Duration, job: TimerJob) -> TimerId {
        self.next += 1;
        let id = self.next;
        self.jobs.insert(id, job);
        let entry = (Instant::now() + delay, id);
        match &self.sender {
            Some(sender) => {
                let _ = sender.send(entry);
            }
            None => self.early.push(entry),
        }
        TimerId(id)
    }

    pub fn cancel(&mut self, id: TimerId) -> bool {
        self.jobs.remove(&id.0).is_some()
    }

    pub fn pending(&self) -> usize {
        self.jobs.len()
    }

    fn take(&mut self, id: u64) -> Option<TimerJob> {
        self.jobs.remove(&id)
    }
}

fn run(receiver: &Receiver<(Instant, u64)>, proxy: &Proxy) {
    let mut queue: BinaryHeap<Reverse<(Instant, u64)>> = BinaryHeap::new();
    loop {
        let now = Instant::now();
        while let Some(Reverse((when, id))) = queue.peek().copied() {
            if when > now {
                break;
            }
            queue.pop();
            proxy.send(Box::new(move |app| fire(app, id)));
        }
        let wait = queue.peek().map(|Reverse((when, _))| when.saturating_duration_since(now)).unwrap_or(Duration::from_secs(3600));
        match receiver.recv_timeout(wait) {
            Ok(entry) => queue.push(Reverse(entry)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn fire(app: &mut App, id: u64) {
    super::with(app, move |browser, app| match browser.timers.take(id) {
        Some(job) => job(browser, app),
        None => browser.idle.settle(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_scheduled_before_start_wait_and_can_be_cancelled() {
        let mut timers = Timers::default();
        let first = timers.after(Duration::from_millis(5), Box::new(|_, _| {}));
        let second = timers.after(Duration::from_millis(5), Box::new(|_, _| {}));
        assert_eq!(timers.pending(), 2);
        assert!(timers.cancel(first));
        assert!(!timers.cancel(first));
        assert_eq!(timers.pending(), 1);
        assert!(timers.take(second.0).is_some());
        assert_eq!(timers.early.len(), 2);
    }
}
