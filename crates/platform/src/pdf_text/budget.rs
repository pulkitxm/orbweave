use std::cell::Cell;
use std::time::{Duration, Instant};

const CLOCK_INTERVAL: usize = 1 << 16;
const STREAM_LIMIT: usize = 64 << 20;
const TOTAL_LIMIT: usize = 2 << 30;

pub(super) struct Budget {
    deadline: Instant,
    pending: Cell<usize>,
    decoded: Cell<usize>,
    exhausted: Cell<bool>,
}

impl Budget {
    pub(super) fn new(time: Duration) -> Self {
        Self { deadline: Instant::now() + time, pending: Cell::new(0), decoded: Cell::new(0), exhausted: Cell::new(false) }
    }

    pub(super) fn spend(&self, work: usize) -> bool {
        let pending = self.pending.get().saturating_add(work);
        if pending < CLOCK_INTERVAL {
            self.pending.set(pending);
        } else {
            self.pending.set(0);
            if Instant::now() >= self.deadline {
                self.exhausted.set(true);
            }
        }
        !self.exhausted.get()
    }

    pub(super) fn stream_limit(&self) -> usize {
        STREAM_LIMIT.min(TOTAL_LIMIT.saturating_sub(self.decoded.get()))
    }

    pub(super) fn decoded(&self, bytes: usize) {
        self.decoded.set(self.decoded.get().saturating_add(bytes));
    }

    pub(super) fn exhaust(&self) {
        self.exhausted.set(true);
    }

    pub(super) fn exhausted(&self) -> bool {
        self.exhausted.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_goes_on_until_the_deadline() {
        let budget = Budget::new(Duration::from_secs(60));
        assert!(budget.spend(usize::MAX));
        assert!(budget.spend(1));
        let late = Budget::new(Duration::ZERO);
        assert!(late.spend(1));
        assert!(!late.spend(CLOCK_INTERVAL));
        assert!(!late.spend(1));
        assert!(late.exhausted());
    }

    #[test]
    fn the_stream_limit_shrinks_with_the_total() {
        let budget = Budget::new(Duration::from_secs(60));
        assert_eq!(budget.stream_limit(), STREAM_LIMIT);
        budget.decoded(TOTAL_LIMIT - 5);
        assert_eq!(budget.stream_limit(), 5);
        budget.decoded(usize::MAX);
        assert_eq!(budget.stream_limit(), 0);
    }
}
