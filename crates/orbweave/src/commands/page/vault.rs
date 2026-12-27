use std::time::{Duration, Instant};

use orbweave_core::{VaultEntry, origin_allows, origin_host, origin_matches};
use orbweave_platform::App;
use orbweave_platform::slices::page::{AuthAnswer, AuthChallenge};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{
    ACT, ACTION_TIMEOUT, Access, Live, Then, action_params, action_params_within, display_ref, envelope_shape, read_params, spec, text,
    timeout, with_live,
};
use super::envelope::{Action, envelope_text, finish};
use super::reading::engine_read;
use super::totp::Totp;
use super::vault_store::stored_secret;
use super::{engine, secrecy, vault_queue};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Failure};

pub const FIELDS: &[&str] = &["username", "password", "totp", "card_number", "card_cvc", "card_expiry", "custom"];
pub const TOTP_MODES: &[&str] = &["auto", "skip"];
const POLL: Duration = Duration::from_millis(400);

pub fn commands() -> Vec<Command> {
    vec![vault_list(), auth_login(), vault_fill(), vault_request(), auth_status(), http_auth(), passkey_agent()]
}

pub fn vault_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
) -> CommandSpec {
    spec(id, cli, "page-vault", title, summary, when)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub credential: String,
    pub field: String,
}

pub fn parse_reference(raw: &str) -> Option<Reference> {
    let rest = raw.strip_prefix("vault:")?;
    let (credential, field) = rest.rsplit_once('/')?;
    if credential.is_empty() || !FIELDS.contains(&field) {
        return None;
    }
    Some(Reference { credential: credential.to_owned(), field: field.to_owned() })
}

pub fn find_entry<'a>(entries: &'a [VaultEntry], key: &str) -> Option<&'a VaultEntry> {
    entries
        .iter()
        .find(|entry| entry.id == key)
        .or_else(|| entries.iter().filter(|entry| origin_matches(&entry.origin, key)).max_by_key(|entry| entry.last_used_ms.unwrap_or(0)))
}

pub fn pick_entry<'a>(entries: &'a [VaultEntry], wanted: Option<&str>, host: &str) -> Result<&'a VaultEntry, CommandError> {
    if let Some(wanted) = wanted {
        return find_entry(entries, wanted)
            .ok_or_else(|| CommandError::not_found(format!("no vault entry {wanted}")).with_hint("vault_list"));
    }
    entries.iter().filter(|entry| origin_allows(&entry.origin, host)).max_by_key(|entry| entry.last_used_ms.unwrap_or(0)).ok_or_else(|| {
        CommandError::new(ErrorCode::NeedsHuman, format!("there is no saved credential for {host}"))
            .with_hint(format!("vault_request {host}"))
    })
}

pub fn secret_value(entry: &VaultEntry, field: &str) -> Result<String, CommandError> {
    if field == "username" {
        return Ok(entry.username.clone());
    }
    let missing = || {
        CommandError::new(ErrorCode::NeedsHuman, format!("{} has no {field}", entry.id))
            .with_hint(format!("vault_request {}", origin_host(&entry.origin)))
    };
    if field == "totp" {
        let stored = stored_secret(&entry.id, "totp")?.ok_or_else(missing)?;
        let totp = Totp::parse(&stored)
            .ok_or_else(|| CommandError::new(ErrorCode::NeedsHuman, format!("the TOTP secret of {} is not valid", entry.id)))?;
        return Ok(totp.now());
    }
    stored_secret(&entry.id, field)?.ok_or_else(missing)
}

pub fn remember_secret(browser: &mut Browser, tab: &str, value: &str, label: String) {
    if value.chars().count() < 4 {
        return;
    }
    let state = browser.page.tab(tab);
    state.holds_secret = true;
    let secrets = &mut state.secrets;
    for spelling in secrecy::spellings(value) {
        secrecy::keep(&spelling, &label);
        if !secrets.iter().any(|(known, _)| *known == spelling) {
            secrets.push((spelling, label.clone()));
        }
    }
    secrets.sort_by_key(|(known, _)| std::cmp::Reverse(known.len()));
}

pub fn touch(browser: &mut Browser, id: &str) {
    if let Some(entry) = browser.settings.page.vault.iter_mut().find(|entry| entry.id == id) {
        entry.last_used_ms = Some(orbweave_sys::now_ms());
        browser.changed();
    }
}

pub fn still_saved(browser: &Browser, entry: &VaultEntry) -> Result<(), CommandError> {
    let saved = browser.settings.page.credential(&entry.id).is_some_and(|now| now.origin == entry.origin);
    if saved && !browser.page.vault_queue.leaving(&entry.id) {
        return Ok(());
    }
    Err(CommandError::not_found(format!("no vault entry {}", entry.id)).with_hint("vault_list"))
}

fn read_secret(browser: &mut Browser, live: &Live, entry: &VaultEntry, field: &str, done: Then<String>) {
    let (from, wanted, field) = (entry.clone(), entry.clone(), field.to_owned());
    vault_queue::read_for_page(browser, live, move || secret_value(&from, &field), move |browser| still_saved(browser, &wanted), done);
}

pub fn origins_allowed(entry: &VaultEntry, top: &str, frame: Option<&str>) -> Result<(), CommandError> {
    if !origin_allows(&entry.origin, top) {
        return Err(CommandError::denied(format!("{} belongs to {}, not {}", entry.id, entry.origin, top)).with_hint("vault_list --origin"));
    }
    if let Some(frame) = frame
        && frame != top
        && !origin_allows(&entry.origin, frame)
    {
        return Err(
            CommandError::denied(format!("the field sits in a frame from {}", origin_host(frame))).with_hint("ask the user to sign in")
        );
    }
    Ok(())
}

pub fn fill_secret(browser: &mut Browser, app: &mut App, live: &Live, target: &str, reference: &str, done: Then<Value>) {
    let Some(reference) = parse_reference(reference) else {
        return done(browser, app, Err(Failure::Usage(format!("{reference} is not a vault reference such as vault:acme/password"))));
    };
    let Some(entry) = find_entry(&browser.settings.page.vault, &reference.credential).cloned() else {
        return done(
            browser,
            app,
            Err(Failure::Command(CommandError::not_found(format!("no vault entry {}", reference.credential)).with_hint("vault_list"))),
        );
    };
    fill_field(browser, app, live, target, entry, reference.field, done);
}

fn fill_field(browser: &mut Browser, app: &mut App, live: &Live, target: &str, entry: VaultEntry, field: String, done: Then<Value>) {
    let live = live.clone();
    let target = target.to_owned();
    engine::call(
        browser,
        app,
        &live.tab.clone(),
        "origin",
        json!({ "target": target }),
        Box::new(move |browser, app, origin| {
            let origin = match origin {
                Ok(origin) => origin,
                Err(failure) => return done(browser, app, Err(failure)),
            };
            let top = origin.get("top").and_then(Value::as_str).unwrap_or_default().to_owned();
            let frame = origin.get("origin").and_then(Value::as_str).map(str::to_owned);
            if let Err(error) = origins_allowed(&entry, &top, frame.as_deref()) {
                return done(browser, app, Err(Failure::Command(error)));
            }
            let expect = json!({ "top": top, "origin": frame });
            let tab = live.tab.clone();
            read_secret(
                browser,
                &live,
                &entry.clone(),
                &field.clone(),
                Box::new(move |browser, app, value| match value {
                    Ok(value) => {
                        put_field(browser, app, &tab, json!({ "target": target, "value": value, "expect": expect }), entry, field, done)
                    }
                    Err(failure) => done(browser, app, Err(failure)),
                }),
            );
        }),
    );
}

fn put_field(browser: &mut Browser, app: &mut App, tab: &str, mut args: Value, entry: VaultEntry, field: String, done: Then<Value>) {
    let private = field != "username";
    if private {
        if let Err(error) = secrecy::hold_secret(browser, tab) {
            return done(browser, app, Err(Failure::Command(error)));
        }
        let value = args["value"].as_str().unwrap_or_default().to_owned();
        remember_secret(browser, tab, &value, format!("[vault:{}/{field}]", entry.id));
    }
    args["timeout_ms"] = json!(ACTION_TIMEOUT);
    args["private"] = json!(private);
    engine::call(
        browser,
        app,
        tab,
        "fill",
        args,
        Box::new(move |browser, app, result| {
            let result = result.map(|value| {
                touch(browser, &entry.id);
                json!({ "ref": value.get("ref").and_then(Value::as_str).map(display_ref), "credential": entry.id, "field": field, "filled": true })
            });
            done(browser, app, result);
        }),
    );
}

pub fn fill_reference(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let target = text(&args, "target").unwrap_or_default().to_owned();
    let reference = text(&args, "value").unwrap_or_default().to_owned();
    if let Err(error) = super::common::escalate(ctx, "vault.fill", Permission::Sensitive, &args) {
        return responder.fail(error);
    }
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), "fill", target.clone(), &args) {
            Ok(action) => action,
            Err(failure) => return responder.send(Err(failure)),
        };
        fill_secret(
            browser,
            app,
            &live,
            &target,
            &reference,
            Box::new(move |browser, app, result| finish(browser, app, action, result, responder)),
        );
    });
}

fn entry_value(entry: &VaultEntry, passkey: bool) -> Value {
    json!({ "id": entry.id, "origin": entry.origin, "username": entry.username, "totp": entry.totp, "passkey": passkey, "lastUsedMs": entry.last_used_ms })
}

pub fn vault_list() -> Command {
    let spec = CommandSpec {
        positionals: &[],
        params: vec![Field::optional("origin", "Only entries for this site", Shape::string())],
        output: Shape::object(vec![Field::required("entries", "Entries without secrets", Shape::array(Shape::Any))]),
        examples: &[Example { summary: "Entries for one site", args: r#"{"origin":"github.com"}"#, cli: "vault list --origin github.com" }],
        ..vault_spec(
            "vault.list",
            &["vault", "list"],
            "List vault",
            "List saved credentials and agent passkeys: id, origin, username, TOTP and last use, never secrets",
            "Use to pick a credential id for auth_login or vault_fill",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let origin = text(&args, "origin");
        let settings = &ctx.browser.settings.page;
        let passkeys = super::passkeys::listed(settings);
        let logins = settings.vault.iter().map(|entry| (entry, false));
        let entries: Vec<Value> = logins
            .chain(passkeys.iter().map(|entry| (entry, true)))
            .filter(|(entry, _)| origin.is_none_or(|origin| origin_matches(&entry.origin, origin)))
            .map(|(entry, passkey)| entry_value(entry, passkey))
            .collect();
        responder.ok(json!({ "entries": entries }));
    })
    .with_text(|value| {
        let lines: Vec<String> = value
            .get("entries")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|entry| {
                        let get = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
                        let mark = |key: &str| {
                            if entry.get(key).and_then(Value::as_bool) == Some(true) { format!(" {key}") } else { String::new() }
                        };
                        let marks = mark("totp") + &mark("passkey");
                        format!("{} {} {}{marks}", get("id"), origin_host(&get("origin")), get("username"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if lines.is_empty() { "no saved credentials".into() } else { lines.join("\n") }
    })
}

pub fn vault_fill() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![
            Field::required("target", "Field to fill", Shape::string()),
            Field::required("credential", "Vault entry id or site", Shape::string()),
            Field::optional("field", "Which part of the entry to fill", Shape::one_of(FIELDS)).with_default(json!("password")),
        ]),
        output: envelope_shape(Vec::new()),
        permission: Permission::Sensitive,
        effects: ACT,
        examples: &[Example {
            summary: "Fill a password",
            args: r#"{"target":"label:Password","credential":"acme"}"#,
            cli: "vault fill label:Password --credential acme",
        }],
        ..vault_spec(
            "vault.fill",
            &["vault", "fill"],
            "Vault fill",
            "Fill one field from the vault; the value never comes back",
            "Use for a single secret field when auth_login does not fit the flow",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let target = text(&args, "target").unwrap_or_default().to_owned();
        let credential = text(&args, "credential").unwrap_or_default().to_owned();
        let field = text(&args, "field").unwrap_or("password").to_owned();
        with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
            let action = match Action::new(browser, live.clone(), "vault_fill", target.clone(), &args) {
                Ok(action) => action,
                Err(failure) => return responder.send(Err(failure)),
            };
            let Some(entry) = find_entry(&browser.settings.page.vault, &credential).cloned() else {
                return responder.fail(CommandError::not_found(format!("no vault entry {credential}")).with_hint("vault_list"));
            };
            fill_field(
                browser,
                app,
                &live,
                &target,
                entry,
                field,
                Box::new(move |browser, app, result| finish(browser, app, action, result, responder)),
            );
        });
    })
    .with_text(envelope_text)
}

pub fn vault_request() -> Command {
    let spec = CommandSpec {
        positionals: &["origin"],
        params: vec![
            Field::required("origin", "Site that needs a credential", Shape::string()),
            Field::optional("reason", "Why the agent needs it, shown to the user", Shape::string()),
        ],
        output: Shape::object(vec![
            Field::required("id", "Entry id", Shape::string()),
            Field::required("status", "existing or added", Shape::string()),
        ]),
        permission: Permission::Sensitive,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Ask for a credential",
            args: r#"{"origin":"example.com","reason":"export invoices"}"#,
            cli: "vault request example.com --reason \"export invoices\"",
        }],
        ..vault_spec(
            "vault.request",
            &["vault", "request"],
            "Request credential",
            "Ask the user to add or pick a credential for a site",
            "Use when auth_login reports needs_human because no credential exists",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let origin = text(&args, "origin").unwrap_or_default().to_owned();
        if let Some(entry) = find_entry(&ctx.browser.settings.page.vault, &origin) {
            return responder.ok(json!({ "id": entry.id, "status": "existing" }));
        }
        ctx.browser.page.vault_requests += 1;
        let request = format!("v{}", ctx.browser.page.vault_requests);
        let agent = match ctx.caller {
            crate::command::Caller::Agent(agent) => agent.id.clone(),
            crate::command::Caller::Human(_) => "human".into(),
        };
        ctx.browser
            .events
            .emit("vault.requested", json!({ "request": request, "origin": origin, "reason": text(&args, "reason"), "agent": agent }));
        responder.fail(
            CommandError::new(ErrorCode::NeedsHuman, format!("asked the user to add a credential for {}", origin_host(&origin)))
                .with_hint(format!("wait for the user, then vault_list --origin {}", origin_host(&origin))),
        );
    })
    .with_text(|value| {
        format!(
            "{} {}",
            value.get("status").and_then(Value::as_str).unwrap_or_default(),
            value.get("id").and_then(Value::as_str).unwrap_or_default()
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Captcha,
    SignedIn,
    Otp,
    Password,
    Username,
    Unknown,
}

pub fn classify(probe: &Value) -> Seen {
    let has = |key: &str| probe.get(key).is_some_and(|value| !value.is_null());
    if probe.get("captcha").and_then(Value::as_bool) == Some(true) {
        return Seen::Captcha;
    }
    if probe.get("otp").and_then(Value::as_array).is_some_and(|otp| !otp.is_empty()) {
        return Seen::Otp;
    }
    if has("password") {
        return Seen::Password;
    }
    if has("username") {
        return Seen::Username;
    }
    if probe.get("signed_in").and_then(Value::as_bool) == Some(true) {
        return Seen::SignedIn;
    }
    Seen::Unknown
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Complaint {
    page: String,
    message: String,
}

fn complaint(probe: &Value) -> Option<Complaint> {
    let message = probe.get("error").and_then(Value::as_str)?.to_owned();
    Some(Complaint { page: probe.get("document").and_then(Value::as_str).unwrap_or_default().to_owned(), message })
}

fn fresh(earlier: &mut Option<Complaint>, shown: Option<&Complaint>) -> bool {
    if earlier.as_ref() != shown {
        *earlier = None;
    }
    shown.is_some() && earlier.is_none()
}

const LOGIN_TIMEOUT: u64 = 30_000;

struct Login {
    action: Action,
    responder: Responder,
    live: Live,
    wanted: Option<String>,
    entry: Option<VaultEntry>,
    submit: bool,
    totp: bool,
    deadline: Instant,
    sent_username: bool,
    sent_password: bool,
    sent_otp: bool,
    earlier: Option<Complaint>,
    start_url: String,
}

pub fn auth_login() -> Command {
    let spec = CommandSpec {
        params: action_params_within(
            LOGIN_TIMEOUT,
            vec![
                Field::optional("credential", "Vault entry id; picked by the site when left out", Shape::string()),
                Field::optional("submit", "Submit the form", Shape::Bool).with_default(json!(true)),
                Field::optional("totp", "auto fills a one-time code from the vault; skip stops at needs_2fa", Shape::one_of(TOTP_MODES))
                    .with_default(json!("auto")),
            ],
        ),
        output: envelope_shape(Vec::new()),
        permission: Permission::Sensitive,
        effects: ACT,
        examples: &[
            Example { summary: "Sign in with the saved credential", args: r#"{}"#, cli: "auth login" },
            Example { summary: "Sign in with a named credential", args: r#"{"credential":"acme"}"#, cli: "auth login --credential acme" },
        ],
        ..vault_spec(
            "auth.login",
            &["auth", "login"],
            "Log in",
            "Sign in on the current page with a vault credential, including multi-step and TOTP forms",
            "Use on a login page; it reports logged_in, needs_2fa, captcha, wrong_credentials or needs_human",
        )
    };
    Command::new(spec, login_handler).with_text(|value| {
        let text = envelope_text(value);
        let state = value.pointer("/result/state").and_then(Value::as_str).unwrap_or_default();
        let reason = value.pointer("/result/reason").and_then(Value::as_str).map(|reason| format!(" ({reason})")).unwrap_or_default();
        match text.split_once('\n') {
            Some((head, tail)) => format!("{head}\nstate {state}{reason}\n{tail}"),
            None => format!("{text}\nstate {state}{reason}"),
        }
    })
}

fn login_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let wanted = text(&args, "credential").map(str::to_owned);
    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(true);
    let totp = text(&args, "totp") != Some("skip");
    let limit = Duration::from_millis(timeout(&args, LOGIN_TIMEOUT));
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), "auth_login", wanted.clone().unwrap_or_default(), &args) {
            Ok(action) => action,
            Err(failure) => return responder.send(Err(failure)),
        };
        let start_url = browser.tab_url(&live.tab);
        let login = Login {
            action,
            responder,
            live,
            wanted,
            entry: None,
            submit,
            totp,
            deadline: Instant::now() + limit,
            sent_username: false,
            sent_password: false,
            sent_otp: false,
            earlier: None,
            start_url,
        };
        login_step(browser, app, login);
    });
}

fn conclude(browser: &mut Browser, app: &mut App, login: Login, state: &str, reason: Option<String>) {
    let mut result = json!({ "state": state });
    if let Some(reason) = reason {
        result["reason"] = json!(reason);
    }
    if let Some(entry) = &login.entry {
        result["credential"] = json!(entry.id);
    }
    finish(browser, app, login.action, Ok(result), login.responder);
}

fn poll(browser: &mut Browser, login: Login) {
    browser.timers.after(POLL, Box::new(move |browser, app| login_step(browser, app, login)));
}

fn login_step(browser: &mut Browser, app: &mut App, login: Login) {
    let tab = login.live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        "auth_probe",
        json!({}),
        Box::new(move |browser, app, probe| {
            let probe = match probe {
                Ok(probe) => probe,
                Err(_) if Instant::now() < login.deadline => return poll(browser, login),
                Err(failure) => return login.responder.send(Err(failure)),
            };
            decide(browser, app, login, probe);
        }),
    );
}

fn decide(browser: &mut Browser, app: &mut App, mut login: Login, probe: Value) {
    let seen = classify(&probe);
    let shown = complaint(&probe);
    let reference = |key: &str| probe.get(key).and_then(Value::as_str).map(display_ref);
    let expired = Instant::now() >= login.deadline;
    if seen == Seen::Captcha {
        return conclude(browser, app, login, "captcha", Some("the page shows a CAPTCHA; hand off to the user".into()));
    }
    let answered = fresh(&mut login.earlier, shown.as_ref()) || (shown.is_some() && expired);
    if (login.sent_password || login.sent_otp) && answered && matches!(seen, Seen::Password | Seen::Otp | Seen::Username) {
        let state = if seen == Seen::Otp && login.sent_otp { "needs_2fa" } else { "wrong_credentials" };
        return conclude(browser, app, login, state, shown.map(|shown| shown.message));
    }
    if seen == Seen::SignedIn {
        return conclude(browser, app, login, "logged_in", None);
    }
    if login.entry.is_none() && seen != Seen::Unknown {
        let origin = probe.get("origin").and_then(Value::as_str).unwrap_or_default().to_owned();
        match pick_entry(&browser.settings.page.vault, login.wanted.as_deref(), &origin) {
            Ok(entry) => login.entry = Some(entry.clone()),
            Err(error) => return conclude(browser, app, login, "needs_human", Some(error.message)),
        }
    }
    match seen {
        Seen::Otp if !login.sent_otp => {
            let entry = login.entry.clone().expect("entry picked");
            if !login.totp || !entry.totp {
                return conclude(browser, app, login, "needs_2fa", Some("the site asks for a one-time code".into()));
            }
            let boxes: Vec<String> = probe
                .get("otp")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).map(display_ref).collect())
                .unwrap_or_default();
            let Some(first) = boxes.first().cloned() else {
                return conclude(browser, app, login, "needs_2fa", Some("the one-time code field could not be read".into()));
            };
            login.sent_otp = true;
            login.earlier = shown;
            let next = reference("next");
            let label = format!("[vault:{}/totp]", entry.id);
            read_secret(
                browser,
                &login.live.clone(),
                &entry,
                "totp",
                Box::new(move |browser, app, code| match code {
                    Ok(code) => put_code(browser, app, login, (code, label), first, boxes, next),
                    Err(Failure::Command(error)) if error.code == ErrorCode::NeedsHuman => {
                        conclude(browser, app, login, "needs_2fa", Some(error.message))
                    }
                    Err(failure) => login.responder.send(Err(failure)),
                }),
            );
        }
        Seen::Password if !login.sent_password => {
            let entry = login.entry.clone().expect("entry picked");
            let password = reference("password").unwrap_or_default();
            let username = reference("username");
            let typed = probe.get("username_value").and_then(Value::as_str).unwrap_or_default().to_owned();
            let next = reference("next");
            login.sent_password = true;
            login.earlier = shown;
            let fill_password = move |browser: &mut Browser, app: &mut App, login: Login| {
                let live = login.live.clone();
                let entry = login.entry.clone().expect("entry picked");
                let target = password.clone();
                fill_field(
                    browser,
                    app,
                    &live,
                    &target,
                    entry,
                    "password".into(),
                    Box::new(move |browser, app, result| match result {
                        Err(Failure::Command(error)) if error.code == ErrorCode::DeniedByPolicy => {
                            conclude(browser, app, login, "needs_human", Some(error.message))
                        }
                        Err(failure) => login.responder.send(Err(failure)),
                        Ok(_) if !login.submit => conclude(browser, app, login, "filled", None),
                        Ok(_) => submit_then_poll(browser, app, login, next, password),
                    }),
                );
            };
            match username {
                Some(field) if typed != entry.username && !entry.username.is_empty() => {
                    let name = entry.username.clone();
                    let target = field.clone();
                    guard_origin(
                        browser,
                        app,
                        login,
                        target,
                        Box::new(move |browser, app, login| fill_plain(browser, app, login, vec![(field, name)], Box::new(fill_password))),
                    );
                }
                _ => fill_password(browser, app, login),
            }
        }
        Seen::Username if !login.sent_username && !login.sent_password => {
            let entry = login.entry.clone().expect("entry picked");
            let field = reference("username").unwrap_or_default();
            let next = reference("next");
            login.sent_username = true;
            let pairs = vec![(field.clone(), entry.username.clone())];
            let then: LoginThen = if login.submit {
                Box::new(move |browser, app, login| submit_then_poll(browser, app, login, next, field))
            } else {
                Box::new(|browser, app, login| conclude(browser, app, login, "filled", None))
            };
            let target = pairs[0].0.clone();
            guard_origin(browser, app, login, target, Box::new(move |browser, app, login| fill_plain(browser, app, login, pairs, then)));
        }
        _ if expired => {
            let moved = browser.tab_url(&login.live.tab) != login.start_url;
            if (login.sent_password || login.sent_otp) && moved && !matches!(seen, Seen::Password | Seen::Otp) {
                return conclude(browser, app, login, "logged_in", None);
            }
            let reason = match seen {
                Seen::Unknown if !login.sent_password => "no sign-in form on this page".to_owned(),
                _ => "the sign-in form did not change".to_owned(),
            };
            conclude(browser, app, login, "needs_human", Some(reason));
        }
        Seen::Unknown if login.sent_password || login.sent_otp => {
            let moved = browser.tab_url(&login.live.tab) != login.start_url;
            if moved { conclude(browser, app, login, "logged_in", None) } else { poll(browser, login) }
        }
        _ => poll(browser, login),
    }
}

fn put_code(
    browser: &mut Browser,
    app: &mut App,
    login: Login,
    (code, label): (String, String),
    first: String,
    boxes: Vec<String>,
    next: Option<String>,
) {
    let pairs: Vec<(String, String)> = if boxes.len() > 1 {
        boxes.iter().zip(code.chars()).map(|(target, digit)| (target.clone(), digit.to_string())).collect()
    } else {
        vec![(first.clone(), code.clone())]
    };
    let last = boxes.last().cloned().unwrap_or_default();
    guard_origin(
        browser,
        app,
        login,
        first,
        Box::new(move |browser, app, login| {
            if let Err(error) = secrecy::hold_secret(browser, &login.live.tab) {
                return conclude(browser, app, login, "needs_human", Some(error.message));
            }
            browser.page.tab(&login.live.tab).secrets.push((code, label));
            fill_plain(browser, app, login, pairs, Box::new(move |browser, app, login| submit_then_poll(browser, app, login, next, last)));
        }),
    );
}

type LoginThen = Box<dyn FnOnce(&mut Browser, &mut App, Login)>;

fn guard_origin(browser: &mut Browser, app: &mut App, login: Login, target: String, then: LoginThen) {
    let tab = login.live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        "origin",
        json!({ "target": target }),
        Box::new(move |browser, app, origin| {
            let origin = match origin {
                Ok(origin) => origin,
                Err(failure) => return login.responder.send(Err(failure)),
            };
            let top = origin.get("top").and_then(Value::as_str).unwrap_or_default().to_owned();
            let frame = origin.get("origin").and_then(Value::as_str).map(str::to_owned);
            let allowed = login.entry.as_ref().map(|entry| origins_allowed(entry, &top, frame.as_deref()));
            match allowed {
                Some(Ok(())) => then(browser, app, login),
                Some(Err(error)) => conclude(browser, app, login, "needs_human", Some(error.message)),
                None => conclude(browser, app, login, "needs_human", Some("no credential was picked".into())),
            }
        }),
    );
}

fn fill_plain(browser: &mut Browser, app: &mut App, login: Login, mut pairs: Vec<(String, String)>, then: LoginThen) {
    if pairs.is_empty() {
        return then(browser, app, login);
    }
    let (target, value) = pairs.remove(0);
    let tab = login.live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        "fill",
        json!({ "target": target, "value": value, "timeout_ms": ACTION_TIMEOUT }),
        Box::new(move |browser, app, result| match result {
            Ok(_) => fill_plain(browser, app, login, pairs, then),
            Err(failure) => login.responder.send(Err(failure)),
        }),
    );
}

fn submit_then_poll(browser: &mut Browser, app: &mut App, login: Login, next: Option<String>, field: String) {
    let tab = login.live.tab.clone();
    let (op, args) = match next {
        Some(button) => ("click", json!({ "target": button, "timeout_ms": ACTION_TIMEOUT })),
        None => ("press", json!({ "target": field, "key": "Enter" })),
    };
    engine::call(browser, app, &tab, op, args, Box::new(move |browser, _app, _| poll(browser, login)));
}

pub fn status_of(probe: &Value) -> &'static str {
    match classify(probe) {
        Seen::Captcha => "captcha",
        Seen::SignedIn => "signed_in",
        Seen::Otp => "needs_2fa",
        Seen::Password | Seen::Username => "signed_out",
        Seen::Unknown => "unknown",
    }
}

pub fn auth_status() -> Command {
    let spec = CommandSpec {
        params: read_params(Vec::new()),
        output: Shape::object(vec![
            Field::required("state", "signed_in, signed_out, needs_2fa, captcha or unknown", Shape::string()),
            Field::optional("url", "Page URL", Shape::string()),
            Field::optional("credentials", "Saved credentials for this site", Shape::integer()),
            Field::optional("logout", "Sign-out control", Shape::string()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Check the session", args: r#"{}"#, cli: "auth status" }],
        ..vault_spec(
            "auth.status",
            &["auth", "status"],
            "Auth status",
            "Guess whether the current site is signed in",
            "Use before auth_login to skip signing in twice",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        engine_read(ctx, &args, responder, "auth_probe", json!({}), |browser, live, probe| {
            let origin = probe.get("origin").and_then(Value::as_str).unwrap_or_default();
            let credentials = browser.settings.page.credentials_for(origin).len();
            Ok(json!({
                "tab": live.tab,
                "state": status_of(&probe),
                "url": probe.get("url"),
                "credentials": credentials,
                "logout": probe.get("logout").and_then(Value::as_str).map(display_ref),
                "error": probe.get("error"),
            }))
        });
    })
    .with_text(|value| {
        let state = value.get("state").and_then(Value::as_str).unwrap_or_default();
        let credentials = value.get("credentials").and_then(Value::as_u64).unwrap_or(0);
        format!("{state} ({credentials} saved credentials)")
    })
}

pub fn http_auth() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![Field::required("credential", "Vault entry id", Shape::string())]),
        output: Shape::object(vec![
            Field::required("ok", "Armed", Shape::Bool),
            Field::optional("tab", "Tab id", Shape::string()),
            Field::optional("credential", "Vault entry id", Shape::string()),
            Field::optional("origin", "Site the credential answers for", Shape::string()),
        ]),
        permission: Permission::Sensitive,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Answer an intranet challenge",
            args: r#"{"credential":"intranet"}"#,
            cli: "http auth --credential intranet",
        }],
        ..vault_spec(
            "http.auth",
            &["http", "auth"],
            "HTTP auth",
            "Answer Basic, Digest or NTLM challenges for the tab from the vault",
            "Use when a site asks for HTTP authentication instead of a form",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match super::common::pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        if !cfg!(any(target_os = "macos", target_os = "linux", target_os = "windows")) {
            return responder.fail(
                CommandError::unsupported("HTTP authentication is answered only on macOS, Linux and Windows")
                    .with_hint("ask the user to sign in"),
            );
        }
        let credential = text(&args, "credential").unwrap_or_default();
        let Some(entry) = find_entry(&ctx.browser.settings.page.vault, credential).cloned() else {
            return responder.fail(CommandError::not_found(format!("no vault entry {credential}")).with_hint("vault_list"));
        };
        ctx.browser.page.tab(&tab).http_credential = Some(entry.id.clone());
        responder.ok(json!({ "ok": true, "tab": tab, "credential": entry.id, "origin": entry.origin }));
    })
    .with_text(|value| {
        format!(
            "{} answers HTTP sign-in with {}",
            value.get("tab").and_then(Value::as_str).unwrap_or_default(),
            value.get("credential").and_then(Value::as_str).unwrap_or_default()
        )
    })
}

fn ask_person(challenge: &AuthChallenge) -> AuthAnswer {
    let mut detail = format!("{} asks for a user name and password.", challenge.origin());
    if challenge.scheme != "https" {
        detail.push_str(" The connection is not private, so others on the network could read them.");
    }
    if challenge.failures > 0 {
        detail.insert_str(0, "The user name or password was wrong. ");
    }
    AuthAnswer::Ask { message: format!("Sign in to {}", challenge.host), detail }
}

pub fn answer_challenge(browser: &mut Browser, app: &mut App, challenge: AuthChallenge) {
    let entry = match entry_for_challenge(browser, &challenge) {
        Ok(entry) => entry,
        Err((answer, state)) => return settle_challenge(browser, app, &challenge, answer, state),
    };
    vault_queue::read(
        browser,
        move || (secret_value(&entry, "password"), entry),
        move |browser, app, (password, entry)| {
            let tab = browser.tabs.tab_of(challenge.webview).map(str::to_owned);
            let still = entry_for_challenge(browser, &challenge).map(|now| now.id == entry.id);
            let (answer, state) = match (still, password, tab) {
                (Ok(true), Ok(password), Some(tab)) => {
                    remember_secret(browser, &tab, &password, format!("[vault:{}/password]", entry.id));
                    touch(browser, &entry.id);
                    (AuthAnswer::Credential { user: entry.username, password }, "answered")
                }
                (Ok(true), Err(_), Some(_)) => (AuthAnswer::Default, "needs_human"),
                (Err(refused), _, _) => refused,
                _ => (AuthAnswer::Default, "not_armed"),
            };
            settle_challenge(browser, app, &challenge, answer, state);
        },
    );
}

fn settle_challenge(browser: &mut Browser, app: &mut App, challenge: &AuthChallenge, answer: AuthAnswer, state: &str) {
    if !matches!(state, "not_armed" | "unknown" | "asked") {
        let tab = browser.tabs.tab_of(challenge.webview).map(str::to_owned);
        browser.events.emit(
            "http.auth",
            json!({ "tab": tab, "origin": challenge.origin(), "realm": challenge.realm, "method": challenge.method, "state": state }),
        );
    }
    app.answer_http_auth(challenge.id, answer);
}

fn entry_for_challenge(browser: &Browser, challenge: &AuthChallenge) -> Result<VaultEntry, (AuthAnswer, &'static str)> {
    let Some(tab) = browser.tabs.tab_of(challenge.webview).map(str::to_owned) else {
        return Err((AuthAnswer::Default, "unknown"));
    };
    let agent_tab = browser.state.find_tab(&tab).is_some_and(|(_, entry)| entry.background || entry.owner.is_some());
    let armed = browser.page.tabs.get(&tab).and_then(|state| state.http_credential.clone());
    let entry = armed.and_then(|id| browser.settings.page.vault.iter().find(|entry| entry.id == id).cloned());
    let Some(entry) = entry.filter(|entry| agent_tab && still_saved(browser, entry).is_ok()) else {
        return Err(if agent_tab { (AuthAnswer::Default, "not_armed") } else { (ask_person(challenge), "asked") });
    };
    if !origin_allows(&entry.origin, &challenge.origin()) {
        return Err((AuthAnswer::Default, "other_origin"));
    }
    if challenge.failures > 0 {
        return Err((AuthAnswer::Cancel, "wrong_credentials"));
    }
    Ok(entry)
}

pub fn passkey_agent() -> Command {
    let spec = CommandSpec {
        positionals: &["action"],
        params: read_params(vec![
            Field::required("action", "register or use", Shape::one_of(&["register", "use"])),
            Field::required("rp", "Relying party, such as example.com", Shape::string()),
        ]),
        output: Shape::object(vec![
            Field::required("ok", "Armed", Shape::Bool),
            Field::required("tab", "Tab id", Shape::string()),
            Field::required("action", "register or use", Shape::string()),
            Field::required("rp", "Relying party the tab is armed for", Shape::string()),
            Field::required("expiresMs", "Milliseconds until the tab is no longer armed", Shape::integer()),
        ]),
        permission: Permission::Sensitive,
        effects: Effects::WRITE,
        examples: &[
            Example {
                summary: "Register an agent passkey",
                args: r#"{"action":"register","rp":"example.com"}"#,
                cli: "passkey agent register --rp example.com",
            },
            Example {
                summary: "Use an agent passkey",
                args: r#"{"action":"use","rp":"example.com"}"#,
                cli: "passkey agent use --rp example.com",
            },
        ],
        ..vault_spec(
            "passkey.agent",
            &["passkey", "agent"],
            "Agent passkey",
            "Arm the agent's own tab so the page's next passkey request is answered from the vault",
            "Use right before pressing the site's passkey button; one call serves one registration or sign-in within 60 seconds, and platform passkeys always need the human",
        )
    };
    Command::new(spec, super::passkeys::arm).with_text(|value| {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        format!(
            "{} answers the next passkey {} for {} within 60 seconds; reload the page if it does not offer passkeys",
            field("tab"),
            if field("action") == "register" { "registration" } else { "sign-in" },
            field("rp")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, origin: &str, used: Option<i64>) -> VaultEntry {
        VaultEntry { id: id.into(), origin: origin.into(), username: "ada".into(), totp: false, last_used_ms: used }
    }

    #[test]
    fn people_see_who_asks_for_a_sign_in() {
        let mut challenge = AuthChallenge {
            id: 1,
            webview: orbweave_platform::WebViewId(1),
            scheme: "http".into(),
            host: "acme.test".into(),
            port: 80,
            realm: "Your bank needs your password".into(),
            method: "basic".into(),
            failures: 0,
        };
        let AuthAnswer::Ask { message, detail } = ask_person(&challenge) else { panic!("a person is asked") };
        assert_eq!(message, "Sign in to acme.test");
        assert!(detail.contains("not private") && !detail.contains("bank") && !detail.contains("wrong"));
        challenge.scheme = "https".into();
        challenge.failures = 1;
        let AuthAnswer::Ask { detail, .. } = ask_person(&challenge) else { panic!("a person is asked") };
        assert!(!detail.contains("not private") && detail.starts_with("The user name or password was wrong."));
    }

    #[test]
    fn an_error_left_from_an_earlier_try_is_not_an_answer() {
        let shown = |page: &str, message: &str| complaint(&json!({ "document": page, "error": message }));
        let mut earlier = shown("1", "Wrong password");
        assert!(!fresh(&mut earlier, shown("1", "Wrong password").as_ref()));
        assert!(fresh(&mut earlier.clone(), shown("2", "Wrong password").as_ref()), "a new page says it again");
        assert!(fresh(&mut earlier.clone(), shown("1", "Account locked").as_ref()));
        assert!(!fresh(&mut earlier, None));
        assert!(fresh(&mut earlier, shown("1", "Wrong password").as_ref()), "it was cleared and shown again");
        assert!(fresh(&mut None, shown("1", "Wrong password").as_ref()));
    }

    #[test]
    fn references_parse() {
        assert_eq!(
            parse_reference("vault:github.com/password"),
            Some(Reference { credential: "github.com".into(), field: "password".into() })
        );
        assert_eq!(parse_reference("vault:c1/totp").unwrap().field, "totp");
        assert!(parse_reference("vault:c1/pin").is_none());
        assert!(parse_reference("c1/password").is_none());
    }

    #[test]
    fn entries_are_picked_by_id_then_site() {
        let entries = vec![
            entry("a", "https://acme.test", Some(1)),
            entry("b", "https://acme.test", Some(5)),
            entry("c", "https://other.test", None),
        ];
        assert_eq!(find_entry(&entries, "c").unwrap().id, "c");
        assert_eq!(find_entry(&entries, "acme.test").unwrap().id, "b");
        assert_eq!(pick_entry(&entries, None, "https://login.acme.test/").unwrap().id, "b");
        assert_eq!(pick_entry(&entries, None, "https://acme.test.evil.com").unwrap_err().code, ErrorCode::NeedsHuman);
        assert_eq!(pick_entry(&entries, Some("zzz"), "acme.test").unwrap_err().code, ErrorCode::NotFound);
    }

    #[test]
    fn origins_guard_secrets() {
        let acme = entry("a", "https://acme.test", None);
        assert!(origins_allowed(&acme, "https://acme.test", Some("https://acme.test")).is_ok());
        assert!(origins_allowed(&acme, "https://evil.test", None).is_err());
        assert!(origins_allowed(&acme, "https://acme.test", Some("https://evil.test")).is_err());
        assert!(origins_allowed(&acme, "https://acme.test", Some("https://sso.acme.test")).is_ok());
        assert!(origins_allowed(&acme, "http://acme.test", None).is_err());
        let bare = entry("b", "acme.test", None);
        assert!(origins_allowed(&bare, "https://acme.test", None).is_ok());
        assert!(origins_allowed(&bare, "http://acme.test", None).is_err());
    }

    #[test]
    fn probes_classify() {
        assert_eq!(classify(&json!({ "captcha": true, "password": "e1" })), Seen::Captcha);
        assert_eq!(classify(&json!({ "otp": ["e4"], "password": null })), Seen::Otp);
        assert_eq!(classify(&json!({ "password": "e2", "otp": [] })), Seen::Password);
        assert_eq!(classify(&json!({ "username": "e2", "password": null, "otp": [] })), Seen::Username);
        assert_eq!(classify(&json!({ "signed_in": true, "otp": [] })), Seen::SignedIn);
        assert_eq!(status_of(&json!({})), "unknown");
    }
}
