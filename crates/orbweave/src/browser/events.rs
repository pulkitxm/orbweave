use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};

use serde::Serialize;
use serde_json::Value;

pub const RECENT_LIMIT: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BrowserEvent {
    pub cursor: String,
    pub kind: String,
    pub at_ms: i64,
    pub data: Value,
}

#[derive(Debug, Default)]
pub struct Events {
    next: u64,
    recent: VecDeque<BrowserEvent>,
    subscribers: Vec<Sender<BrowserEvent>>,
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
        event.cursor
    }

    pub fn subscribe(&mut self) -> Receiver<BrowserEvent> {
        let (sender, receiver) = channel();
        self.subscribers.push(sender);
        receiver
    }

    pub fn since(&self, cursor: Option<&str>) -> Vec<BrowserEvent> {
        let after = cursor.and_then(|c| c.strip_prefix('c')).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        self.recent.iter().filter(|event| event.cursor[1..].parse::<u64>().is_ok_and(|n| n > after)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn events_get_increasing_cursors_and_reach_subscribers() {
        let mut events = Events::default();
        let receiver = events.subscribe();
        let first = events.emit("tab.opened", json!({ "tab": "t1" }));
        let second = events.emit("tab.closed", json!({ "tab": "t1" }));
        assert_eq!((first.as_str(), second.as_str()), ("c1", "c2"));
        assert_eq!(receiver.recv().unwrap().kind, "tab.opened");
        assert_eq!(events.since(Some("c1")).len(), 1);
        assert_eq!(events.since(None).len(), 2);
    }
}
