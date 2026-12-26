use std::collections::BTreeMap;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::common::{
    ACT, ACTION_TIMEOUT, Access, Live, action_params, display_ref, envelope_shape, optional_target, read_params, spec, target, text,
    timeout, with_live,
};
use super::envelope::{Action, envelope_text, finish};
use super::interact::{Native, run_action, shape};
use super::reading::engine_read;
use super::{engine, vault};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, Failure};

pub const SECRET_KEYS: &[&str] = &["password", "current-password", "new-password", "cc-number", "cc-csc", "cc-exp", "one-time-code"];

pub fn commands() -> Vec<Command> {
    vec![form_describe(), form_fill(), form_submit(), form_errors(), profiles_list(), profile_set(), profile_remove()]
}

fn form_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
) -> CommandSpec {
    spec(id, cli, "page-forms", title, summary, when)
}

pub fn largest(forms: &[Value]) -> Option<Value> {
    forms.iter().max_by_key(|form| form.get("fields").and_then(Value::as_array).map_or(0, Vec::len)).cloned()
}

fn refs_in(form: &mut Value) {
    for key in ["fields", "submit"] {
        if let Some(list) = form.get_mut(key).and_then(Value::as_array_mut) {
            for item in list {
                if let Some(reference) = item.get("ref").and_then(Value::as_str).map(display_ref) {
                    item["ref"] = json!(reference);
                }
            }
        }
    }
    if let Some(reference) = form.get("ref").and_then(Value::as_str).map(display_ref) {
        form["ref"] = json!(reference);
    }
}

pub fn form_describe() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![
            optional_target("Form or region; defaults to the largest form"),
            Field::optional("all", "Describe every form on the page", Shape::Bool).with_default(json!(false)),
        ]),
        output: Shape::object(vec![
            Field::optional("form", "The described form", Shape::Any),
            Field::optional("forms", "Every form when all is true", Shape::array(Shape::Any)),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Describe the main form", args: r#"{}"#, cli: "form describe" }],
        ..form_spec(
            "form.describe",
            &["form", "describe"],
            "Describe form",
            "List a form's fields with refs, labels, types, autocomplete tokens, values and submit buttons",
            "Use before form_fill on an unknown form",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = json!({ "kind": "forms" });
        if let Some(target) = text(&args, "target") {
            engine_args["target"] = json!(target);
        }
        let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
        let shaper: fn(&mut Browser, &Live, Value) -> Result<Value, Failure> = if all {
            |_, live, value| {
                let mut forms = value.get("forms").and_then(Value::as_array).cloned().unwrap_or_default();
                forms.iter_mut().for_each(refs_in);
                Ok(json!({ "tab": live.tab, "forms": forms }))
            }
        } else {
            |_, live, value| {
                let forms = value.get("forms").and_then(Value::as_array).cloned().unwrap_or_default();
                let Some(mut form) = largest(&forms) else {
                    return Err(Failure::Command(CommandError::not_found("there is no form on this page").with_hint("snapshot")));
                };
                refs_in(&mut form);
                Ok(json!({ "tab": live.tab, "form": form }))
            }
        };
        engine_read(ctx, &args, responder, "extract", engine_args, shaper);
    })
    .with_text(describe_text)
}

pub fn field_line(field: &Value) -> String {
    let get = |key: &str| field.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut line = format!("{} {}", get("ref"), get("type"));
    let label = get("label");
    if !label.is_empty() {
        line.push_str(&format!(" {label:?}"));
    }
    for key in ["name", "autocomplete"] {
        let value = get(key);
        if !value.is_empty() {
            line.push_str(&format!(" {key}={value}"));
        }
    }
    if field.get("required").and_then(Value::as_bool) == Some(true) {
        line.push_str(" required");
    }
    if field.get("checked").and_then(Value::as_bool) == Some(true) {
        line.push_str(" checked");
    }
    let value = get("value");
    if !value.is_empty() && !matches!(get("type").as_str(), "checkbox" | "radio") {
        line.push_str(&format!(" ={value:?}"));
    }
    if let Some(options) = field.get("options").and_then(Value::as_array) {
        let labels: Vec<String> =
            options.iter().take(8).filter_map(|option| option.get("label").and_then(Value::as_str)).map(str::to_owned).collect();
        line.push_str(&format!(" options: {}", labels.join(" | ")));
    }
    if field.get("invalid").and_then(Value::as_bool) == Some(true) {
        line.push_str(&format!(" invalid: {}", get("message")));
    }
    line
}

fn describe_text(value: &Value) -> String {
    let forms: Vec<Value> = match value.get("forms").and_then(Value::as_array) {
        Some(forms) => forms.clone(),
        None => value.get("form").cloned().into_iter().collect(),
    };
    let mut lines = Vec::new();
    for form in forms {
        let get = |key: &str| form.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        lines.push(format!("form {} {}", get("ref"), get("name")).trim_end().to_owned());
        for field in form.get("fields").and_then(Value::as_array).cloned().unwrap_or_default() {
            lines.push(format!("  {}", field_line(&field)));
        }
        for button in form.get("submit").and_then(Value::as_array).cloned().unwrap_or_default() {
            let name = button.get("name").and_then(Value::as_str).unwrap_or_default();
            let reference = button.get("ref").and_then(Value::as_str).unwrap_or_default();
            lines.push(format!("  submit {reference} button {name:?}"));
        }
    }
    lines.join("\n")
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Plan {
    pub plain: Map<String, Value>,
    pub vault: Vec<(String, String)>,
    pub from_profile: Vec<String>,
    pub problems: Vec<Value>,
}

pub fn plan_values(
    values: &Map<String, Value>,
    profile: Option<&BTreeMap<String, String>>,
    profiles: &BTreeMap<String, BTreeMap<String, String>>,
) -> Plan {
    let mut plan = Plan::default();
    if let Some(profile) = profile {
        for (key, value) in profile {
            if !values.contains_key(key) {
                plan.plain.insert(key.clone(), json!(value));
                plan.from_profile.push(key.clone());
            }
        }
    }
    for (key, value) in values {
        match value.as_str() {
            Some(reference) if reference.starts_with("vault:") => plan.vault.push((key.clone(), reference.to_owned())),
            Some(reference) if reference.starts_with("profile:") => {
                let rest = &reference["profile:".len()..];
                let found = rest.split_once('/').and_then(|(name, field)| profiles.get(name).and_then(|fields| fields.get(field)));
                match found {
                    Some(value) => {
                        plan.plain.insert(key.clone(), json!(value));
                    }
                    None => plan.problems.push(json!({ "key": key, "status": "not_found", "message": format!("no profile value {rest}") })),
                }
            }
            _ => {
                plan.plain.insert(key.clone(), value.clone());
            }
        }
    }
    plan
}

pub fn form_fill() -> Command {
    let spec = CommandSpec {
        params: action_params(vec![
            Field::required(
                "values",
                "Map from label, name, autocomplete token or ref to value; secrets take vault: references",
                Shape::map(Shape::Any),
            ),
            Field::optional("profile", "Fill matching identity fields from this profile", Shape::string()),
            optional_target("Form or region to fill"),
            Field::optional("submit", "Submit after filling", Shape::Bool).with_default(json!(false)),
            Field::optional("strict", "Fail when a key matches no field", Shape::Bool).with_default(json!(false)),
        ]),
        output: envelope_shape(Vec::new()),
        permission: Permission::Interact,
        effects: ACT,
        examples: &[Example {
            summary: "Fill a sign-up form",
            args: r#"{"values":{"email":"ada@example.com","Company":"Acme","Terms":"yes"}}"#,
            cli: "form fill --values '{\"email\":\"ada@example.com\",\"Company\":\"Acme\",\"Terms\":\"yes\"}'",
        }],
        ..form_spec(
            "form.fill",
            &["form", "fill"],
            "Fill form",
            "Fill a whole form from a map of values and report each field",
            "Use for any form with more than one field; it reads back validation errors",
        )
    };
    Command::new(spec, fill_handler).with_text(fill_text)
}

fn fill_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let values = args.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let profiles = ctx.browser.settings.page.profiles.clone();
    let profile = match text(&args, "profile") {
        Some(name) => match profiles.get(name) {
            Some(profile) => Some(profile.clone()),
            None => return responder.fail(CommandError::not_found(format!("no profile {name}")).with_hint("profiles_list")),
        },
        None => None,
    };
    let plan = plan_values(&values, profile.as_ref(), &profiles);
    if !plan.vault.is_empty()
        && let Err(error) = super::common::escalate(ctx, "vault.fill", Permission::Sensitive, &args)
    {
        return responder.fail(error);
    }
    let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
    let scope = text(&args, "target").map(str::to_owned);
    let limit = timeout(&args, ACTION_TIMEOUT);
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), "form_fill", scope.clone().unwrap_or_default(), &args) {
            Ok(action) => action,
            Err(failure) => return responder.send(Err(failure)),
        };
        let mut engine_args = json!({ "kind": "forms", "values": plan.plain, "timeout_ms": limit });
        if let Some(scope) = &scope {
            engine_args["target"] = json!(scope);
        }
        let tab = live.tab.clone();
        engine::call(
            browser,
            app,
            &tab,
            "forms",
            engine_args,
            Box::new(move |browser, app, result| {
                let value = match result {
                    Ok(value) => value,
                    Err(failure) => return responder.send(Err(failure)),
                };
                let mut results: Vec<Value> = value
                    .get("results")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|entry| {
                        let key = entry.get("key").and_then(Value::as_str).unwrap_or_default();
                        !(plan.from_profile.iter().any(|known| known == key) && entry.get("status") == Some(&json!("not_found")))
                    })
                    .collect();
                results.extend(plan.problems.clone());
                let report = json!({ "missing_required": value.get("missing_required").cloned().unwrap_or(json!([])), "submit": value.get("submit").cloned().unwrap_or(Value::Null) });
                vault_fields(browser, app, live, plan.vault, 0, results, report, strict, submit, action, responder);
            }),
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn vault_fields(
    browser: &mut Browser,
    app: &mut App,
    live: Live,
    pending: Vec<(String, String)>,
    index: usize,
    mut results: Vec<Value>,
    report: Value,
    strict: bool,
    submit: bool,
    action: Action,
    responder: Responder,
) {
    let Some((key, reference)) = pending.get(index).cloned() else {
        return conclude(browser, app, live, results, report, strict, submit, action, responder);
    };
    let tab = live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        "match_field",
        json!({ "key": key }),
        Box::new(move |browser, app, matched| {
            let field = matched.ok().and_then(|value| value.get("field").cloned()).filter(|field| !field.is_null());
            let Some(field) = field else {
                results.push(json!({ "key": key, "status": "not_found" }));
                return vault_fields(browser, app, live, pending, index + 1, results, report, strict, submit, action, responder);
            };
            let reference_target = display_ref(field.get("ref").and_then(Value::as_str).unwrap_or_default());
            let tab = live.tab.clone();
            vault::fill_secret(
                browser,
                app,
                &tab,
                &reference_target.clone(),
                &reference,
                Box::new(move |browser, app, filled| {
                    match filled {
                        Ok(_) => results.push(json!({ "key": key, "ref": reference_target, "status": "filled", "vault": true })),
                        Err(Failure::Command(error)) => results.push(json!({ "key": key, "ref": reference_target, "status": "error", "code": error.code.as_str(), "message": error.message })),
                        Err(other) => results.push(json!({ "key": key, "status": "error", "message": other.line() })),
                    }
                    vault_fields(browser, app, live, pending, index + 1, results, report, strict, submit, action, responder);
                }),
            );
        }),
    );
}

#[allow(clippy::too_many_arguments)]
fn conclude(
    browser: &mut Browser,
    app: &mut App,
    live: Live,
    results: Vec<Value>,
    report: Value,
    strict: bool,
    submit: bool,
    action: Action,
    responder: Responder,
) {
    let unmatched: Vec<String> = results
        .iter()
        .filter(|entry| entry.get("status") == Some(&json!("not_found")))
        .filter_map(|entry| entry.get("key").and_then(Value::as_str).map(str::to_owned))
        .collect();
    if strict && !unmatched.is_empty() {
        return responder.fail(CommandError::not_found(format!("no field matches {}", unmatched.join(", "))).with_hint("form_describe"));
    }
    let shaped: Vec<Value> = results.into_iter().map(shape).collect();
    let missing: Vec<String> = report
        .get("missing_required")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).map(display_ref).collect())
        .unwrap_or_default();
    let next = report.get("submit").and_then(Value::as_str).map(display_ref);
    let summary = json!({ "fields": shaped, "remainingRequired": missing, "next": next });
    if !submit {
        return finish(browser, app, action, Ok(summary), responder);
    }
    let Some(button) = next else {
        let mut summary = summary;
        summary["submitted"] = json!(false);
        summary["note"] = json!("filled, but no submit button belongs to these fields; click the button that sends them");
        return finish(browser, app, action, Ok(summary), responder);
    };
    let tab = live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        "submit",
        json!({ "target": button }),
        Box::new(move |browser, app, submitted| {
            let mut summary = summary;
            match submitted {
                Ok(value) => summary["submitted"] = value.get("submitted").cloned().unwrap_or(json!(true)),
                Err(failure) => return responder.send(Err(failure)),
            }
            finish(browser, app, action, Ok(summary), responder);
        }),
    );
}

pub fn fill_lines(result: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let fields = result.get("fields").and_then(Value::as_array).cloned().unwrap_or_default();
    let width = fields.iter().filter_map(|entry| entry.get("key").and_then(Value::as_str)).map(str::len).max().unwrap_or(0);
    for entry in &fields {
        let get = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let mut line = format!("{:<8} {:<width$}", get("status"), get("key"));
        let reference = get("ref");
        if !reference.is_empty() {
            line.push_str(&format!(" {reference}"));
        }
        if entry.get("vault").and_then(Value::as_bool) == Some(true) {
            line.push_str(" (vault)");
        }
        let message = get("message");
        if !message.is_empty() {
            line.push_str(&format!(" {message}"));
        }
        lines.push(line.trim_end().to_owned());
    }
    if let Some(missing) = result.get("remainingRequired").and_then(Value::as_array).filter(|list| !list.is_empty()) {
        let refs: Vec<&str> = missing.iter().filter_map(Value::as_str).collect();
        lines.push(format!("remaining required: {}", refs.join(" ")));
    }
    if let Some(next) = result.get("next").and_then(Value::as_str) {
        lines.push(format!("next: {next}"));
    }
    lines
}

fn fill_text(value: &Value) -> String {
    let mut lines = fill_lines(value.get("result").unwrap_or(&Value::Null));
    let envelope = envelope_text(value);
    lines.extend(envelope.lines().skip(1).map(str::to_owned));
    lines.join("\n")
}

pub fn form_submit() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![target("Form or submit button")]),
        output: envelope_shape(Vec::new()),
        permission: Permission::Interact,
        effects: ACT,
        examples: &[Example { summary: "Submit a form", args: r#"{"target":"@e6"}"#, cli: "form submit @e6" }],
        ..form_spec(
            "form.submit",
            &["form", "submit"],
            "Submit form",
            "Submit a form, reporting validation errors or the navigation",
            "Use after filling when you want validation reported instead of a silent no-op",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let engine_args = json!({ "target": text(&args, "target").unwrap_or_default(), "timeout_ms": timeout(&args, ACTION_TIMEOUT) });
        run_action(ctx, args, responder, "form_submit", "submit", engine_args, Native::None);
    })
    .with_text(|value| {
        let mut text = envelope_text(value);
        if let Some(invalid) = value.pointer("/result/invalid").and_then(Value::as_array).filter(|list| !list.is_empty()) {
            for entry in invalid {
                let get = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
                text.push_str(&format!("\ninvalid {} {:?}: {}", display_ref(&get("ref")), get("label"), get("message")));
            }
        }
        text
    })
}

pub fn form_errors() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![optional_target("Form or region; defaults to the page")]),
        output: Shape::object(vec![
            Field::required("errors", "Invalid fields with messages", Shape::array(Shape::Any)),
            Field::optional("alerts", "Visible alert text", Shape::array(Shape::string())),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "List invalid fields", args: r#"{}"#, cli: "form errors" }],
        ..form_spec(
            "form.errors",
            &["form", "errors"],
            "Form errors",
            "List invalid fields and visible error messages",
            "Use after a submit that did not navigate",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = json!({});
        if let Some(target) = text(&args, "target") {
            engine_args["target"] = json!(target);
        }
        engine_read(ctx, &args, responder, "form_errors", engine_args, |_, live, mut value| {
            if let Some(list) = value.get_mut("errors").and_then(Value::as_array_mut) {
                for entry in list {
                    if let Some(reference) = entry.get("ref").and_then(Value::as_str).map(display_ref) {
                        entry["ref"] = json!(reference);
                    }
                }
            }
            value["tab"] = json!(live.tab);
            Ok(value)
        });
    })
    .with_text(|value| {
        let mut lines: Vec<String> = value
            .get("errors")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|entry| {
                        let get = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
                        format!("{} {:?}: {}", get("ref"), get("label"), get("message"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(alerts) = value.get("alerts").and_then(Value::as_array) {
            lines.extend(alerts.iter().filter_map(Value::as_str).map(|alert| format!("alert: {alert}")));
        }
        if lines.is_empty() { "no errors".into() } else { lines.join("\n") }
    })
}

pub fn profiles_list() -> Command {
    let spec = CommandSpec {
        output: Shape::object(vec![Field::required(
            "profiles",
            "Profiles and the field names they carry",
            Shape::array(Shape::object(vec![
                Field::required("name", "Profile name", Shape::string()),
                Field::required("fields", "Field names", Shape::array(Shape::string())),
            ])),
        )]),
        examples: &[Example { summary: "List profiles", args: r#"{}"#, cli: "profiles list" }],
        ..form_spec(
            "profiles.list",
            &["profiles", "list"],
            "List profiles",
            "List fill profiles and which fields they carry, without values",
            "Use to see which profile can fill a form",
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let profiles: Vec<Value> = ctx
            .browser
            .settings
            .page
            .profiles
            .iter()
            .map(|(name, fields)| json!({ "name": name, "fields": fields.keys().collect::<Vec<_>>() }))
            .collect();
        responder.ok(json!({ "profiles": profiles }));
    })
    .with_text(|value| {
        let lines: Vec<String> = value
            .get("profiles")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|profile| {
                        let fields: Vec<&str> = profile
                            .get("fields")
                            .and_then(Value::as_array)
                            .map(|f| f.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        format!("{} {}", profile.get("name").and_then(Value::as_str).unwrap_or_default(), fields.join(","))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if lines.is_empty() { "no profiles".into() } else { lines.join("\n") }
    })
}

pub fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let joined: String = lower.chars().filter(char::is_ascii_alphanumeric).collect();
    SECRET_KEYS.contains(&lower.as_str())
        || ["password", "cvc", "cvv", "ccnumber", "cardnumber", "securitycode"].iter().any(|secret| joined.contains(secret))
}

pub fn profile_set() -> Command {
    let spec = CommandSpec {
        positionals: &["name"],
        params: vec![
            Field::required("name", "Profile name", Shape::string()),
            Field::required(
                "fields",
                "Non-secret fields keyed by autocomplete token, such as given-name or email",
                Shape::map(Shape::string()),
            ),
        ],
        output: Shape::object(vec![
            Field::required("name", "Profile name", Shape::string()),
            Field::required("fields", "Stored field names", Shape::array(Shape::string())),
        ]),
        permission: Permission::Manage,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        examples: &[Example {
            summary: "Store a personal profile",
            args: r#"{"name":"personal","fields":{"given-name":"Ada","email":"ada@example.com"}}"#,
            cli: "profile set personal --fields '{\"given-name\":\"Ada\",\"email\":\"ada@example.com\"}'",
        }],
        ..form_spec(
            "profile.set",
            &["profile", "set"],
            "Set profile",
            "Store a fill profile of non-secret identity fields",
            "Use once so later form fills can say profile: personal",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let name = text(&args, "name").unwrap_or_default().to_owned();
        let fields = args.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
        if let Some(secret) = fields.keys().find(|key| is_secret_key(key)) {
            return responder.fail(
                CommandError::denied(format!("{secret} is a secret; profiles hold non-secret fields only")).with_hint("vault_request"),
            );
        }
        let stored: BTreeMap<String, String> =
            fields.into_iter().map(|(key, value)| (key, value.as_str().unwrap_or_default().to_owned())).collect();
        let keys: Vec<String> = stored.keys().cloned().collect();
        ctx.browser.settings.page.profiles.insert(name.clone(), stored);
        ctx.browser.changed();
        responder.ok(json!({ "name": name, "fields": keys }));
    })
    .with_text(|value| format!("saved profile {}", value.get("name").and_then(Value::as_str).unwrap_or_default()))
}

pub fn profile_remove() -> Command {
    let spec = CommandSpec {
        positionals: &["name"],
        params: vec![Field::required("name", "Profile name", Shape::string())],
        output: Shape::object(vec![Field::required("name", "Profile name", Shape::string())]),
        permission: Permission::Manage,
        effects: Effects::WRITE,
        examples: &[Example { summary: "Remove a profile", args: r#"{"name":"personal"}"#, cli: "profile remove personal" }],
        ..form_spec(
            "profile.remove",
            &["profile", "remove"],
            "Remove profile",
            "Delete a fill profile",
            "Use when the user no longer wants an address kept",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let name = text(&args, "name").unwrap_or_default();
        if ctx.browser.settings.page.profiles.remove(name).is_none() {
            return responder.fail(CommandError::not_found(format!("no profile {name}")).with_hint("profiles_list"));
        }
        ctx.browser.changed();
        responder.ok(json!({ "name": name }));
    })
    .with_text(|value| format!("removed profile {}", value.get("name").and_then(Value::as_str).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_split_into_plain_vault_and_profile_parts() {
        let mut profiles = BTreeMap::new();
        profiles.insert(
            "personal".to_string(),
            BTreeMap::from([("email".to_string(), "ada@example.com".to_string()), ("given-name".to_string(), "Ada".to_string())]),
        );
        let values =
            json!({ "password": "vault:c1/password", "Company": "AE", "phone": "profile:personal/tel", "mail": "profile:personal/email" });
        let plan = plan_values(values.as_object().unwrap(), profiles.get("personal"), &profiles);
        assert_eq!(plan.vault, vec![("password".to_string(), "vault:c1/password".to_string())]);
        assert_eq!(plan.plain.get("Company"), Some(&json!("AE")));
        assert_eq!(plan.plain.get("mail"), Some(&json!("ada@example.com")));
        assert_eq!(plan.plain.get("given-name"), Some(&json!("Ada")));
        assert_eq!(plan.from_profile, vec!["email".to_string(), "given-name".to_string()]);
        assert_eq!(plan.problems.len(), 1);
    }

    #[test]
    fn secret_profile_keys_are_refused() {
        assert!(is_secret_key("password"));
        assert!(is_secret_key("cc-number"));
        assert!(is_secret_key("card_cvc"));
        assert!(is_secret_key("Card number"));
        assert!(!is_secret_key("email"));
    }

    #[test]
    fn fill_reports_read_like_the_docs() {
        let result = json!({
            "fields": [
                { "key": "email", "ref": "@e5", "status": "filled" },
                { "key": "password", "ref": "@e8", "status": "filled", "vault": true },
                { "key": "fax", "status": "not_found" },
            ],
            "remainingRequired": ["@e10"],
            "next": "@e14",
        });
        assert_eq!(
            fill_lines(&result),
            vec!["filled   email    @e5", "filled   password @e8 (vault)", "not_found fax", "remaining required: @e10", "next: @e14"]
        );
        let field = json!({ "ref": "@e3", "type": "email", "label": "Email", "name": "email", "required": true, "value": "a@b.c" });
        assert_eq!(field_line(&field), "@e3 email \"Email\" name=email required =\"a@b.c\"");
    }
}
