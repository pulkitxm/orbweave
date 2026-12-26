use std::collections::{BTreeSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};

use orbweave_net::{CancelFlag, CancelHook};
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
    "shields_updated",
    "context_menu",
];

const OWNED: &[&str] = &["watcher_", "download_"];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BrowserEvent {
    pub cursor: String,
    pub kind: String,
    pub at_ms: i64,
    pub data: Value,
    #[serde(skip)]
    pub hidden: bool,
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
    pub include_hidden: bool,
    pub agent: Option<String>,
    pub hidden_tabs: BTreeSet<String>,
}

impl EventFilter {
    pub fn visible(&self, event: &BrowserEvent) -> bool {
        self.include_hidden
            || !(event.hidden || self.belongs_to_another(event) || event.tab().is_some_and(|tab| self.hidden_tabs.contains(tab)))
    }

    fn belongs_to_another(&self, event: &BrowserEvent) -> bool {
        let owned = OWNED.iter().any(|prefix| event.kind.starts_with(prefix));
        owned && event.data.get("owner").and_then(Value::as_str) != self.agent.as_deref()
    }

    pub fn matches(&self, event: &BrowserEvent) -> bool {
        if !self.visible(event) {
            return false;
        }
        let kind = self.types.is_empty() || self.types.iter().any(|wanted| wanted == &event.kind);
        let tab = self.tabs.is_empty() || event.tab().is_some_and(|tab| self.tabs.iter().any(|wanted| wanted == tab));
        kind && tab
    }
}

pub type Delivery = Box<dyn FnOnce(Option<(Vec<BrowserEvent>, String)>)>;

pub struct Subscription {
    sender: Sender<Option<BrowserEvent>>,
    pub receiver: Receiver<Option<BrowserEvent>>,
}

impl Subscription {
    pub fn stop_on(&self, cancel: &CancelFlag) -> CancelHook {
        let sender = self.sender.clone();
        cancel.on_cancel(move || {
            let _ = sender.send(None);
        })
    }
}

struct Waiter {
    id: u64,
    agent: Option<String>,
    filter: EventFilter,
    deliver: Delivery,
}

#[derive(Default)]
pub struct Events {
    next: u64,
    recent: VecDeque<BrowserEvent>,
    subscribers: Vec<(Option<String>, Sender<Option<BrowserEvent>>)>,
    waiters: Vec<Waiter>,
    next_waiter: u64,
    pub hidden_tabs: BTreeSet<String>,
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Events").field("next", &self.next).field("waiters", &self.waiters.len()).finish()
    }
}

impl Events {
    pub fn emit(&mut self, kind: &str, data: Value) -> String {
        self.next += 1;
        let hidden = data.get("tab").and_then(Value::as_str).is_some_and(|tab| self.hidden_tabs.contains(tab));
        let event = BrowserEvent { cursor: format!("c{}", self.next), kind: kind.to_owned(), at_ms: orbweave_sys::now_ms(), data, hidden };
        self.subscribers.retain(|(_, subscriber)| subscriber.send(Some(event.clone())).is_ok());
        self.recent.push_back(event.clone());
        while self.recent.len() > RECENT_LIMIT {
            self.recent.pop_front();
        }
        let (ready, waiting): (Vec<Waiter>, Vec<Waiter>) =
            std::mem::take(&mut self.waiters).into_iter().partition(|w| w.filter.matches(&event));
        self.waiters = waiting;
        for waiter in ready {
            (waiter.deliver)(Some((vec![event.clone()], event.cursor.clone())));
        }
        event.cursor
    }

    pub fn cursor(&self) -> String {
        format!("c{}", self.next)
    }

    pub fn subscribe(&mut self, agent: Option<&str>) -> Subscription {
        let (sender, receiver) = channel();
        self.subscribers.push((agent.map(str::to_owned), sender.clone()));
        Subscription { sender, receiver }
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

    pub fn wait(&mut self, cursor: Option<&str>, filter: EventFilter, agent: Option<String>, deliver: Delivery) -> Option<u64> {
        let backlog: Vec<BrowserEvent> = self.since(cursor).into_iter().filter(|event| filter.matches(event)).collect();
        if !backlog.is_empty() {
            let cursor = self.cursor();
            deliver(Some((backlog, cursor)));
            return None;
        }
        self.next_waiter += 1;
        let id = self.next_waiter;
        self.waiters.push(Waiter { id, agent, filter, deliver });
        Some(id)
    }

    pub fn cancel_agent(&mut self, agent: Option<&str>) -> usize {
        let ended = |owner: Option<&str>| owner.is_some_and(|owner| agent.is_none_or(|agent| agent == owner));
        self.subscribers.retain(|(owner, subscriber)| {
            let over = ended(owner.as_deref());
            if over {
                let _ = subscriber.send(None);
            }
            !over
        });
        let (cancelled, kept): (Vec<Waiter>, Vec<Waiter>) =
            std::mem::take(&mut self.waiters).into_iter().partition(|waiter| ended(waiter.agent.as_deref()));
        self.waiters = kept;
        let count = cancelled.len();
        for waiter in cancelled {
            (waiter.deliver)(None);
        }
        count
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
        let receiver = events.subscribe(None).receiver;
        let first = events.emit("tab_created", json!({ "tab": "t1" }));
        let second = events.emit("tab_closed", json!({ "tab": "t1" }));
        assert_eq!((first.as_str(), second.as_str()), ("c1", "c2"));
        assert_eq!(receiver.recv().unwrap().unwrap().kind, "tab_created");
        assert_eq!(events.since(Some("c1")).len(), 1);
        assert_eq!(events.since(None).len(), 2);
    }

    #[test]
    fn a_stopped_agent_loses_its_stream_and_others_keep_theirs() {
        let mut events = Events::default();
        let (stopped, other, person) = (events.subscribe(Some("a")), events.subscribe(Some("b")), events.subscribe(None));
        events.cancel_agent(Some("a"));
        events.emit("load", json!({ "tab": "t1" }));
        assert_eq!(stopped.receiver.try_iter().collect::<Vec<_>>(), [None]);
        for kept in [&other, &person] {
            assert!(kept.receiver.try_iter().all(|event| event.is_some_and(|event| event.kind == "load")));
        }
        events.cancel_agent(None);
        assert_eq!(other.receiver.try_iter().collect::<Vec<_>>(), [None]);
        assert_eq!(person.receiver.try_iter().count(), 0);
    }

    #[test]
    fn filters_match_types_and_tabs() {
        let event = BrowserEvent { cursor: "c3".into(), kind: "load".into(), at_ms: 0, data: json!({ "tab": "t2" }), hidden: false };
        assert!(EventFilter::default().matches(&event));
        assert!(EventFilter { types: vec!["load".into()], ..EventFilter::default() }.matches(&event));
        assert!(!EventFilter { types: vec!["navigation".into()], ..EventFilter::default() }.matches(&event));
        assert!(!EventFilter { tabs: vec!["t9".into()], ..EventFilter::default() }.matches(&event));
        assert_eq!(event.number(), 3);
    }

    #[test]
    fn events_from_hidden_tabs_reach_only_the_user() {
        let mut events = Events::default();
        let receiver = events.subscribe(None).receiver;
        events.hidden_tabs.insert("t2".into());
        events.emit("load", json!({ "tab": "t2", "url": "https://bank.test/" }));
        events.emit("load", json!({ "tab": "t3" }));
        let first = receiver.recv().unwrap().unwrap();
        assert!(first.hidden);
        let agent = EventFilter::default();
        assert!(!agent.matches(&first));
        assert!(EventFilter { include_hidden: true, ..EventFilter::default() }.matches(&first));
        let (seen, _) = events.read(None, &agent, 10);
        assert_eq!(seen.iter().filter_map(BrowserEvent::tab).collect::<Vec<_>>(), vec!["t3"]);
        events.hidden_tabs.clear();
        let later = EventFilter { hidden_tabs: ["t3".to_string()].into(), ..EventFilter::default() };
        assert!(events.read(None, &later, 10).0.is_empty());
    }

    #[test]
    fn stopping_an_agent_cancels_its_waiters() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut events = Events::default();
        for agent in ["codex", "claude"] {
            let sink = Rc::clone(&seen);
            events.wait(None, EventFilter::default(), Some(agent.into()), Box::new(move |found| sink.borrow_mut().push(found.is_none())));
        }
        events.wait(None, EventFilter::default(), None, Box::new(|_| {}));
        assert_eq!(events.cancel_agent(Some("codex")), 1);
        assert_eq!(seen.borrow().as_slice(), &[true]);
        assert_eq!(events.cancel_agent(None), 1);
        assert_eq!(events.waiting(), 1);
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
        let filter = EventFilter { types: vec!["load".into()], ..EventFilter::default() };
        let record = |sink: Rc<RefCell<Vec<(usize, String)>>>| -> Delivery {
            Box::new(move |found| {
                let (found, cursor) = found.unwrap();
                sink.borrow_mut().push((found.len(), cursor));
            })
        };
        assert_eq!(events.wait(None, filter.clone(), None, record(sink)), None);
        assert_eq!(seen.borrow().as_slice(), &[(1, "c1".to_string())]);
        let sink = Rc::clone(&seen);
        let id = events.wait(Some("c1"), filter, None, record(sink));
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
        let id = events.wait(None, EventFilter::default(), None, Box::new(|_| {})).unwrap();
        assert!(events.take_waiter(id).is_some());
        assert!(events.take_waiter(id).is_none());
    }
}
