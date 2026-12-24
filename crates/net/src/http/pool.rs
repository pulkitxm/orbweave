use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use crate::sync::lock;

pub type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Debug, Clone, Copy)]
pub struct PoolConfig {
    pub max_threads: usize,
    pub min_idle: usize,
    pub idle_timeout: Duration,
    pub stack_size: usize,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self { max_threads: 64, min_idle: 2, idle_timeout: Duration::from_secs(60), stack_size: 512 * 1024 }
    }
}

struct State {
    queue: VecDeque<Job>,
    threads: usize,
    idle: usize,
    closing: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    config: PoolConfig,
}

pub struct ElasticPool {
    shared: Arc<Shared>,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolStats {
    pub threads: usize,
    pub idle: usize,
    pub queued: usize,
}

impl ElasticPool {
    pub fn new(name: impl Into<String>, config: PoolConfig) -> Self {
        let state = State { queue: VecDeque::new(), threads: 0, idle: 0, closing: false };
        Self { shared: Arc::new(Shared { state: Mutex::new(state), wake: Condvar::new(), config }), name: name.into() }
    }

    pub fn stats(&self) -> PoolStats {
        let st = lock(&self.shared.state);
        PoolStats { threads: st.threads, idle: st.idle, queued: st.queue.len() }
    }

    pub fn try_execute(&self, job: Job) -> Result<(), Job> {
        let mut st = lock(&self.shared.state);
        if st.closing {
            return Err(job);
        }
        if st.idle > st.queue.len() {
            st.queue.push_back(job);
            drop(st);
            self.shared.wake.notify_one();
            return Ok(());
        }
        if st.threads >= self.shared.config.max_threads {
            return Err(job);
        }
        let shared = Arc::clone(&self.shared);
        let spawned =
            thread::Builder::new().name(self.name.clone()).stack_size(self.shared.config.stack_size).spawn(move || worker(shared));
        if spawned.is_err() {
            return Err(job);
        }
        st.threads += 1;
        st.queue.push_back(job);
        Ok(())
    }
}

impl Drop for ElasticPool {
    fn drop(&mut self) {
        lock(&self.shared.state).closing = true;
        self.shared.wake.notify_all();
    }
}

fn worker(shared: Arc<Shared>) {
    let mut st = lock(&shared.state);
    loop {
        if let Some(job) = st.queue.pop_front() {
            drop(st);
            let _ = catch_unwind(AssertUnwindSafe(job));
            st = lock(&shared.state);
            continue;
        }
        if st.closing {
            st.threads -= 1;
            return;
        }
        st.idle += 1;
        let (guard, timeout) = shared.wake.wait_timeout(st, shared.config.idle_timeout).unwrap_or_else(std::sync::PoisonError::into_inner);
        st = guard;
        st.idle -= 1;
        if timeout.timed_out() && st.queue.is_empty() && st.threads > shared.config.min_idle {
            st.threads -= 1;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

    fn wait_until(mut f: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < deadline, "condition not reached");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn runs_jobs_and_reuses_idle_threads() {
        let pool = ElasticPool::new("t", PoolConfig::default());
        let count = Arc::new(AtomicUsize::new(0));
        for done in 1..=10 {
            let c = Arc::clone(&count);
            assert!(
                pool.try_execute(Box::new(move || {
                    c.fetch_add(1, Ordering::SeqCst);
                }))
                .is_ok()
            );
            wait_until(|| count.load(Ordering::SeqCst) == done && pool.stats().idle == 1);
        }
        wait_until(|| count.load(Ordering::SeqCst) == 10);
        assert_eq!(pool.stats().threads, 1);
    }

    #[test]
    fn rejects_when_saturated() {
        let pool = ElasticPool::new("t", PoolConfig { max_threads: 2, ..PoolConfig::default() });
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        for _ in 0..2 {
            let rx = Arc::clone(&release_rx);
            assert!(
                pool.try_execute(Box::new(move || {
                    let _ = lock(&rx).recv();
                }))
                .is_ok()
            );
        }
        assert!(pool.try_execute(Box::new(|| {})).is_err());
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        wait_until(|| pool.stats().idle == 2);
        assert!(pool.try_execute(Box::new(|| {})).is_ok());
    }

    #[test]
    fn idle_threads_retire_down_to_minimum() {
        let config = PoolConfig { max_threads: 4, min_idle: 1, idle_timeout: Duration::from_millis(50), ..PoolConfig::default() };
        let pool = ElasticPool::new("t", config);
        let (tx, rx) = mpsc::channel::<()>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..3 {
            let rx = Arc::clone(&rx);
            pool.try_execute(Box::new(move || {
                let _ = lock(&rx).recv_timeout(Duration::from_millis(100));
            }))
            .ok()
            .unwrap();
        }
        drop(tx);
        wait_until(|| pool.stats().threads == 1);
    }

    #[test]
    fn survives_panicking_jobs() {
        let pool = ElasticPool::new("t", PoolConfig { max_threads: 1, ..PoolConfig::default() });
        pool.try_execute(Box::new(|| panic!("boom"))).ok().unwrap();
        wait_until(|| pool.stats().idle == 1);
        let (tx, rx) = mpsc::channel();
        pool.try_execute(Box::new(move || tx.send(5).unwrap())).ok().unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 5);
    }
}
