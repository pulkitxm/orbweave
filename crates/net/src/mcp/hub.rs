use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::{Map, Value, json};

use super::META_SUBSCRIPTION_ID;
use crate::cancel::{CancelFlag, CancelHook};
use crate::http::ShutdownSignal;
use crate::jsonrpc::{Error, Id};
use crate::sync::lock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    ToolsListChanged,
    ResourcesListChanged,
    PromptsListChanged,
    ResourceUpdated(String),
    Shutdown,
    Stopped,
}

#[derive(Default)]
pub(crate) struct Hub {
    next: AtomicU64,
    subscribers: Mutex<Vec<(u64, Sender<Change>)>>,
}

pub(crate) struct Subscription<'a> {
    hub: &'a Hub,
    id: u64,
    sender: Sender<Change>,
    pub receiver: Receiver<Change>,
}

impl Subscription<'_> {
    fn stopper(&self) -> impl FnOnce() + Send + use<> {
        let sender = self.sender.clone();
        move || {
            let _ = sender.send(Change::Stopped);
        }
    }

    pub fn stop_on(&self, cancel: &CancelFlag) -> CancelHook {
        cancel.on_cancel(self.stopper())
    }

    pub fn stop_when(&self, shutdown: &ShutdownSignal) -> CancelHook {
        shutdown.on_set(self.stopper())
    }
}

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        lock(&self.hub.subscribers).retain(|(id, _)| *id != self.id);
    }
}

impl Hub {
    pub fn subscribe(&self) -> Subscription<'_> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        lock(&self.subscribers).push((id, tx.clone()));
        Subscription { hub: self, id, sender: tx, receiver: rx }
    }

    pub fn publish(&self, change: Change) {
        lock(&self.subscribers).retain(|(_, tx)| tx.send(change.clone()).is_ok());
    }

    pub fn subscriber_count(&self) -> usize {
        lock(&self.subscribers).len()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub tools: bool,
    pub resources: bool,
    pub prompts: bool,
    pub resource_uris: Vec<String>,
}

fn flag(obj: &Map<String, Value>, key: &str) -> Result<bool, Error> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Error::invalid_params(format!("notifications.{key} must be a boolean"))),
    }
}

impl Filter {
    pub fn parse(raw: Option<&Value>) -> Result<Filter, Error> {
        let obj = match raw {
            None | Some(Value::Null) => return Ok(Filter::default()),
            Some(Value::Object(obj)) => obj,
            Some(_) => return Err(Error::invalid_params("notifications must be an object")),
        };
        let resource_uris = match obj.get("resourceSubscriptions") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| v.as_str().map(str::to_owned).ok_or_else(|| Error::invalid_params("resourceSubscriptions must hold strings")))
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(Error::invalid_params("resourceSubscriptions must be an array")),
        };
        Ok(Filter {
            tools: flag(obj, "toolsListChanged")?,
            resources: flag(obj, "resourcesListChanged")?,
            prompts: flag(obj, "promptsListChanged")?,
            resource_uris,
        })
    }

    pub fn restrict(self, has_resources: bool, has_prompts: bool) -> Filter {
        Filter {
            tools: self.tools,
            resources: self.resources && has_resources,
            prompts: self.prompts && has_prompts,
            resource_uris: if has_resources { self.resource_uris } else { Vec::new() },
        }
    }

    pub fn to_value(&self) -> Value {
        let mut obj = Map::new();
        if self.tools {
            obj.insert("toolsListChanged".into(), json!(true));
        }
        if self.prompts {
            obj.insert("promptsListChanged".into(), json!(true));
        }
        if self.resources {
            obj.insert("resourcesListChanged".into(), json!(true));
        }
        if !self.resource_uris.is_empty() {
            obj.insert("resourceSubscriptions".into(), json!(self.resource_uris));
        }
        Value::Object(obj)
    }

    pub fn notification_for(&self, change: &Change) -> Option<(&'static str, Map<String, Value>)> {
        let mut params = Map::new();
        let method = match change {
            Change::ToolsListChanged if self.tools => "notifications/tools/list_changed",
            Change::ResourcesListChanged if self.resources => "notifications/resources/list_changed",
            Change::PromptsListChanged if self.prompts => "notifications/prompts/list_changed",
            Change::ResourceUpdated(uri) if self.resource_uris.iter().any(|u| u == uri) => {
                params.insert("uri".into(), json!(uri));
                "notifications/resources/updated"
            }
            _ => return None,
        };
        Some((method, params))
    }
}

fn tag(id: &Id, mut params: Map<String, Value>) -> Value {
    params.insert("_meta".into(), json!({ META_SUBSCRIPTION_ID: id.to_value() }));
    Value::Object(params)
}

pub(crate) fn acknowledgement(id: &Id, filter: &Filter) -> Value {
    let mut params = Map::new();
    params.insert("notifications".into(), filter.to_value());
    json!({ "jsonrpc": "2.0", "method": "notifications/subscriptions/acknowledged", "params": tag(id, params) })
}

pub(crate) fn tagged_notification(id: &Id, method: &str, params: Map<String, Value>) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": tag(id, params) })
}

pub(crate) fn untagged_notification(method: &str) -> Value {
    json!({ "jsonrpc": "2.0", "method": method })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_parsing_and_restriction() {
        let raw = json!({ "toolsListChanged": true, "promptsListChanged": true, "resourceSubscriptions": ["a://1"] });
        let filter = Filter::parse(Some(&raw)).unwrap();
        assert!(filter.tools && filter.prompts && !filter.resources);
        let honored = filter.restrict(true, false);
        assert_eq!(honored.to_value(), json!({ "toolsListChanged": true, "resourceSubscriptions": ["a://1"] }));
        assert!(Filter::parse(Some(&json!({ "toolsListChanged": "yes" }))).is_err());
        assert!(Filter::parse(Some(&json!({ "resourceSubscriptions": [1] }))).is_err());
        assert!(Filter::parse(Some(&json!([]))).is_err());
        assert_eq!(Filter::parse(None).unwrap(), Filter::default());
    }

    #[test]
    fn notifications_follow_filter() {
        let filter = Filter { tools: true, resource_uris: vec!["a://1".into()], ..Filter::default() };
        assert_eq!(filter.notification_for(&Change::ToolsListChanged).unwrap().0, "notifications/tools/list_changed");
        assert!(filter.notification_for(&Change::PromptsListChanged).is_none());
        assert!(filter.notification_for(&Change::ResourceUpdated("a://2".into())).is_none());
        let (method, params) = filter.notification_for(&Change::ResourceUpdated("a://1".into())).unwrap();
        assert_eq!(method, "notifications/resources/updated");
        let tagged = tagged_notification(&Id::Number(4), method, params);
        assert_eq!(tagged["params"], json!({ "uri": "a://1", "_meta": { META_SUBSCRIPTION_ID: 4 } }));
    }

    #[test]
    fn acknowledgement_shape() {
        let filter = Filter { tools: true, ..Filter::default() };
        let ack = acknowledgement(&Id::String("listen-1".into()), &filter);
        assert_eq!(
            ack,
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/subscriptions/acknowledged",
                "params": { "_meta": { META_SUBSCRIPTION_ID: "listen-1" }, "notifications": { "toolsListChanged": true } }
            })
        );
    }

    #[test]
    fn a_cancelled_subscription_is_told_to_stop() {
        let hub = Hub::default();
        let subscription = hub.subscribe();
        let cancel = CancelFlag::new();
        let hook = subscription.stop_on(&cancel);
        cancel.cancel();
        assert_eq!(subscription.receiver.recv().unwrap(), Change::Stopped);
        drop(hook);
        assert!(subscription.receiver.try_recv().is_err());
    }

    #[test]
    fn hub_delivers_and_unsubscribes_on_drop() {
        let hub = Hub::default();
        let sub = hub.subscribe();
        hub.publish(Change::ToolsListChanged);
        assert_eq!(sub.receiver.recv().unwrap(), Change::ToolsListChanged);
        assert_eq!(hub.subscriber_count(), 1);
        drop(sub);
        assert_eq!(hub.subscriber_count(), 0);
    }
}
