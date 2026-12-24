use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};

use serde::Serialize;
use serde_json::Value;

pub const RECENT_LIMIT: usize = 1000;

pub const TYPES: &[&str] = &[
    "navigation",
    "load",
    "load_failed",
    "tab_created",
    "tab_closed",
    "popup",
    "dialog",
    "download_started",
    "download_done",
    "console_error",
    "request_failed",
    "watcher_fired",
    "approval_requested",
    "approval_resolved",
    "human_answered",
    "takeover",
    "resumed",
    "lease_expired",
    "kill_switch",
    "tab_slept",
    "tab_woke",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BrowserEvent {
    pub cursor: String,
    pub kind: String,
    pub at_ms: i64,
    pub data: Value,
}

impl BrowserEvent {
    pub fn number(&self) -> u64 {
        cursor_number(Some(&self.cursor))
    }

    pub fn tab(&self) -> Option<&str> {
        self.data.get("tab").and_then(Value::as_str)
    }
}

pub fn cursor_number(cursor: Option<&str>) -> u64 {
    cursor.and_then(|c| c.strip_prefix('c')).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventFilter {
    pub types: Vec<String>,
    pub tabs: Vec<String>,
}

impl EventFilter {
    pub fn matches(&self, event: &BrowserEvent) -> bool {
        let kind = self.types.is_empty() || self.types.iter().any(|wanted| wanted == &event.kind);
        let tab = self.tabs.is_empty() || event.tab().is_some_and(|tab| self.tabs.iter().any(|wanted| wanted == tab));
        kind && tab
    }
}

pub type Delivery = Box<dyn FnOnce(Vec<BrowserEvent>, String)>;

struct Waiter {
    id: u64,
    filter: EventFilter,
    deliver: Delivery,
}

#[derive(Default)]
pub struct Events {
    next: u64,
    recent: VecDeque<BrowserEvent>,
    subscribers: Vec<Sender<BrowserEvent>>,
    waiters: Vec<Waiter>,
    next_waiter: u64,
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Events").field("next", &self.next).field("waiters", &self.waiters.len()).finish()
    }
}

impl Events {
    pub fn emit(&mut self, kind: &str, data: Value) -> String {
        self.next += 1;
        let event = BrowserEvent { cursor: format!("c{}", self.next), kind: kind.to_owned(), at_ms: orbweave_sys::now_ms(), data };
        self.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
        self.recent.push_back(event.clone());
        while self.recent.len() > RECENT_LIMIT {
            self.recent.pop_front();
        }
        let (ready, waiting): (Vec<Waiter>, Vec<Waiter>) =
            std::mem::take(&mut self.waiters).into_iter().partition(|w| w.filter.matches(&event));
        self.waiters = waiting;
        for waiter in ready {
            (waiter.deliver)(vec![event.clone()], event.cursor.clone());
        }
        event.cursor
    }

    pub fn cursor(&self) -> String {
        format!("c{}", self.next)
    }

    pub fn subscribe(&mut self) -> Receiver<BrowserEvent> {
        let (sender, receiver) = channel();
        self.subscribers.push(sender);
        receiver
    }

    pub fn since(&self, cursor: Option<&str>) -> Vec<BrowserEvent> {
        let after = cursor_number(cursor);
        self.recent.iter().filter(|event| event.number() > after).cloned().collect()
    }

    pub fn read(&self, cursor: Option<&str>, filter: &EventFilter, limit: usize) -> (Vec<BrowserEvent>, String) {
        let matching: Vec<BrowserEvent> = self.since(cursor).into_iter().filter(|event| filter.matches(event)).collect();
        if matching.len() > limit {
            let kept: Vec<BrowserEvent> = matching.into_iter().take(limit).collect();
            let cursor = kept.last().map(|event| event.cursor.clone()).unwrap_or_else(|| self.cursor());
            return (kept, cursor);
        }
        (matching, self.cursor())
    }

    pub fn wait(&mut self, cursor: Option<&str>, filter: EventFilter, deliver: Delivery) -> Option<u64> {
        let backlog: Vec<BrowserEvent> = self.since(cursor).into_iter().filter(|event| filter.matches(event)).collect();
        if !backlog.is_empty() {
            let cursor = self.cursor();
            deliver(backlog, cursor);
            return None;
        }
        self.next_waiter += 1;
        let id = self.next_waiter;
        self.waiters.push(Waiter { id, filter, deliver });
        Some(id)
    }

    pub fn take_waiter(&mut self, id: u64) -> Option<Delivery> {
        let index = self.waiters.iter().position(|waiter| waiter.id == id)?;
        Some(self.waiters.remove(index).deliver)
    }

    pub fn waiting(&self) -> usize {
        self.waiters.len()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;

    #[test]
    fn events_get_increasing_cursors_and_reach_subscribers() {
        let mut events = Events::default();
        let receiver = events.subscribe();
        let first = events.emit("tab_created", json!({ "tab": "t1" }));
        let second = events.emit("tab_closed", json!({ "tab": "t1" }));
        assert_eq!((first.as_str(), second.as_str()), ("c1", "c2"));
        assert_eq!(receiver.recv().unwrap().kind, "tab_created");
        assert_eq!(events.since(Some("c1")).len(), 1);
        assert_eq!(events.since(None).len(), 2);
    }

    #[test]
    fn filters_match_types_and_tabs() {
        let event = BrowserEvent { cursor: "c3".into(), kind: "load".into(), at_ms: 0, data: json!({ "tab": "t2" }) };
        assert!(EventFilter::default().matches(&event));
        assert!(EventFilter { types: vec!["load".into()], tabs: vec![] }.matches(&event));
        assert!(!EventFilter { types: vec!["navigation".into()], tabs: vec![] }.matches(&event));
        assert!(!EventFilter { types: vec![], tabs: vec!["t9".into()] }.matches(&event));
        assert_eq!(event.number(), 3);
    }

    #[test]
    fn reads_page_through_the_ring_with_a_cursor() {
        let mut events = Events::default();
        for n in 0..5 {
            events.emit("load", json!({ "tab": format!("t{n}") }));
        }
        let (first, cursor) = events.read(None, &EventFilter::default(), 2);
        assert_eq!(first.len(), 2);
        assert_eq!(cursor, "c2");
        let (rest, cursor) = events.read(Some(&cursor), &EventFilter::default(), 10);
        assert_eq!(rest.len(), 3);
        assert_eq!(cursor, "c5");
    }

    #[test]
    fn waiters_get_backlog_at_once_or_the_next_match() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut events = Events::default();
        events.emit("load", json!({ "tab": "t1" }));
        let sink = Rc::clone(&seen);
        let filter = EventFilter { types: vec!["load".into()], tabs: vec![] };
        assert_eq!(events.wait(None, filter.clone(), Box::new(move |found, cursor| sink.borrow_mut().push((found.len(), cursor)))), None);
        assert_eq!(seen.borrow().as_slice(), &[(1, "c1".to_string())]);
        let sink = Rc::clone(&seen);
        let id = events.wait(Some("c1"), filter, Box::new(move |found, cursor| sink.borrow_mut().push((found.len(), cursor))));
        assert!(id.is_some());
        events.emit("navigation", json!({ "tab": "t1" }));
        assert_eq!(events.waiting(), 1);
        events.emit("load", json!({ "tab": "t1" }));
        assert_eq!(events.waiting(), 0);
        assert_eq!(seen.borrow().last(), Some(&(1, "c3".to_string())));
    }

    #[test]
    fn timed_out_waiters_can_be_taken_back() {
        let mut events = Events::default();
        let id = events.wait(None, EventFilter::default(), Box::new(|_, _| {})).unwrap();
        assert!(events.take_waiter(id).is_some());
        assert!(events.take_waiter(id).is_none());
    }
}
