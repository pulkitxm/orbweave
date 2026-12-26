use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use super::dispatch::Pending;
use super::ffi::Ptr;
use crate::types::WebViewId;

struct Record {
    widget: usize,
    chrome: bool,
    hosted: bool,
    load_failed: bool,
    finds: VecDeque<Pending<bool>>,
    last_find: Option<(String, bool)>,
}

thread_local! {
    static RECORDS: RefCell<HashMap<WebViewId, Record>> = RefCell::new(HashMap::new());
    static WIDGETS: RefCell<HashMap<usize, WebViewId>> = RefCell::new(HashMap::new());
}

pub(crate) fn data(id: WebViewId) -> Ptr {
    id.0 as usize as Ptr
}

pub(crate) fn id_from(data: Ptr) -> WebViewId {
    WebViewId(u32::try_from(data as usize).unwrap_or(0))
}

pub(crate) fn register(widget: Ptr, id: WebViewId, chrome: bool, hosted: bool) {
    let record = Record { widget: widget as usize, chrome, hosted, load_failed: false, finds: VecDeque::new(), last_find: None };
    RECORDS.with_borrow_mut(|records| records.insert(id, record));
    WIDGETS.with_borrow_mut(|widgets| widgets.insert(widget as usize, id));
}

pub(crate) fn unregister(id: WebViewId) {
    super::download::set_directory(id, None);
    crate::https_upgrade::upgrades(|upgrades| upgrades.forget(id));
    crate::dangerous_sites::closed(id);
    crate::link_cleaning::cleaned_moves(|moves| moves.forget(id));
    let record = RECORDS.with_borrow_mut(|records| records.remove(&id));
    if let Some(record) = record {
        WIDGETS.with_borrow_mut(|widgets| widgets.remove(&record.widget));
        for pending in record.finds {
            pending.settle(Err("web view was destroyed".to_string()));
        }
    }
}

pub(crate) fn id_for(widget: Ptr) -> Option<WebViewId> {
    WIDGETS.with_borrow(|widgets| widgets.get(&(widget as usize)).copied())
}

pub(crate) fn is_chrome(id: WebViewId) -> bool {
    RECORDS.with_borrow(|records| records.get(&id).is_some_and(|record| record.chrome))
}

pub(crate) fn is_hosted(id: WebViewId) -> bool {
    RECORDS.with_borrow(|records| records.get(&id).is_none_or(|record| record.hosted))
}

pub(crate) fn set_hosted(id: WebViewId, hosted: bool) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.hosted = hosted;
        }
    });
}

pub(crate) fn set_load_failed(id: WebViewId, failed: bool) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.load_failed = failed;
        }
    });
}

pub(crate) fn take_load_failed(id: WebViewId) -> bool {
    RECORDS.with_borrow_mut(|records| records.get_mut(&id).is_some_and(|record| std::mem::take(&mut record.load_failed)))
}

pub(crate) fn queue_find(id: WebViewId, pending: Pending<bool>, text: &str, backwards: bool) -> Option<FindStep> {
    let mut pending = Some(pending);
    let step = RECORDS.with_borrow_mut(|records| {
        let record = records.get_mut(&id)?;
        record.finds.extend(pending.take());
        let step = find_step(record.last_find.as_ref(), text, backwards);
        record.last_find = Some((text.to_string(), backwards));
        Some(step)
    });
    if let Some(pending) = pending {
        pending.settle(Err("unknown web view".to_string()));
    }
    step
}

pub(crate) fn settle_find(id: WebViewId, found: bool) {
    let pending = RECORDS.with_borrow_mut(|records| records.get_mut(&id).and_then(|record| record.finds.pop_front()));
    if let Some(pending) = pending {
        pending.settle(Ok(found));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FindStep {
    Search,
    Next,
    Previous,
}

pub(crate) fn find_step(last: Option<&(String, bool)>, text: &str, backwards: bool) -> FindStep {
    match last {
        Some((previous, previous_backwards)) if previous == text && *previous_backwards == backwards => {
            if backwards {
                FindStep::Previous
            } else {
                FindStep::Next
            }
        }
        _ => FindStep::Search,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_searches_step_through_matches() {
        assert_eq!(find_step(None, "a", false), FindStep::Search);
        let last = ("a".to_string(), false);
        assert_eq!(find_step(Some(&last), "a", false), FindStep::Next);
        assert_eq!(find_step(Some(&last), "b", false), FindStep::Search);
        assert_eq!(find_step(Some(&last), "a", true), FindStep::Search);
        let backwards = ("a".to_string(), true);
        assert_eq!(find_step(Some(&backwards), "a", true), FindStep::Previous);
    }

    #[test]
    fn ids_round_trip_through_signal_data() {
        assert_eq!(id_from(data(WebViewId(42))), WebViewId(42));
    }
}
