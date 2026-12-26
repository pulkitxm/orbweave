use std::sync::Arc;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, ValidationError};
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::command::{Caller, Ctx, Responder};
use crate::commands::surfaces::{audit, policy};
use crate::error::Failure;

pub fn dispatch(app: &mut App, browser: &mut Browser, caller: Caller, id: &str, args: Value, responder: Responder) {
    let responder = crate::bench::command(id, responder);
    let catalogue = Arc::clone(&browser.catalogue);
    let Some(spec) = catalogue.registry.get(id) else {
        responder.send(Err(Failure::Usage(format!("unknown command {id}"))));
        return;
    };
    let Some(handler) = catalogue.handlers.get(spec.id).copied() else {
        responder.send(Err(Failure::Internal(format!("{id} has no handler"))));
        return;
    };
    if !reachable(spec, &caller) {
        responder.send(Err(Failure::Usage(format!("unknown command {id}"))));
        return;
    }
    let args = if args.is_null() { json!({}) } else { args };
    let args = match spec.validate_args(args) {
        Ok(args) => args,
        Err(error) => {
            responder.send(Err(Failure::Usage(describe(spec, &error))));
            return;
        }
    };
    if let Err(error) = policy::check(browser, spec, &args, &caller) {
        audit::record(browser, &caller, spec, &args, Some(&error));
        responder.fail(error);
        return;
    }
    audit::record(browser, &caller, spec, &args, None);
    let responder = crate::commands::env::trace::observe(browser, &caller, spec, &args, responder);
    let responder = crate::commands::page::secrecy::hiding(&caller, responder);
    let mut ctx = Ctx { app, browser, caller: &caller };
    handler(&mut ctx, args, responder);
}

fn reachable(spec: &CommandSpec, caller: &Caller) -> bool {
    match caller {
        Caller::Agent(_) => spec.surfaces.mcp || spec.surfaces.cli || spec.surfaces.http,
        Caller::Human(_) => true,
    }
}

fn describe(spec: &CommandSpec, error: &ValidationError) -> String {
    let path = error.segments().join(".");
    let subject = if path.is_empty() { "the arguments" } else { path.as_str() };
    format!("invalid arguments for {}: {subject} {}", spec.id, error.message)
}
