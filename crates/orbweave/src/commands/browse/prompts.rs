use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use orbweave_platform::{App, DialogKind, Pick, WebViewId};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::site_ask::{Asker, Reply};
use super::util::{flag, spec, text};
use crate::browser::Browser;
use crate::browser::windows::WindowKind;
use crate::command::{Command, Ctx, Responder};
use crate::commands::page::vault_prompt::{self, Logins};
use crate::commands::page::vault_store::Login;
use crate::error::CommandError;

const SHOW_SAVING: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy)]
pub struct Question {
    pub asker: Asker,
    pub keeps: bool,
}

pub enum Answer {
    Permission(Question, Reply),
    Dialog(Box<dyn FnOnce(Option<String>)>),
    Login(Login),
}

pub struct Prompt {
    pub id: String,
    pub tab: String,
    pub kind: String,
    pub origin: String,
    pub message: String,
    pub default: Option<String>,
    pub answer: Answer,
}

#[derive(Default)]
pub struct Prompts {
    saving: HashMap<String, bool>,
    pub open: Vec<Prompt>,
    pub logins: Logins,
    next: u64,
}

impl Prompts {
    fn next_id(&mut self) -> String {
        self.next += 1;
        format!("p{}", self.next)
    }
}

pub fn dialog_kind(kind: DialogKind) -> &'static str {
    match kind {
        DialogKind::Alert => "alert",
        DialogKind::Confirm => "confirm",
        DialogKind::Prompt => "prompt",
        DialogKind::BeforeUnload => "beforeunload",
    }
}

pub fn permission_label(kind: &str) -> String {
    match kind {
        "geolocation" => "location".to_owned(),
        "device_info" => "device information".to_owned(),
        "other" => "device".to_owned(),
        other => other.replace(['_', '-'], " "),
    }
}

pub fn origin_of(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            format!("{scheme}://{}", authority.rsplit('@').next().unwrap_or_default())
        }
        None => url.to_owned(),
    }
}

pub fn json(prompts: &Prompts) -> Vec<Value> {
    prompts
        .open
        .iter()
        .map(|prompt| {
            let username = match &prompt.answer {
                Answer::Login(login) => Some(login.username.as_str()),
                _ => None,
            };
            let question = match &prompt.answer {
                Answer::Permission(question, _) => Some(*question),
                _ => None,
            };
            json!({
                "asker": question.map(|question| question.asker.as_str()),
                "keeps": question.is_some_and(|question| question.keeps),
                "id": prompt.id,
                "tab": prompt.tab,
                "kind": prompt.kind,
                "origin": prompt.origin,
                "message": prompt.message,
                "default": prompt.default,
                "username": username,
                "saving": prompts.saving.get(&prompt.id).copied().unwrap_or(false),
                "label": if prompt.kind == "permission" { permission_label(&prompt.message) } else { String::new() },
            })
        })
        .collect()
}

fn tab_of(browser: &Browser, webview: WebViewId) -> Option<String> {
    browser.tabs.tab_of(webview).map(str::to_owned)
}

fn push(browser: &mut Browser, prompt: Prompt) {
    browser.events.emit("prompt_opened", json!({ "prompt": prompt.id, "tab": prompt.tab, "kind": prompt.kind }));
    browser.browse.prompts.open.push(prompt);
    browser.windows.mark_dirty();
}

pub fn ask_for_site(browser: &mut Browser, tab: &str, origin: String, kind: String, question: Question, reply: Reply) {
    let id = browser.browse.prompts.next_id();
    push(
        browser,
        Prompt {
            id,
            tab: tab.to_owned(),
            kind: "permission".into(),
            origin,
            message: kind,
            default: None,
            answer: Answer::Permission(question, reply),
        },
    );
}

fn is_beside(browser: &Browser, tab: &str) -> bool {
    browser
        .windows
        .showing(tab)
        .is_some_and(|window| window.kind != WindowKind::Main || window.active_tab.as_deref() != Some(tab) || window.peek.is_some())
}

pub fn dialog(
    browser: &mut Browser,
    app: &mut App,
    webview: WebViewId,
    kind: DialogKind,
    message: &str,
    default: Option<String>,
    reply: Box<dyn FnOnce(Option<String>)>,
) {
    let Some(tab) = tab_of(browser, webview) else {
        return reply(None);
    };
    if is_beside(browser, &tab) && app.show_dialog_in_page(webview) {
        return;
    }
    let origin = origin_of(&browser.tab_url(&tab));
    let id = browser.browse.prompts.next_id();
    push(
        browser,
        Prompt {
            id,
            tab: tab.clone(),
            kind: dialog_kind(kind).into(),
            origin,
            message: message.to_owned(),
            default,
            answer: Answer::Dialog(reply),
        },
    );
    crate::commands::page::on_user_dialog(browser, app, &tab);
}

pub fn offer_login(browser: &mut Browser, tab: &str, kind: &str, login: Login, closes_after: Duration) {
    let prompts = &mut browser.browse.prompts;
    prompts
        .open
        .retain(|prompt| prompt.tab != tab || !matches!(prompt.answer, Answer::Login(_)) || prompts.saving.contains_key(&prompt.id));
    let id = browser.browse.prompts.next_id();
    push(
        browser,
        Prompt {
            id: id.clone(),
            tab: tab.to_owned(),
            kind: kind.to_owned(),
            origin: login.origin.clone(),
            message: String::new(),
            default: None,
            answer: Answer::Login(login),
        },
    );
    expire_login(browser, id, closes_after);
}

fn expire_login(browser: &mut Browser, id: String, after: Duration) {
    browser.timers.after(
        after,
        Box::new(move |browser, _app| {
            let prompts = &mut browser.browse.prompts;
            if prompts.saving.contains_key(&id) {
                return expire_login(browser, id, after);
            }
            prompts.open.retain(|prompt| prompt.id != id);
            browser.windows.mark_dirty();
        }),
    );
}

fn save_login(browser: &mut Browser, id: String, login: Login, responder: Responder) {
    let prompts = &mut browser.browse.prompts;
    prompts.saving.insert(id.clone(), false);
    prompts.open.iter_mut().filter(|prompt| prompt.id == id).for_each(|prompt| prompt.message.clear());
    let shown = id.clone();
    browser.timers.after(
        SHOW_SAVING,
        Box::new(move |browser, _app| {
            if let Some(saving) = browser.browse.prompts.saving.get_mut(&shown) {
                *saving = true;
                browser.windows.mark_dirty();
            }
        }),
    );
    vault_prompt::save(browser, login, move |browser, app, saved| {
        let prompts = &mut browser.browse.prompts;
        prompts.saving.remove(&id);
        let position = prompts.open.iter().position(|prompt| prompt.id == id);
        browser.windows.mark_dirty();
        match (saved, position) {
            (Ok(()), position) => {
                let kind =
                    position.map_or_else(|| "save_password".to_owned(), |position| browser.browse.prompts.open.remove(position).kind);
                answered(browser, id, &kind, true, responder);
            }
            (Err(error), position) => {
                let reason = capitalized(&error.message);
                match position {
                    Some(position) => browser.browse.prompts.open[position].message = reason,
                    None => super::window::toast(browser, app, &reason),
                }
                responder.fail(error);
            }
        }
    });
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn answered(browser: &mut Browser, id: String, kind: &str, allow: bool, responder: Responder) {
    browser.events.emit("prompt_answered", json!({ "prompt": id, "allow": allow }));
    browser.windows.mark_dirty();
    responder.ok(json!({ "prompt": id, "kind": kind, "allow": allow }));
}

pub fn file_chooser(browser: &mut Browser, app: &mut App, webview: WebViewId, multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
    let window = tab_of(browser, webview).and_then(|tab| browser.windows.showing(&tab).map(|window| window.id));
    let pick = Pick::Files { multiple, types: Vec::new() };
    app.pick(
        window,
        pick,
        Box::new(move |_app, paths| {
            reply(paths.unwrap_or_else(|error| {
                eprintln!("orbweave: no file was chosen: {error}");
                Vec::new()
            }))
        }),
    );
}

pub fn forget_tab(browser: &mut Browser, tab: &str) {
    browser.browse.prompts.logins.forget_tab(tab);
    withdraw(browser, |prompt| prompt.tab == tab);
}

pub fn forget_page(browser: &mut Browser, tab: &str) {
    withdraw(browser, |prompt| prompt.tab == tab && matches!(prompt.answer, Answer::Permission(..)));
}

fn withdraw(browser: &mut Browser, gone: impl Fn(&Prompt) -> bool) {
    let (gone, kept): (Vec<Prompt>, Vec<Prompt>) = std::mem::take(&mut browser.browse.prompts.open).into_iter().partition(gone);
    browser.browse.prompts.open = kept;
    if !gone.is_empty() {
        browser.windows.mark_dirty();
    }
    for prompt in gone {
        settle(prompt, false, None);
    }
}

fn settle(prompt: Prompt, allow: bool, text: Option<String>) {
    match prompt.answer {
        Answer::Permission(_, reply) => reply(allow),
        Answer::Dialog(reply) => {
            let answer = match prompt.kind.as_str() {
                "prompt" if allow => Some(text.or(prompt.default).unwrap_or_default()),
                "alert" => Some(String::new()),
                _ if allow => Some(String::new()),
                _ => None,
            };
            reply(answer);
        }
        Answer::Login(_) => {}
    }
}

pub fn commands() -> Vec<Command> {
    vec![respond()]
}

fn respond() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["prompt"],
        params: vec![
            Field::optional("prompt", "Prompt id such as p3; defaults to the oldest open prompt", Shape::string()),
            Field::required(
                "allow",
                "Allow the permission, accept the dialog or save the password; false blocks, cancels or skips",
                Shape::Bool,
            ),
            Field::optional("text", "Answer for a prompt() dialog", Shape::string()),
            Field::optional(
                "remember",
                "Keep a permission answer for this exact site in this Space, so it is not asked again; has no effect in a private Space, on a site without https or for a page inside another page. With allow false on a password offer, never offer for this site",
                Shape::Bool,
            ),
        ],
        output: Shape::object(vec![
            Field::required("prompt", "Prompt id that was answered", Shape::string()),
            Field::required("kind", "permission, alert, confirm, prompt, beforeunload, save_password or update_password", Shape::string()),
            Field::required("allow", "The answer", Shape::Bool),
        ]),
        examples: &[
            ex!("Allow the camera once", r#"{"prompt":"p3","allow":true}"#, "permission respond p3 --allow"),
            ex!("Allow every time", r#"{"prompt":"p3","allow":true,"remember":true}"#, "permission respond p3 --allow --remember"),
            ex!("Block and remember", r#"{"allow":false,"remember":true}"#, "permission respond --no-allow --remember"),
            ex!("Answer a prompt dialog", r#"{"prompt":"p4","allow":true,"text":"Ada"}"#, "permission respond p4 --allow --text Ada"),
        ],
        ..spec(
            "permission.respond",
            &["permission", "respond"],
            "window",
            "Answer prompt",
            "Answer a site's permission request or JavaScript dialog",
            "Use when the user allows or blocks a camera, microphone or location request, or answers a dialog",
            Permission::Admin,
        )
    };
    Command::new(spec, run_respond).with_text(|value| {
        let verdict = if value.get("allow").and_then(Value::as_bool) == Some(true) { "allowed" } else { "blocked" };
        format!("{} {verdict}", value.get("prompt").and_then(Value::as_str).unwrap_or_default())
    })
}

fn run_respond(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let prompts = &mut ctx.browser.browse.prompts;
    let position = match text(&args, "prompt") {
        Some(id) => prompts.open.iter().position(|prompt| prompt.id == id && !prompts.saving.contains_key(id)),
        None => prompts.open.iter().position(|prompt| !prompts.saving.contains_key(&prompt.id)),
    };
    let Some(position) = position else {
        return responder.fail(CommandError::not_found("no prompt is waiting").with_hint("tabs_list"));
    };
    let allow = flag(&args, "allow").unwrap_or(false);
    let remember = flag(&args, "remember") == Some(true);
    if let (Answer::Login(login), true) = (&prompts.open[position].answer, allow) {
        let (id, login) = (prompts.open[position].id.clone(), login.clone());
        return save_login(ctx.browser, id, login, responder);
    }
    let prompt = prompts.open.remove(position);
    if let (Answer::Login(login), true) = (&prompt.answer, remember) {
        vault_prompt::never_save(ctx.browser, ctx.app, &login.origin);
    }
    let (id, kind) = (prompt.id.clone(), prompt.kind.clone());
    if remember && matches!(&prompt.answer, Answer::Permission(question, _) if question.keeps) {
        let space = super::util::space_of(ctx.browser, &prompt.tab).unwrap_or_default();
        if let Some(record) = ctx.browser.state.space_mut(&space) {
            record.remember_permission(&prompt.origin, &prompt.message, allow);
            ctx.browser.changed();
        }
    }
    settle(prompt, allow, text(&args, "text").map(str::to_owned));
    answered(ctx.browser, id, &kind, allow, responder);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    fn dialog_prompt(kind: &str, default: Option<&str>, seen: Rc<RefCell<Option<Option<String>>>>) -> Prompt {
        Prompt {
            id: "p1".into(),
            tab: "t1".into(),
            kind: kind.into(),
            origin: "https://a.test".into(),
            message: "hi".into(),
            default: default.map(str::to_owned),
            answer: Answer::Dialog(Box::new(move |answer| *seen.borrow_mut() = Some(answer))),
        }
    }

    #[test]
    fn dialogs_get_the_answer_their_kind_expects() {
        let seen = Rc::new(RefCell::new(None));
        settle(dialog_prompt("confirm", None, seen.clone()), false, None);
        assert_eq!(*seen.borrow(), Some(None));
        settle(dialog_prompt("confirm", None, seen.clone()), true, None);
        assert_eq!(*seen.borrow(), Some(Some(String::new())));
        settle(dialog_prompt("prompt", Some("x"), seen.clone()), true, None);
        assert_eq!(*seen.borrow(), Some(Some("x".into())));
        settle(dialog_prompt("prompt", Some("x"), seen.clone()), true, Some("Ada".into()));
        assert_eq!(*seen.borrow(), Some(Some("Ada".into())));
        settle(dialog_prompt("alert", None, seen.clone()), false, None);
        assert_eq!(*seen.borrow(), Some(Some(String::new())));
    }

    #[test]
    fn open_prompts_are_listed_for_the_chrome() {
        let seen = Rc::new(RefCell::new(None));
        let mut prompts = Prompts::default();
        prompts.open.push(dialog_prompt("confirm", None, seen));
        prompts.open.push(Prompt {
            id: "p2".into(),
            tab: "t1".into(),
            kind: "permission".into(),
            origin: "https://a.test".into(),
            message: "camera".into(),
            default: None,
            answer: Answer::Permission(Question { asker: Asker::PageOrFrame, keeps: false }, Box::new(|_| {})),
        });
        let listed = json(&prompts);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0]["kind"], "confirm");
        assert_eq!(listed[0]["label"], "");
        assert_eq!(listed[1]["kind"], "permission");
        assert_eq!(listed[1]["label"], "camera");
        assert_eq!((&listed[1]["asker"], &listed[1]["keeps"]), (&json!("page_or_frame"), &json!(false)));
        assert_eq!(listed[0]["asker"], Value::Null);
    }

    #[test]
    fn a_password_offer_names_the_login_but_never_the_password() {
        let mut prompts = Prompts::default();
        let login = Login { origin: "https://a.test".into(), username: "ada".into(), password: "pw-secret".into(), totp: None };
        prompts.open.push(Prompt {
            id: "p1".into(),
            tab: "t1".into(),
            kind: "save_password".into(),
            origin: login.origin.clone(),
            message: String::new(),
            default: None,
            answer: Answer::Login(login),
        });
        let listed = json(&prompts);
        assert_eq!((&listed[0]["origin"], &listed[0]["username"]), (&json!("https://a.test"), &json!("ada")));
        assert!(!listed[0].to_string().contains("pw-secret"));
    }

    #[test]
    fn labels_and_origins() {
        assert_eq!(permission_label("camera"), "camera");
        assert_eq!(permission_label("camera_and_microphone"), "camera and microphone");
        assert_eq!(permission_label("geolocation"), "location");
        assert_eq!(origin_of("https://a.test:8443/x?y"), "https://a.test:8443");
        assert_eq!(origin_of("https://b.test@a.test/x"), "https://a.test");
    }
}
