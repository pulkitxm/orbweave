use orbweave_core::{State, site_key};
use orbweave_platform::slices::data::SiteData;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::{Spec, field, invalid, list, text};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, Failure};

pub const PERMISSION_KINDS: &[&str] = &["camera", "microphone", "location", "notifications", "clipboard"];
pub const CLEARABLE: &[&str] = &["cookies", "storage", "cache", "permissions"];

fn space_flag() -> Field {
    Field::optional("space", "Space id or name; defaults to the active Space", Shape::string())
}

fn types_flag() -> Field {
    Field::optional("types", "What to clear: cookies, storage, cache, permissions; defaults to all", Shape::array(Shape::string()))
}

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: "site.permissions",
                title: "Site permissions",
                summary: "Show the remembered camera, microphone, location and other decisions for a site in a Space",
                when_to_use: "Use to explain why a site can or cannot use the camera or send notifications",
                group: "site",
                cli: &["site", "permissions"],
                positionals: &["site"],
                params: vec![Field::required("site", "Site host or URL such as meet.example.com", Shape::string()), space_flag()],
                output: Shape::object(vec![
                    Field::required("site", "Site host", Shape::string()),
                    Field::required("space", "Space id", Shape::string()),
                    Field::required("permissions", "Decision per permission: allow, block or ask", Shape::map(Shape::string())),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example {
                    summary: "Show a site's permissions in Work",
                    args: r#"{"site":"meet.example.com","space":"work"}"#,
                    cli: "site permissions meet.example.com --space work",
                }],
            }
            .build(),
            permissions,
        )
        .with_text(permission_lines),
        Command::new(
            Spec {
                id: "site.permissions.reset",
                title: "Reset site permissions",
                summary: "Forget every permission decision for a site in a Space so it asks again",
                when_to_use: "Use when the person wants a site to ask again for the camera, microphone or notifications",
                group: "site",
                cli: &["site", "permissions", "reset"],
                positionals: &["site"],
                params: vec![Field::required("site", "Site host or URL", Shape::string()), space_flag()],
                output: Shape::object(vec![
                    Field::required("site", "Site host", Shape::string()),
                    Field::required("space", "Space id", Shape::string()),
                    Field::required("removed", "Number of decisions forgotten", Shape::int_min(0)),
                ]),
                permission: Permission::Admin,
                effects: Effects { idempotent: true, destructive: true, ..Effects::WRITE },
                examples: &[Example {
                    summary: "Reset a site in Work",
                    args: r#"{"site":"meet.example.com","space":"work"}"#,
                    cli: "site permissions reset meet.example.com --space work",
                }],
            }
            .build(),
            reset_permissions,
        )
        .with_text(|value| format!("ok reset {} in {}", field(value, "site"), field(value, "space"))),
        Command::new(
            Spec {
                id: "data.clear",
                title: "Clear Space data",
                summary: "Clear cookies, storage, cache or site permissions of a whole Space",
                when_to_use: "Use when the person wants to be signed out everywhere in one Space; it cannot be undone",
                group: "data",
                cli: &["data", "clear"],
                positionals: &[],
                params: vec![space_flag(), types_flag()],
                output: clear_shape(),
                permission: Permission::Sensitive,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[Example {
                    summary: "Clear cookies and storage of a Space",
                    args: r#"{"space":"research","types":["cookies,storage"]}"#,
                    cli: "data clear --space research --types cookies,storage",
                }],
            }
            .build(),
            clear_space,
        )
        .with_text(clear_line),
        Command::new(
            Spec {
                id: "site.data.clear",
                title: "Clear site data",
                summary: "Forget one site's cookies, storage, cache and permissions in a Space",
                when_to_use: "Use to sign out of one site or reset a broken site without touching other sites",
                group: "site",
                cli: &["site", "data", "clear"],
                positionals: &["origin"],
                params: vec![
                    Field::required("origin", "Site host or URL such as example.com", Shape::string()),
                    space_flag(),
                    types_flag(),
                ],
                output: clear_shape(),
                permission: Permission::Sensitive,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[
                    Example { summary: "Forget a site", args: r#"{"origin":"example.com"}"#, cli: "site data clear example.com" },
                    Example {
                        summary: "Clear only a site's cookies",
                        args: r#"{"origin":"example.com","types":["cookies"]}"#,
                        cli: "site data clear example.com --types cookies",
                    },
                ],
            }
            .build(),
            clear_site,
        )
        .with_text(clear_line),
    ]
}

fn clear_shape() -> Shape {
    Shape::object(vec![
        Field::required("space", "Space id", Shape::string()),
        Field::required("types", "Kinds of data cleared", Shape::array(Shape::string())),
        Field::required("sites", "Sites whose data was removed", Shape::array(Shape::string())),
        Field::required("permissions", "Number of permission decisions forgotten", Shape::int_min(0)),
    ])
}

pub fn effective_permission(spec: &CommandSpec, state: &State, space: Option<&str>) -> Permission {
    let ephemeral = space.and_then(|id| state.space(id)).is_some_and(|space| space.ephemeral);
    match spec.id {
        "site.data.clear" | "data.clear" if ephemeral => Permission::Manage,
        _ => spec.permission,
    }
}

pub fn parse_types(names: &[String]) -> Result<(Vec<SiteData>, bool), Failure> {
    if names.is_empty() {
        return Ok((SiteData::ALL.to_vec(), true));
    }
    let mut kinds = Vec::new();
    let mut permissions = false;
    for name in names {
        match name.as_str() {
            "permissions" => permissions = true,
            other => match SiteData::parse(other) {
                Some(kind) if !kinds.contains(&kind) => kinds.push(kind),
                Some(_) => {}
                None => return Err(invalid(format!("{other:?} is not one of {}", CLEARABLE.join(", ")))),
            },
        }
    }
    Ok((kinds, permissions))
}

pub fn decisions(policy: &orbweave_core::SpacePolicy, site: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for kind in PERMISSION_KINDS {
        let decision = policy.decision(site, kind).map_or("ask", |d| d.as_str());
        out.insert((*kind).to_owned(), json!(decision));
    }
    if let Some(extra) = policy.site_permissions.get(&site_key(site)) {
        for (kind, decision) in extra {
            out.insert(kind.clone(), json!(decision.as_str()));
        }
    }
    out
}

fn permissions(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let site = site_key(text(&args, "site").unwrap_or_default());
    if site.is_empty() {
        return responder.send(Err(invalid("site must be a host such as example.com")));
    }
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let Some(entry) = ctx.browser.state.space(&space) else {
        return responder.fail(CommandError::not_found("the Space is gone").with_hint("spaces_list"));
    };
    responder.ok(json!({ "site": site, "space": space, "permissions": decisions(&entry.policy, &site) }));
}

fn reset_permissions(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let site = site_key(text(&args, "site").unwrap_or_default());
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let removed = ctx.browser.state.space_mut(&space).map_or(0, |entry| entry.policy.forget(&site));
    ctx.browser.changed();
    responder.ok(json!({ "site": site, "space": space, "removed": removed }));
}

fn clear(ctx: &mut Ctx<'_>, args: &Value, site: Option<String>, responder: Responder) {
    let (kinds, permissions) = match parse_types(&list(args, "types")) {
        Ok(parsed) => parsed,
        Err(failure) => return responder.send(Err(failure)),
    };
    let space = match ctx.browser.resolve_space(text(args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let mut forgotten = 0;
    if permissions && let Some(entry) = ctx.browser.state.space_mut(&space) {
        forgotten = match &site {
            Some(site) => entry.policy.forget(site),
            None => {
                let count = entry.policy.site_permissions.values().map(|kinds| kinds.len()).sum();
                entry.policy.site_permissions.clear();
                count
            }
        };
        ctx.browser.changed();
    }
    let mut names: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
    if permissions {
        names.push("permissions");
    }
    let answer = json!({ "space": space, "types": names, "sites": [], "permissions": forgotten });
    let Some(store) = ctx.browser.space_store(&space) else {
        return responder.fail(CommandError::not_found("the Space is gone").with_hint("spaces_list"));
    };
    if kinds.is_empty() {
        return responder.ok(answer);
    }
    let sites = site.into_iter().collect();
    crate::commands::browse::translate::clear(ctx.browser, &space);
    ctx.browser.events.emit("data.cleared", answer.clone());
    ctx.app.clear_site_data(
        store,
        sites,
        kinds,
        Box::new(move |_app, cleared| match cleared {
            Ok(sites) => {
                let mut answer = answer;
                answer["sites"] = json!(sites);
                responder.ok(answer);
            }
            Err(message) => responder.fail(CommandError::unsupported(message).with_hint("capabilities")),
        }),
    );
}

fn clear_space(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    clear(ctx, &args, None, responder);
}

fn clear_site(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let site = site_key(text(&args, "origin").unwrap_or_default());
    if site.is_empty() {
        return responder.send(Err(invalid("origin must be a host such as example.com")));
    }
    clear(ctx, &args, Some(site), responder);
}

pub fn permission_lines(value: &Value) -> String {
    let Some(entries) = value.get("permissions").and_then(Value::as_object) else {
        return String::new();
    };
    entries.iter().map(|(kind, decision)| format!("{kind:<12}{}", decision.as_str().unwrap_or_default())).collect::<Vec<_>>().join("\n")
}

pub fn clear_line(value: &Value) -> String {
    let types: Vec<&str> =
        value.get("types").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let sites = value.get("sites").and_then(Value::as_array).map_or(0, Vec::len);
    format!("ok cleared {} in {} ({} sites)", types.join(","), field(value, "space"), sites)
}

#[cfg(test)]
mod tests {
    use orbweave_core::{PermissionDecision, SpacePolicy};

    use super::*;

    #[test]
    fn types_default_to_everything_and_reject_unknown_names() {
        let (kinds, permissions) = parse_types(&[]).unwrap();
        assert_eq!(kinds, SiteData::ALL.to_vec());
        assert!(permissions);
        let (kinds, permissions) = parse_types(&["cookies".into(), "cookies".into(), "storage".into()]).unwrap();
        assert_eq!(kinds, vec![SiteData::Cookies, SiteData::Storage]);
        assert!(!permissions);
        let (kinds, permissions) = parse_types(&["permissions".into()]).unwrap();
        assert!(kinds.is_empty() && permissions);
        assert!(parse_types(&["history".into()]).is_err());
    }

    #[test]
    fn permissions_list_every_kind_with_ask_as_the_default() {
        let mut policy = SpacePolicy::default();
        policy.remember("meet.example.com", "camera", PermissionDecision::Allow);
        policy.remember("meet.example.com", "midi", PermissionDecision::Block);
        let listed = decisions(&policy, "https://meet.example.com/room");
        assert_eq!(listed["camera"], "allow");
        assert_eq!(listed["location"], "ask");
        assert_eq!(listed["midi"], "block");
        let text = permission_lines(&json!({ "permissions": listed }));
        assert!(text.contains("camera      allow"), "{text}");
    }

    #[test]
    fn clearing_an_ephemeral_space_needs_no_approval() {
        let mut state = State::default();
        let scratch = state.add_space("scratch", "");
        state.space_mut(&scratch).unwrap().ephemeral = true;
        let home = state.spaces[0].id.clone();
        for command in commands().into_iter().filter(|command| command.spec.id.ends_with("data.clear")) {
            assert_eq!(effective_permission(&command.spec, &state, Some(&scratch)), Permission::Manage);
            assert_eq!(effective_permission(&command.spec, &state, Some(&home)), Permission::Sensitive);
        }
        let reset = commands().into_iter().find(|command| command.spec.id == "site.permissions.reset").unwrap();
        assert_eq!(effective_permission(&reset.spec, &state, Some(&scratch)), Permission::Admin);
    }

    #[test]
    fn clear_lines_name_the_space_and_kinds() {
        let value = json!({ "space": "s1", "types": ["cookies", "storage"], "sites": ["a.test"], "permissions": 0 });
        assert_eq!(clear_line(&value), "ok cleared cookies,storage in s1 (1 sites)");
    }
}
