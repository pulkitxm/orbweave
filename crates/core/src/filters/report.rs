use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Exact,
    Approximate(&'static str),
    Dropped(&'static str),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub exact: usize,
    pub approximate: BTreeMap<&'static str, usize>,
    pub dropped: BTreeMap<&'static str, usize>,
}

impl Report {
    pub fn note(&mut self, fate: Fate) {
        match fate {
            Fate::Exact => self.exact += 1,
            Fate::Approximate(reason) => *self.approximate.entry(reason).or_default() += 1,
            Fate::Dropped(reason) => *self.dropped.entry(reason).or_default() += 1,
        }
    }

    pub fn approximated(&self) -> usize {
        self.approximate.values().sum()
    }

    pub fn skipped(&self) -> usize {
        self.dropped.values().sum()
    }

    pub fn converted(&self) -> usize {
        self.exact + self.approximated()
    }

    pub fn total(&self) -> usize {
        self.converted() + self.skipped()
    }
}
