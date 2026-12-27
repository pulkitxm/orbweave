use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use super::dispatch::Pending;
use super::ffi::Ptr;
use super::{app::App, runtime};
use crate::types::WebViewId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FailurePage {
    #[default]
    None,
    Asked,
    Loading,
}

const CONNECTIONS_PER_HOST: u32 = 6;

type Script = Box<dyn FnOnce(&mut App)>;

struct Record {
    widget: usize,
    chrome: bool,
    interface: bool,
    hosted: bool,
    load_failed: bool,
    loading: String,
    failure_page: FailurePage,
    held_address: Option<String>,
    held_scripts: Vec<Script>,
    sent_to: Option<String>,
    repeats: (String, u32),
    printable: bool,
    blank: bool,
    tinted: bool,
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

pub(crate) fn register(widget: Ptr, id: WebViewId, chrome: bool, interface: bool, hosted: bool) {
    let record = Record {
        widget: widget as usize,
        chrome,
        interface,
        hosted,
        load_failed: false,
        loading: String::new(),
        failure_page: FailurePage::None,
        held_address: None,
        held_scripts: Vec::new(),
        sent_to: None,
        repeats: Default::default(),
        printable: false,
        blank: !interface && !hosted,
        tinted: !interface && !hosted,
        finds: VecDeque::new(),
        last_find: None,
    };
    RECORDS.with_borrow_mut(|records| records.insert(id, record));
    WIDGETS.with_borrow_mut(|widgets| widgets.insert(widget as usize, id));
}

pub(crate) fn unregister(id: WebViewId) {
    super::download::set_directory(id, None);
    super::asked::forget(id);
    crate::https_upgrade::upgrades(|upgrades| upgrades.forget(id));
    crate::dangerous_sites::closed(id);
    crate::link_cleaning::cleaned_moves(|moves| moves.forget(id));
    let record = RECORDS.with_borrow_mut(|records| records.remove(&id));
    if let Some(record) = record {
        WIDGETS.with_borrow_mut(|widgets| widgets.remove(&record.widget));
        record.held_scripts.into_iter().for_each(runtime::schedule);
        for pending in record.finds {
            pending.settle(Err("web view was destroyed".to_string()));
        }
    }
}

pub(crate) fn id_for(widget: Ptr) -> Option<WebViewId> {
    WIDGETS.with_borrow(|widgets| widgets.get(&(widget as usize)).copied())
}

pub(crate) fn blank_views() -> Vec<Ptr> {
    RECORDS.with_borrow(|records| records.values().filter(|record| record.blank).map(|record| record.widget as Ptr).collect())
}

pub(crate) fn tinted_page(id: WebViewId) -> Option<Ptr> {
    RECORDS.with_borrow(|records| records.get(&id).filter(|record| record.tinted).map(|record| record.widget as Ptr))
}

pub(crate) fn stops_being_blank(id: WebViewId) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.blank = false;
        }
    });
}

pub(crate) fn stops_being_tinted(id: WebViewId) -> bool {
    RECORDS.with_borrow_mut(|records| records.get_mut(&id).is_some_and(|record| std::mem::take(&mut record.tinted)))
}

pub(crate) fn is_chrome(id: WebViewId) -> bool {
    RECORDS.with_borrow(|records| records.get(&id).is_some_and(|record| record.chrome))
}

pub(crate) fn is_interface(id: WebViewId) -> bool {
    RECORDS.with_borrow(|records| records.get(&id).is_some_and(|record| record.interface))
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

pub(crate) fn load_started(id: WebViewId, url: &str) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.load_failed = false;
            record.loading = url.to_owned();
        }
    });
}

pub(crate) fn set_failure_page(id: WebViewId, step: FailurePage) {
    let scripts = RECORDS.with_borrow_mut(|records| {
        let record = records.get_mut(&id)?;
        record.failure_page = step;
        (step == FailurePage::None).then(|| std::mem::take(&mut record.held_scripts))
    });
    scripts.into_iter().flatten().for_each(runtime::schedule);
}

pub(crate) fn hold_script(id: WebViewId, script: Script) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.held_scripts.push(script);
        }
    });
}

pub(crate) fn hold_until_failure_shows(id: WebViewId, address: &str) -> bool {
    RECORDS.with_borrow_mut(|records| match records.get_mut(&id) {
        Some(record) if record.failure_page != FailurePage::None => {
            record.held_address = Some(address.to_owned());
            true
        }
        _ => false,
    })
}

pub(crate) fn take_held_address(id: WebViewId) -> Option<String> {
    RECORDS.with_borrow_mut(|records| records.get_mut(&id).and_then(|record| record.held_address.take()))
}

pub(crate) fn asked_for(id: WebViewId, address: &str, sends_data: bool) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id)
            && (sends_data || record.sent_to.as_deref() == Some(address))
        {
            record.sent_to = sends_data.then(|| address.to_owned());
        }
    });
}

pub(crate) fn may_repeat(id: WebViewId, address: &str) -> bool {
    RECORDS.with_borrow_mut(|records| {
        let Some(record) = records.get_mut(&id).filter(|record| record.sent_to.as_deref() != Some(address)) else {
            return false;
        };
        if record.repeats.0 != address {
            record.repeats = (address.to_owned(), 0);
        }
        record.repeats.1 += 1;
        record.repeats.1 <= CONNECTIONS_PER_HOST
    })
}

pub(crate) fn load_settled(id: WebViewId) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.repeats = Default::default();
        }
    });
}

pub(crate) fn failure_page(id: WebViewId) -> FailurePage {
    RECORDS.with_borrow(|records| records.get(&id).map(|record| record.failure_page).unwrap_or_default())
}

pub(crate) fn set_printable(id: WebViewId, printable: bool) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&id) {
            record.printable = printable;
        }
    });
}

pub(crate) fn is_printable(widget: Ptr) -> bool {
    id_for(widget).is_some_and(|id| RECORDS.with_borrow(|records| records.get(&id).is_some_and(|record| record.printable)))
}

pub(crate) fn loading(id: WebViewId) -> String {
    RECORDS.with_borrow(|records| records.get(&id).map(|record| record.loading.clone()).unwrap_or_default())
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

pub(crate) fn forget_find(id: WebViewId) {
    RECORDS.with_borrow_mut(|records| records.get_mut(&id).and_then(|record| record.last_find.take()));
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
    fn a_dropped_load_is_repeated_a_few_times_unless_it_sent_data() {
        let id = WebViewId(4711);
        register(std::ptr::without_provenance_mut(4711), id, false, false, false);
        let address = "https://shop.test/";
        assert_eq!([(); 8].map(|()| may_repeat(id, address)), [true, true, true, true, true, true, false, false]);
        assert!(may_repeat(id, "https://other.test/"));
        assert!(may_repeat(id, address));
        load_settled(id);
        asked_for(id, address, true);
        assert!(!may_repeat(id, address), "a form would be sent as a plain request");
        asked_for(id, "https://frame.test/", false);
        assert!(!may_repeat(id, address));
        asked_for(id, address, false);
        assert!(may_repeat(id, address));
        unregister(id);
    }

    #[test]
    fn ids_round_trip_through_signal_data() {
        assert_eq!(id_from(data(WebViewId(42))), WebViewId(42));
    }
}
