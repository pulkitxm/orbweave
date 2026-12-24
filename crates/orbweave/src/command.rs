use orbweave_platform::{App, WindowId};
use orbweave_registry::CommandSpec;
use serde_json::Value;

use crate::browser::Browser;
use crate::error::{CommandError, Failure, Outcome};

pub type Handler = fn(&mut Ctx<'_>, Value, Responder);

pub type TextFormat = fn(&Value) -> String;

pub struct Command {
    pub spec: CommandSpec,
    pub handler: Handler,
    pub text: Option<TextFormat>,
}

impl Command {
    pub fn new(spec: CommandSpec, handler: Handler) -> Self {
        Self { spec, handler, text: None }
    }

    pub fn with_text(mut self, text: TextFormat) -> Self {
        self.text = Some(text);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Chrome(WindowId),
    Menu,
    Shortcut,
    Terminal,
    Handoff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub client: String,
    pub connection: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    Human(Surface),
    Agent(Agent),
}

impl Caller {
    pub fn is_agent(&self) -> bool {
        matches!(self, Caller::Agent(_))
    }

    pub fn agent_id(&self) -> Option<&str> {
        match self {
            Caller::Agent(agent) => Some(&agent.id),
            Caller::Human(_) => None,
        }
    }
}

pub struct Ctx<'a> {
    pub app: &'a mut App,
    pub browser: &'a mut Browser,
    pub caller: &'a Caller,
}

pub struct Responder {
    send: Option<Box<dyn FnOnce(Outcome)>>,
}

impl Responder {
    pub fn new(send: impl FnOnce(Outcome) + 'static) -> Self {
        Self { send: Some(Box::new(send)) }
    }

    pub fn discard() -> Self {
        Self::new(drop)
    }

    pub fn send(mut self, outcome: Outcome) {
        if let Some(send) = self.send.take() {
            send(outcome);
        }
    }

    pub fn ok(self, value: Value) {
        self.send(Ok(value));
    }

    pub fn fail(self, error: CommandError) {
        self.send(Err(Failure::Command(error)));
    }

    pub fn result(self, result: Result<Value, CommandError>) {
        self.send(result.map_err(Failure::Command));
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        if let Some(send) = self.send.take() {
            send(Err(Failure::Internal("the handler finished without a reply".into())));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;

    fn recording() -> (Responder, Rc<RefCell<Vec<Outcome>>>) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        (Responder::new(move |outcome| sink.borrow_mut().push(outcome)), seen)
    }

    #[test]
    fn a_responder_delivers_exactly_once() {
        let (responder, seen) = recording();
        responder.ok(json!({ "tab": "t1" }));
        assert_eq!(seen.borrow().as_slice(), &[Ok(json!({ "tab": "t1" }))]);
    }

    #[test]
    fn a_dropped_responder_reports_an_internal_failure() {
        let (responder, seen) = recording();
        drop(responder);
        assert!(matches!(seen.borrow()[0], Err(Failure::Internal(_))));
    }

    #[test]
    fn callers_know_their_agent() {
        let agent = Caller::Agent(Agent { id: "claude-code#1".into(), client: "claude-code".into(), connection: 3 });
        assert!(agent.is_agent());
        assert_eq!(agent.agent_id(), Some("claude-code#1"));
        assert_eq!(Caller::Human(Surface::Menu).agent_id(), None);
    }
}
