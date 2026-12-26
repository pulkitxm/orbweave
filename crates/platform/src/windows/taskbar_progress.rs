use std::collections::BTreeMap;

pub(crate) const FULL: u64 = 1000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Progress {
    #[default]
    Idle,
    Unknown,
    Share(u64),
}

#[derive(Default)]
struct Transfer {
    received: u64,
    total: Option<u64>,
    finished: bool,
}

#[derive(Default)]
pub(crate) struct Transfers(BTreeMap<u32, Transfer>);

impl Transfers {
    pub(crate) fn started(&mut self, id: u32) {
        self.0.entry(id).or_default();
    }

    pub(crate) fn moved(&mut self, id: u32, received: u64, total: Option<u64>) {
        if let Some(transfer) = self.0.get_mut(&id) {
            transfer.received = received;
            transfer.total = total;
        }
    }

    pub(crate) fn finished(&mut self, id: u32, failed: bool) {
        if failed {
            self.0.remove(&id);
        } else if let Some(transfer) = self.0.get_mut(&id) {
            transfer.finished = true;
            transfer.total = Some(transfer.received);
        }
        if self.0.values().all(|transfer| transfer.finished) {
            self.0.clear();
        }
    }

    pub(crate) fn progress(&self) -> Progress {
        if self.0.is_empty() {
            return Progress::Idle;
        }
        let totals: Option<Vec<u64>> = self.0.values().map(|transfer| transfer.total).collect();
        let total = totals.map_or(0, |totals| totals.iter().fold(0, |sum: u64, part| sum.saturating_add(*part)));
        if total == 0 {
            return Progress::Unknown;
        }
        let received = self.0.values().fold(0u64, |sum, transfer| sum.saturating_add(transfer.received)).min(total);
        Progress::Share((u128::from(received) * u128::from(FULL) / u128::from(total)) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_adds_up_downloads_and_never_moves_back_when_one_ends() {
        let mut transfers = Transfers::default();
        assert_eq!(transfers.progress(), Progress::Idle);
        transfers.started(1);
        assert_eq!(transfers.progress(), Progress::Unknown);
        transfers.moved(1, 50, Some(100));
        assert_eq!(transfers.progress(), Progress::Share(500));
        transfers.started(2);
        transfers.moved(2, 0, Some(100));
        assert_eq!(transfers.progress(), Progress::Share(250));
        transfers.moved(1, 100, Some(100));
        transfers.finished(1, false);
        assert_eq!(transfers.progress(), Progress::Share(500));
        transfers.finished(2, true);
        assert_eq!(transfers.progress(), Progress::Idle);
    }

    #[test]
    fn a_download_of_unknown_size_has_no_share() {
        let mut transfers = Transfers::default();
        transfers.started(1);
        transfers.moved(1, 10, Some(100));
        transfers.started(2);
        transfers.moved(2, 10, None);
        assert_eq!(transfers.progress(), Progress::Unknown);
        transfers.moved(9, 1, Some(2));
        transfers.finished(9, false);
        transfers.finished(2, true);
        assert_eq!(transfers.progress(), Progress::Share(100));
    }

    #[test]
    fn huge_sizes_do_not_overflow() {
        let mut transfers = Transfers::default();
        for id in 0..2 {
            transfers.started(id);
            transfers.moved(id, u64::MAX, Some(u64::MAX));
        }
        assert_eq!(transfers.progress(), Progress::Share(FULL));
    }
}
