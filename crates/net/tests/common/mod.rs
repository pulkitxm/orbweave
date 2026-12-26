#![allow(dead_code)]

pub mod mutate;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use orbweave_net::jsonrpc::Error;
use orbweave_net::mcp::{
    CacheHint, CallContext, CallError, Caller, PromptProvider, ResourceError, ResourceProvider, ResourceRead, Server, ServerInfo,
    ToolProvider, ToolResult, Transport, VendorHandler,
};
use serde_json::{Value, json};

pub const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

#[derive(Default)]
pub struct Observed {
    pub cancelled: AtomicBool,
    pub slow_started: AtomicBool,
    pub calls: AtomicUsize,
    pub last_principal: Mutex<Option<String>>,
}

pub struct FakeTools {
    pub observed: Arc<Observed>,
}

fn tool(name: &str, description: &str) -> Value {
    json!({ "name": name, "description": description, "inputSchema": { "type": "object" } })
}

impl ToolProvider for FakeTools {
    fn tools(&self, caller: &Caller) -> Vec<Value> {
        let mut tools = vec![
            tool("echo", "Echo arguments back"),
            tool("fail", "Always fails as a tool error"),
            tool("progress", "Reports progress three times"),
            tool("screenshot", "Returns a PNG"),
            tool("slow", "Runs until cancelled"),
            tool("名前", "Non ASCII name"),
        ];
        if caller.transport == Transport::Http {
            tools.push(tool("http_only", "Visible on HTTP"));
        }
        tools
    }

    fn call(&self, name: &str, arguments: Value, context: &CallContext) -> Result<ToolResult, CallError> {
        self.observed.calls.fetch_add(1, Ordering::SeqCst);
        *self.observed.last_principal.lock().unwrap() = context.caller.principal.clone();
        match name {
            "echo" | "名前" | "http_only" => Ok(ToolResult::json(arguments)),
            "fail" => Ok(ToolResult::error("/quality must be <= 100")),
            "screenshot" => Ok(ToolResult::json(json!({ "width": 1, "height": 1 })).with_png(PNG.to_vec())),
            "progress" => {
                for i in 1..=3 {
                    context.progress.report(f64::from(i), Some(3.0), Some(&format!("step {i}")));
                    thread::sleep(Duration::from_millis(20));
                }
                Ok(ToolResult::json(json!({ "done": true })))
            }
            "slow" => {
                self.observed.slow_started.store(true, Ordering::SeqCst);
                let deadline = Instant::now() + Duration::from_secs(60);
                while Instant::now() < deadline {
                    if context.is_cancelled() {
                        self.observed.cancelled.store(true, Ordering::SeqCst);
                        return Err(CallError::Cancelled);
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(ToolResult::text("finished"))
            }
            "rpc_error" => Err(CallError::Rpc(Error::internal("boom"))),
            "give_up" => Err(CallError::Cancelled),
            "explode" => panic!("tool exploded"),
            _ => Err(CallError::NotFound),
        }
    }
}

pub struct FakeResources;

impl ResourceProvider for FakeResources {
    fn resources(&self, _caller: &Caller) -> Vec<Value> {
        vec![json!({ "uri": "orbweave://tabs", "name": "tabs", "mimeType": "application/json" })]
    }

    fn templates(&self, _caller: &Caller) -> Vec<Value> {
        vec![json!({ "uriTemplate": "orbweave://tabs/{tab_id}/text", "name": "tab text" })]
    }

    fn read(&self, uri: &str, _context: &CallContext) -> Result<ResourceRead, ResourceError> {
        match uri {
            "orbweave://tabs" => Ok(ResourceRead::text(uri, "application/json", "[]", CacheHint::private(0))),
            _ => Err(ResourceError::NotFound),
        }
    }
}

pub struct FakePrompts;

impl PromptProvider for FakePrompts {
    fn prompts(&self, _caller: &Caller) -> Vec<Value> {
        vec![json!({ "name": "browse_task", "arguments": [{ "name": "goal", "required": true }] })]
    }

    fn get(&self, name: &str, arguments: Value, _context: &CallContext) -> Result<Value, CallError> {
        if name != "browse_task" {
            return Err(CallError::NotFound);
        }
        let goal = arguments.get("goal").and_then(Value::as_str).unwrap_or("");
        Ok(json!({ "messages": [{ "role": "user", "content": { "type": "text", "text": format!("Goal: {goal}") } }] }))
    }
}

pub struct FakeVendor;

impl VendorHandler for FakeVendor {
    fn prefix(&self) -> &str {
        "orbweave/"
    }

    fn handle(&self, method: &str, params: Value, _context: &CallContext) -> Result<Value, CallError> {
        match method {
            "orbweave/hello" => Ok(json!({ "version": "0.1.0", "ipc_protocol": 1, "client": params.get("client").cloned() })),
            _ => Err(CallError::NotFound),
        }
    }
}

pub fn server(with_prompts: bool) -> (Arc<Server>, Arc<Observed>) {
    let observed = Arc::new(Observed::default());
    let info = ServerInfo::new("orbweave", "0.1.0").with_instructions("Use tab handles.");
    let mut server = Server::new(info, FakeTools { observed: Arc::clone(&observed) }).with_resources(FakeResources).with_vendor(FakeVendor);
    if with_prompts {
        server = server.with_prompts(FakePrompts);
    }
    (Arc::new(server), observed)
}

pub fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "test-client", "version": "1.0.0" }
    })
}

pub fn modern(params: Value) -> Value {
    let mut params = params;
    params["_meta"] = modern_meta();
    params
}

pub fn wait_for(flag: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !flag.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "flag was never set");
        thread::sleep(Duration::from_millis(5));
    }
}

pub fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition() {
        assert!(Instant::now() < deadline, "condition was never met");
        thread::sleep(Duration::from_millis(5));
    }
}
