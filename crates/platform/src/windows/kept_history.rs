use crate::history::{Entry, History};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Settled,
    Back,
    Forward,
}

#[derive(Debug, Default)]
pub(crate) struct KeptHistory {
    earlier: Vec<Entry>,
    engine: Vec<Entry>,
    later: Vec<Entry>,
    step: Step,
}

impl KeptHistory {
    pub(crate) fn before_leaving(history: &History, partly_loaded: bool) -> Self {
        Self {
            earlier: history.entries.iter().take(history.index + 1).cloned().collect(),
            step: if partly_loaded { Step::Back } else { Step::Settled },
            ..Self::default()
        }
    }

    pub(crate) fn address_opened(&mut self) {
        self.later.clear();
    }

    pub(crate) fn can_go_back(&self, engine: bool) -> bool {
        !self.earlier.is_empty() || engine && self.step != Step::Back
    }

    pub(crate) fn can_go_forward(&self, engine: bool) -> bool {
        !self.later.is_empty() || engine && self.step != Step::Back
    }

    pub(crate) fn go_back(&mut self, engine: bool) -> Option<String> {
        if engine && self.step != Step::Back {
            return None;
        }
        let target = self.earlier.pop()?;
        let left = std::mem::replace(&mut self.engine, vec![target.clone()]);
        self.later.splice(..0, left);
        self.step = Step::Back;
        Some(target.url)
    }

    pub(crate) fn go_forward(&mut self, engine: bool) -> Option<String> {
        if engine && self.step != Step::Back || self.later.is_empty() {
            return None;
        }
        if self.step == Step::Settled {
            self.step = Step::Forward;
        }
        Some(self.later.remove(0).url)
    }

    pub(crate) fn settle(&mut self) -> bool {
        let engine_holds_the_left_page = self.step == Step::Back;
        if self.step == Step::Forward {
            self.step = Step::Settled;
            self.engine.clear();
        }
        engine_holds_the_left_page
    }

    pub(crate) fn engine_forgot_the_left_page(&mut self) {
        self.step = Step::Settled;
        self.engine.clear();
    }

    pub(crate) fn around(&mut self, engine: History) -> Option<History> {
        if self.step != Step::Settled {
            return None;
        }
        let last = |entries: &[Entry]| entries.last().map(|entry| entry.url.clone());
        if !self.engine.is_empty() && last(&self.engine) != last(&engine.entries) {
            self.later.clear();
        }
        self.engine.clone_from(&engine.entries);
        let index = self.earlier.len() + engine.index;
        let entries = self.earlier.iter().chain(&engine.entries).chain(&self.later).cloned().collect();
        Some(History { index, entries })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(names: &str, index: usize) -> History {
        let entries = names.chars().map(|name| Entry { url: format!("https://example.com/{name}"), title: name.to_string() }).collect();
        History { index, entries }
    }

    fn names(history: Option<History>) -> (String, usize) {
        let history = history.expect("a settled history");
        (history.entries.iter().map(|entry| entry.title.as_str()).collect(), history.index)
    }

    fn ends(url: Option<String>) -> String {
        url.expect("an address").chars().last().into_iter().collect()
    }

    #[test]
    fn the_pages_before_stay_behind_a_new_address() {
        let mut kept = KeptHistory::before_leaving(&history("abc", 1), false);
        assert!(kept.can_go_back(false) && !kept.can_go_forward(false));
        assert_eq!(names(kept.around(history("x", 0))), ("abx".into(), 2));
        assert_eq!(names(kept.around(history("xy", 1))), ("abxy".into(), 3));
        assert_eq!(kept.go_back(true), None, "the engine goes back by itself");
    }

    #[test]
    fn back_and_forward_cross_the_border() {
        let mut kept = KeptHistory::before_leaving(&history("ab", 1), false);
        kept.around(history("xy", 0));
        assert_eq!(ends(kept.go_back(false)), "b");
        assert!(kept.around(history("xb", 1)).is_none(), "the engine still lists the page that was left");
        assert!(kept.can_go_back(true) && kept.can_go_forward(false));
        assert!(kept.settle());
        kept.engine_forgot_the_left_page();
        assert_eq!(names(kept.around(history("b", 0))), ("abxy".into(), 1));
        assert_eq!(ends(kept.go_forward(false)), "x");
        assert!(!kept.settle());
        assert_eq!(names(kept.around(history("bx", 1))), ("abxy".into(), 2));
        assert_eq!(ends(kept.go_forward(false)), "y");
    }

    #[test]
    fn entries_loaded_before_leaving_are_not_listed_twice() {
        let mut kept = KeptHistory::before_leaving(&history("abc", 2), true);
        assert!(kept.around(history("ax", 1)).is_none());
        assert!(kept.can_go_back(true) && !kept.can_go_forward(true));
        assert!(kept.settle());
        kept.engine_forgot_the_left_page();
        assert_eq!(names(kept.around(history("x", 0))), ("abcx".into(), 3));
    }

    #[test]
    fn a_new_page_ends_the_way_forward() {
        let mut kept = KeptHistory::before_leaving(&history("ab", 1), false);
        kept.around(history("x", 0));
        kept.go_back(false);
        kept.settle();
        kept.engine_forgot_the_left_page();
        kept.around(history("b", 0));
        assert_eq!(names(kept.around(history("bz", 1))), ("abz".into(), 2));
        assert!(!kept.can_go_forward(false));
    }

    #[test]
    fn back_twice_before_the_first_page_arrived() {
        let mut kept = KeptHistory::before_leaving(&history("ab", 1), false);
        kept.around(history("x", 0));
        assert_eq!(ends(kept.go_back(false)), "b");
        assert_eq!(ends(kept.go_back(true)), "a");
        assert!(!kept.can_go_back(true));
        kept.settle();
        kept.engine_forgot_the_left_page();
        assert_eq!(names(kept.around(history("a", 0))), ("abx".into(), 0));
    }

    #[test]
    fn a_view_that_never_left_early_follows_the_engine() {
        let mut kept = KeptHistory::default();
        kept.address_opened();
        assert!(!kept.can_go_back(false) && kept.can_go_back(true) && kept.can_go_forward(true));
        assert_eq!(kept.go_back(false), None);
        assert_eq!(names(kept.around(history("abc", 1))), ("abc".into(), 1));
        assert!(!kept.settle());
    }
}
