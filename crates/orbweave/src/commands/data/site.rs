use orbweave_core::{Answers, KEPT_KINDS, Space, State, origin_named};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::{Spec, field, invalid, text};
use crate::command::{Command, Ctx, Responder};
use crate::commands::browse::util::readable_spaces;
use crate::error::{CommandError, Failure};

const COMMON_KINDS: &[&str] = &["camera", "microphone", "geolocation", "notifications"];
const ANSWERS: &[&str] = &["allow", "block", "ask"];
const PERMISSION_HELP: &str = "camera, microphone, geolocation, notifications or another; a wrong name lists them all";

pub fn space_flag() -> Field {
    Field::optional("space", "Space id or name; defaults to the active Space", Shape::string())
}

fn site_param() -> Field {
    Field::required(
        "site",
        "Exact site such as meet.example.com or https://meet.example.com:8443; answers belong to one scheme, host and port",
        Shape::string(),
    )
}

pub fn commands() -> Vec<Command> {
    vec![show(), list(), set(), reset()]
}

fn show() -> Command {
    let spec = Spec {
        id: "site.permissions",
        title: "Site permissions",
        summary: "Show the kept camera, microphone, location, notification and other answers for a site in a Space",
        when_to_use: "Use to explain why a site can or cannot use the camera or send notifications",
        group: "site",
        cli: &["site", "permissions"],
        positionals: &["site"],
        params: vec![site_param(), space_flag()],
        output: Shape::object(vec![
            Field::required("site", "Site origin", Shape::string()),
            Field::required("space", "Space id", Shape::string()),
            Field::required("permissions", "Answer per permission: allow, block or ask", Shape::map(Shape::string())),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        examples: &[Example {
            summary: "Show a site's permissions in Work",
            args: r#"{"site":"meet.example.com","space":"work"}"#,
            cli: "site permissions meet.example.com --space work",
        }],
    };
    Command::new(spec.build(), run_show).with_text(permission_lines)
}

fn list() -> Command {
    let spec = Spec {
        id: "site.permissions.list",
        title: "List site permissions",
        summary: "List every kept camera, microphone, location, notification and other answer with its site and Space",
        when_to_use: "Use to see which sites are allowed or blocked for good; sites that are not listed ask each time",
        group: "site",
        cli: &["site", "permissions", "list"],
        positionals: &[],
        params: vec![Field::optional("space", "Only this Space; defaults to every Space you can read", Shape::string())],
        output: Shape::object(vec![Field::required(
            "answers",
            "Kept answers, by Space and site",
            Shape::array(Shape::object(vec![
                Field::required("site", "Site origin", Shape::string()),
                Field::required("space", "Space id", Shape::string()),
                Field::required("permission", "What the site asked for", Shape::string()),
                Field::required("answer", "allow or block", Shape::string()),
            ])),
        )]),
        permission: Permission::Read,
        effects: Effects::READ,
        examples: &[Example { summary: "List every kept answer", args: "{}", cli: "site permissions list" }],
    };
    Command::new(spec.build(), run_list).with_text(|value| {
        let answers = value.get("answers").and_then(Value::as_array).cloned().unwrap_or_default();
        let line = |entry: &Value| {
            let [site, space, permission, answer] = ["site", "space", "permission", "answer"].map(|key| field(entry, key).to_owned());
            format!("{answer:<6}{permission:<22}{site} in {space}")
        };
        answers.iter().map(line).collect::<Vec<_>>().join("\n")
    })
}

fn set() -> Command {
    let spec = Spec {
        id: "site.permissions.set",
        title: "Set a site permission",
        summary: "Allow a site every time, block it or let it ask again, for one permission in one Space",
        when_to_use: "Use when the person wants a site to stop asking for the camera, microphone, location or notifications; it never applies to agent tabs, which use permission_set",
        group: "site",
        cli: &["site", "permissions", "set"],
        positionals: &["site"],
        params: vec![
            site_param(),
            Field::required("permission", PERMISSION_HELP, Shape::string()),
            Field::required("answer", "allow every time, block, or ask each time", Shape::one_of(ANSWERS)),
            space_flag(),
        ],
        output: Shape::object(vec![
            Field::required("site", "Site origin", Shape::string()),
            Field::required("space", "Space id", Shape::string()),
            Field::required("permission", "What was changed", Shape::string()),
            Field::required("answer", "The answer from now on", Shape::string()),
        ]),
        permission: Permission::Sensitive,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        examples: &[Example {
            summary: "Always allow the camera for a site",
            args: r#"{"site":"meet.example.com","permission":"camera","answer":"allow"}"#,
            cli: "site permissions set meet.example.com --permission camera --answer allow",
        }],
    };
    Command::new(spec.build(), run_set)
        .with_text(|value| format!("ok {} {} for {}", field(value, "answer"), field(value, "permission"), field(value, "site")))
}

fn reset() -> Command {
    let spec = Spec {
        id: "site.permissions.reset",
        title: "Reset site permissions",
        summary: "Forget the kept permission answers of a site in a Space so it asks again",
        when_to_use: "Use when the person wants a site to ask again for the camera, microphone, location or notifications",
        group: "site",
        cli: &["site", "permissions", "reset"],
        positionals: &["site"],
        params: vec![
            site_param(),
            Field::optional("permission", "Only this one; defaults to every answer of the site", Shape::string()),
            space_flag(),
        ],
        output: Shape::object(vec![
            Field::required("site", "Site origin", Shape::string()),
            Field::required("space", "Space id", Shape::string()),
            Field::required("removed", "Number of answers forgotten", Shape::int_min(0)),
        ]),
        permission: Permission::Sensitive,
        effects: Effects { idempotent: true, destructive: true, ..Effects::WRITE },
        examples: &[Example {
            summary: "Reset a site in Work",
            args: r#"{"site":"meet.example.com","space":"work"}"#,
            cli: "site permissions reset meet.example.com --space work",
        }],
    };
    Command::new(spec.build(), run_reset).with_text(|value| format!("ok reset {} in {}", field(value, "site"), field(value, "space")))
}

pub fn effective_permission(spec: &CommandSpec, state: &State, space: Option<&str>) -> Permission {
    let ephemeral = space.and_then(|id| state.space(id)).is_some_and(|space| space.ephemeral);
    match spec.id {
        "site.data.clear" | "data.clear" if ephemeral => Permission::Manage,
        _ => spec.permission,
    }
}

fn word(allow: bool) -> &'static str {
    if allow { "allow" } else { "block" }
}

pub fn decisions(answers: &Answers) -> Map<String, Value> {
    let asks = COMMON_KINDS.iter().map(|kind| ((*kind).to_owned(), json!("ask")));
    asks.chain(answers.iter().map(|(kind, allow)| (kind.clone(), json!(word(*allow))))).collect()
}

pub fn listed(space: &Space) -> Vec<Value> {
    space
        .kept_answers()
        .into_iter()
        .flat_map(|(site, answers)| {
            let space = space.id.clone();
            answers
                .into_iter()
                .map(move |(permission, allow)| json!({ "site": site, "space": space, "permission": permission, "answer": word(allow) }))
        })
        .collect()
}

fn target(ctx: &Ctx<'_>, args: &Value) -> Result<(String, String), Failure> {
    let site = text(args, "site").unwrap_or_default();
    let origin = origin_named(site).ok_or_else(|| invalid("answers are kept only for a secure site such as https://example.com"))?;
    let space = ctx.browser.resolve_space(text(args, "space")).map_err(Failure::Command)?;
    Ok((origin, space))
}

fn named_permission(args: &Value) -> Result<Option<String>, Failure> {
    match text(args, "permission") {
        Some(name) if !KEPT_KINDS.contains(&name) => Err(invalid(format!("{name:?} is not one of {}", KEPT_KINDS.join(", ")))),
        name => Ok(name.map(str::to_owned)),
    }
}

fn run_show(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (site, space) = match target(ctx, &args) {
        Ok(found) => found,
        Err(failure) => return responder.send(Err(failure)),
    };
    let answers = ctx.browser.state.space(&space).map(|entry| entry.permissions_of(&site)).unwrap_or_default();
    responder.ok(json!({ "site": site, "space": space, "permissions": decisions(&answers) }));
}

fn run_list(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let spaces = match text(&args, "space") {
        Some(name) => match ctx.browser.resolve_space(Some(name)) {
            Ok(space) => vec![space],
            Err(error) => return responder.fail(error),
        },
        None => readable_spaces(ctx.browser, ctx.caller),
    };
    let answers: Vec<Value> = spaces.iter().filter_map(|id| ctx.browser.state.space(id)).flat_map(listed).collect();
    responder.ok(json!({ "answers": answers }));
}

fn run_set(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (site, space) = match target(ctx, &args) {
        Ok(found) => found,
        Err(failure) => return responder.send(Err(failure)),
    };
    let permission = match named_permission(&args) {
        Ok(permission) => permission.unwrap_or_default(),
        Err(failure) => return responder.send(Err(failure)),
    };
    let answer = text(&args, "answer").unwrap_or("ask");
    let Some(entry) = ctx.browser.state.space_mut(&space) else {
        return responder.fail(CommandError::not_found("the Space is gone").with_hint("spaces_list"));
    };
    if entry.ephemeral {
        return responder.fail(CommandError::denied("a private Space keeps no answers").with_hint("spaces_list"));
    }
    if answer == "ask" {
        entry.forget_answers(&site, Some(&permission));
    } else {
        entry.remember_permission(&site, &permission, answer == "allow");
    }
    ctx.browser.changed();
    responder.ok(json!({ "site": site, "space": space, "permission": permission, "answer": answer }));
}

fn run_reset(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (site, space) = match target(ctx, &args) {
        Ok(found) => found,
        Err(failure) => return responder.send(Err(failure)),
    };
    let permission = match named_permission(&args) {
        Ok(permission) => permission,
        Err(failure) => return responder.send(Err(failure)),
    };
    let removed = ctx.browser.state.space_mut(&space).map_or(0, |entry| entry.forget_answers(&site, permission.as_deref()));
    ctx.browser.changed();
    responder.ok(json!({ "site": site, "space": space, "removed": removed }));
}

pub fn permission_lines(value: &Value) -> String {
    let Some(entries) = value.get("permissions").and_then(Value::as_object) else {
        return String::new();
    };
    entries.iter().map(|(kind, decision)| format!("{kind:<22}{}", decision.as_str().unwrap_or_default())).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEET: &str = "https://meet.example.com";

    #[test]
    fn permissions_list_the_common_kinds_with_ask_as_the_default() {
        let mut space = Space::new("Work", "");
        space.remember_permission(MEET, "camera", true);
        space.remember_permission(MEET, "midi-sysex", false);
        let shown = decisions(&space.permissions_of(MEET));
        assert_eq!(shown["camera"], "allow");
        assert_eq!(shown["geolocation"], "ask");
        assert_eq!(shown["midi-sysex"], "block");
        assert!(!shown.contains_key("autoplay"));
        let text = permission_lines(&json!({ "permissions": shown }));
        assert!(text.contains("camera                allow") && text.contains("notifications         ask"), "{text}");
    }

    #[test]
    fn every_kept_answer_is_listed_with_its_site_and_space() {
        let mut space = Space::new("Work", "");
        space.remember_permission(MEET, "camera_and_microphone", true);
        space.remember_permission("https://map.example.com", "geolocation", false);
        let all = listed(&space);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], json!({ "site": "https://map.example.com", "space": space.id, "permission": "geolocation", "answer": "block" }));
    }

    #[test]
    fn a_change_of_an_answer_is_a_sensitive_action_and_reading_is_not() {
        let class = |id: &str| commands().into_iter().find(|command| command.spec.id == id).map(|command| command.spec.permission);
        assert_eq!(class("site.permissions.set"), Some(Permission::Sensitive));
        assert_eq!(class("site.permissions.reset"), Some(Permission::Sensitive));
        assert_eq!(class("site.permissions"), Some(Permission::Read));
        assert_eq!(class("site.permissions.list"), Some(Permission::Read));
    }

    #[test]
    fn clearing_an_ephemeral_space_needs_no_approval() {
        let mut state = State::default();
        let scratch = state.add_space("scratch", "");
        state.space_mut(&scratch).unwrap().ephemeral = true;
        let home = state.spaces[0].id.clone();
        for command in crate::commands::data::clear::commands().into_iter().filter(|command| command.spec.id.ends_with("data.clear")) {
            assert_eq!(effective_permission(&command.spec, &state, Some(&scratch)), Permission::Manage);
            assert_eq!(effective_permission(&command.spec, &state, Some(&home)), Permission::Sensitive);
        }
    }
}
