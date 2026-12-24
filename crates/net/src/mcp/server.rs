use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::era::{self, Era, Protocol};
use super::hub::{Change, Filter, Hub};
use super::provider::{
    CacheHint, CallContext, CallError, PromptProvider, ResourceError, ResourceProvider, ToolProvider, Transport, VendorHandler,
};
use super::{LEGACY_RESOURCE_NOT_FOUND, META_SERVER_INFO, META_SUBSCRIPTION_ID, supported_versions};
use crate::jsonrpc::{Error, Id};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub title: Option<String>,
    pub instructions: Option<String>,
}

impl ServerInfo {
    pub fn new(name: &str, version: &str) -> Self {
        Self { name: name.to_owned(), version: version.to_owned(), title: None, instructions: None }
    }

    pub fn with_title(mut self, title: &str) -> Self {
        self.title = Some(title.to_owned());
        self
    }

    pub fn with_instructions(mut self, instructions: &str) -> Self {
        self.instructions = Some(instructions.to_owned());
        self
    }

    fn identity(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("name".into(), json!(self.name));
        obj.insert("version".into(), json!(self.version));
        if let Some(title) = &self.title {
            obj.insert("title".into(), json!(title));
        }
        Value::Object(obj)
    }
}

pub(crate) enum Outcome {
    Reply(Result<Value, Error>),
    Listen(Filter),
    Cancelled,
}

pub(crate) const DISCOVER_CACHE: CacheHint = CacheHint { ttl_ms: 3_600_000, scope: super::CacheScope::Public };
pub(crate) const LIST_CACHE: CacheHint = CacheHint { ttl_ms: 300_000, scope: super::CacheScope::Private };

pub struct Server {
    info: ServerInfo,
    tools: Arc<dyn ToolProvider>,
    resources: Option<Arc<dyn ResourceProvider>>,
    prompts: Option<Arc<dyn PromptProvider>>,
    vendors: Vec<Arc<dyn VendorHandler>>,
    pub(crate) hub: Hub,
}

impl Server {
    pub fn new(info: ServerInfo, tools: impl ToolProvider) -> Self {
        Self { info, tools: Arc::new(tools), resources: None, prompts: None, vendors: Vec::new(), hub: Hub::default() }
    }

    pub fn with_resources(mut self, resources: impl ResourceProvider) -> Self {
        self.resources = Some(Arc::new(resources));
        self
    }

    pub fn with_prompts(mut self, prompts: impl PromptProvider) -> Self {
        self.prompts = Some(Arc::new(prompts));
        self
    }

    pub fn with_vendor(mut self, vendor: impl VendorHandler) -> Self {
        self.vendors.push(Arc::new(vendor));
        self
    }

    pub fn info(&self) -> &ServerInfo {
        &self.info
    }

    pub fn notify_tools_changed(&self) {
        self.hub.publish(Change::ToolsListChanged);
    }

    pub fn notify_resources_changed(&self) {
        self.hub.publish(Change::ResourcesListChanged);
    }

    pub fn notify_prompts_changed(&self) {
        self.hub.publish(Change::PromptsListChanged);
    }

    pub fn notify_resource_updated(&self, uri: &str) {
        self.hub.publish(Change::ResourceUpdated(uri.to_owned()));
    }

    pub fn close_subscriptions(&self) {
        self.hub.publish(Change::Shutdown);
    }

    pub fn subscriber_count(&self) -> usize {
        self.hub.subscriber_count()
    }

    pub(crate) fn has_resources(&self) -> bool {
        self.resources.is_some()
    }

    pub(crate) fn has_prompts(&self) -> bool {
        self.prompts.is_some()
    }

    fn capabilities(&self, era: Era, transport: Transport) -> Value {
        let list_changed = era == Era::Modern || transport == Transport::Stream;
        let mut caps = Map::new();
        caps.insert("tools".into(), json!({ "listChanged": list_changed }));
        if self.resources.is_some() {
            caps.insert("resources".into(), json!({ "listChanged": list_changed, "subscribe": era == Era::Modern }));
        }
        if self.prompts.is_some() {
            caps.insert("prompts".into(), json!({ "listChanged": list_changed }));
        }
        Value::Object(caps)
    }

    pub(crate) fn decorate(&self, protocol: &Protocol, mut result: Value, cache: Option<CacheHint>) -> Value {
        if protocol.era != Era::Modern {
            return result;
        }
        let Value::Object(map) = &mut result else { return result };
        if let Some(cache) = cache {
            map.insert("ttlMs".into(), json!(cache.ttl_ms));
            map.insert("cacheScope".into(), json!(cache.scope.as_str()));
        }
        map.entry("resultType").or_insert_with(|| json!("complete"));
        let meta = map.entry("_meta").or_insert_with(|| json!({}));
        if let Value::Object(meta) = meta {
            meta.insert(META_SERVER_INFO.into(), self.info.identity());
        }
        result
    }

    pub(crate) fn listen_closed(&self, protocol: &Protocol, id: &Id) -> Value {
        let result = json!({ "_meta": { META_SUBSCRIPTION_ID: id.to_value() } });
        self.decorate(protocol, result, None)
    }

    pub(crate) fn initialize(&self, params: &Value, transport: Transport) -> (Value, Protocol) {
        let requested = params.get("protocolVersion").and_then(Value::as_str);
        let version = era::negotiate_legacy(requested);
        let mut protocol = Protocol::legacy(version);
        if let Some(caps) = params.get("capabilities").filter(|c| c.is_object()) {
            protocol.client_capabilities = caps.clone();
        }
        protocol.client_info = params.get("clientInfo").cloned();
        let mut result = Map::new();
        result.insert("protocolVersion".into(), json!(version));
        result.insert("capabilities".into(), self.capabilities(Era::Legacy, transport));
        result.insert("serverInfo".into(), self.info.identity());
        if let Some(instructions) = &self.info.instructions {
            result.insert("instructions".into(), json!(instructions));
        }
        (Value::Object(result), protocol)
    }

    pub(crate) fn is_deferred(&self, method: &str) -> bool {
        matches!(method, "tools/call" | "resources/read" | "prompts/get" | "subscriptions/listen") || self.vendor_for(method).is_some()
    }

    pub(crate) fn is_vendor(&self, method: &str) -> bool {
        self.vendor_for(method).is_some()
    }

    fn vendor_for(&self, method: &str) -> Option<&Arc<dyn VendorHandler>> {
        self.vendors.iter().find(|v| !v.prefix().is_empty() && method.starts_with(v.prefix()))
    }

    pub(crate) fn dispatch(&self, method: &str, params: &Value, context: &CallContext) -> Outcome {
        catch_unwind(AssertUnwindSafe(|| self.route(method, params, context)))
            .unwrap_or_else(|_| Outcome::Reply(Err(Error::internal(format!("{method} failed inside the server")))))
    }

    fn route(&self, method: &str, params: &Value, context: &CallContext) -> Outcome {
        let protocol = &context.protocol;
        let modern = protocol.is_modern();
        let reply = |result: Value, cache: Option<CacheHint>| Outcome::Reply(Ok(self.decorate(protocol, result, cache)));
        let caller = &context.caller;
        if let Some(vendor) = self.vendor_for(method) {
            return match vendor.handle(method, params.clone(), context) {
                Ok(value) => Outcome::Reply(Ok(value)),
                Err(CallError::NotFound) => Outcome::Reply(Err(Error::method_not_found(method))),
                Err(CallError::Cancelled) => Outcome::Cancelled,
                Err(CallError::Rpc(e)) => Outcome::Reply(Err(e)),
            };
        }
        match method {
            "ping" if !modern => reply(json!({}), None),
            "server/discover" => {
                let mut result = Map::new();
                result.insert("supportedVersions".into(), json!(supported_versions()));
                result.insert("capabilities".into(), self.capabilities(protocol.era, caller.transport));
                if let Some(instructions) = &self.info.instructions {
                    result.insert("instructions".into(), json!(instructions));
                }
                if !modern {
                    result.insert("serverInfo".into(), self.info.identity());
                }
                reply(Value::Object(result), Some(DISCOVER_CACHE))
            }
            "tools/list" => reply(json!({ "tools": self.tools.tools(caller) }), Some(LIST_CACHE)),
            "tools/call" => self.call_tool(params, context),
            "resources/list" | "resources/templates/list" | "resources/read" if self.resources.is_some() => {
                self.resource_method(method, params, context)
            }
            "prompts/list" | "prompts/get" if self.prompts.is_some() => self.prompt_method(method, params, context),
            "subscriptions/listen" if modern => match Filter::parse(params.get("notifications")) {
                Ok(filter) => Outcome::Listen(filter.restrict(self.has_resources(), self.has_prompts())),
                Err(e) => Outcome::Reply(Err(e)),
            },
            _ => Outcome::Reply(Err(Error::method_not_found(method))),
        }
    }

    fn call_tool(&self, params: &Value, context: &CallContext) -> Outcome {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Outcome::Reply(Err(Error::invalid_params("tools/call requires a string name")));
        };
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(args)) => Value::Object(args.clone()),
            Some(_) => return Outcome::Reply(Err(Error::invalid_params("arguments must be an object"))),
        };
        let outcome = self.tools.call(name, arguments, context);
        if context.is_cancelled() {
            return Outcome::Cancelled;
        }
        match outcome {
            Ok(result) => {
                let value = result.to_value(context.protocol.supports_structured_content());
                Outcome::Reply(Ok(self.decorate(&context.protocol, value, None)))
            }
            Err(CallError::NotFound) => Outcome::Reply(Err(Error::invalid_params(format!("Unknown tool: {name}")))),
            Err(CallError::Cancelled) => Outcome::Cancelled,
            Err(CallError::Rpc(e)) => Outcome::Reply(Err(e)),
        }
    }

    fn resource_method(&self, method: &str, params: &Value, context: &CallContext) -> Outcome {
        let Some(resources) = &self.resources else { return Outcome::Reply(Err(Error::method_not_found(method))) };
        let protocol = &context.protocol;
        match method {
            "resources/list" => {
                let result = json!({ "resources": resources.resources(&context.caller) });
                Outcome::Reply(Ok(self.decorate(protocol, result, Some(resources.list_cache()))))
            }
            "resources/templates/list" => {
                let result = json!({ "resourceTemplates": resources.templates(&context.caller) });
                Outcome::Reply(Ok(self.decorate(protocol, result, Some(resources.list_cache()))))
            }
            _ => {
                let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                    return Outcome::Reply(Err(Error::invalid_params("resources/read requires a string uri")));
                };
                match resources.read(uri, context) {
                    _ if context.is_cancelled() => Outcome::Cancelled,
                    Ok(read) => Outcome::Reply(Ok(self.decorate(protocol, json!({ "contents": read.contents }), Some(read.cache)))),
                    Err(ResourceError::NotFound) => {
                        let code = if protocol.is_modern() { crate::jsonrpc::INVALID_PARAMS } else { LEGACY_RESOURCE_NOT_FOUND };
                        Outcome::Reply(Err(Error::new(code, format!("Resource not found: {uri}")).with_data(json!({ "uri": uri }))))
                    }
                    Err(ResourceError::Cancelled) => Outcome::Cancelled,
                    Err(ResourceError::Rpc(e)) => Outcome::Reply(Err(e)),
                }
            }
        }
    }

    fn prompt_method(&self, method: &str, params: &Value, context: &CallContext) -> Outcome {
        let Some(prompts) = &self.prompts else { return Outcome::Reply(Err(Error::method_not_found(method))) };
        let protocol = &context.protocol;
        if method == "prompts/list" {
            let result = json!({ "prompts": prompts.prompts(&context.caller) });
            return Outcome::Reply(Ok(self.decorate(protocol, result, Some(LIST_CACHE))));
        }
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Outcome::Reply(Err(Error::invalid_params("prompts/get requires a string name")));
        };
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(args)) => Value::Object(args.clone()),
            Some(_) => return Outcome::Reply(Err(Error::invalid_params("arguments must be an object"))),
        };
        match prompts.get(name, arguments, context) {
            _ if context.is_cancelled() => Outcome::Cancelled,
            Ok(value) => Outcome::Reply(Ok(self.decorate(protocol, value, None))),
            Err(CallError::NotFound) => Outcome::Reply(Err(Error::invalid_params(format!("Unknown prompt: {name}")))),
            Err(CallError::Cancelled) => Outcome::Cancelled,
            Err(CallError::Rpc(e)) => Outcome::Reply(Err(e)),
        }
    }
}

pub(crate) fn progress_token(params: &Value) -> Option<Value> {
    params.get("_meta").and_then(|m| m.get("progressToken")).filter(|t| t.is_string() || t.is_i64()).cloned()
}
