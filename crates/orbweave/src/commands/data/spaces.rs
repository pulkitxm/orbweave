use orbweave_core::{AgentAccess, Folder, Node, Section, Space, new_id};
use orbweave_platform::App;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::{Spec, field, flag, invalid, text};
use crate::browser::Browser;
use crate::browser::tabs::OpenTab;
use crate::browser::windows;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::surfaces::policy;
use crate::error::{CommandError, ErrorCode, Failure};

const MAX_NAME: usize = 64;
const MAX_ICON: usize = 8;

fn summary_shape() -> Shape {
    Shape::object(vec![
        Field::required("space", "Space id", Shape::string()),
        Field::required("name", "Space name", Shape::string()),
        Field::required("icon", "Symbol or emoji shown for the Space", Shape::string()),
        Field::required("color", "Theme color as #rrggbb", Shape::string()),
        Field::optional("accent", "Accent color as #rrggbb", Shape::string()),
        Field::required("access", "Agent access level: full, read_only or off", Shape::one_of(AgentAccess::NAMES)),
        Field::required("ephemeral", "Whether the Space keeps nothing on disk", Shape::Bool),
        Field::required("active", "Whether this is the Space on screen", Shape::Bool),
        Field::required("tabs", "Number of the user's tabs in the Space", Shape::int_min(0)),
    ])
}

fn space_param() -> Field {
    Field::required("space", "Space id or name", Shape::string())
}

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: "spaces.list",
                title: "List Spaces",
                summary: "List the Spaces with their ids, themes, agent access and tab counts",
                when_to_use: "Use to find a Space id or to see which Spaces an agent may use; Spaces with access off are hidden from agents",
                group: "spaces",
                cli: &["spaces", "list"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![Field::required("spaces", "Spaces in sidebar order", Shape::array(summary_shape()))]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "List every Space", args: "{}", cli: "spaces list" }],
            }
            .build(),
            list,
        )
        .with_text(list_lines),
        Command::new(
            Spec {
                id: "space.create",
                title: "Create Space",
                summary: "Create a Space with its own logins and site data",
                when_to_use: "Use for a separate login context; agents get an ephemeral Space unless they ask otherwise",
                group: "space",
                cli: &["space", "create"],
                positionals: &["name"],
                params: vec![
                    Field::optional("name", "Name of the new Space; a free name such as Space 3 is picked without one", Shape::text(1, MAX_NAME)),
                    Field::optional("ephemeral", "Keep nothing on disk; defaults to true for agents", Shape::Bool),
                    Field::optional("icon", "Symbol or emoji for the Space", Shape::text(0, MAX_ICON)),
                    Field::optional("color", "Theme color as #rrggbb", Shape::string()),
                    Field::optional("accent", "Accent color as #rrggbb", Shape::string()),
                    Field::optional("from", "Copy the theme, pinned tabs and folders of this Space", Shape::string()),
                    Field::optional("switch", "Show the new Space right away", Shape::Bool).with_default(json!(false)),
                ],
                output: summary_shape(),
                permission: Permission::Manage,
                effects: Effects::WRITE,
                examples: &[
                    Example { summary: "Create a Space", args: r#"{"name":"Research"}"#, cli: "space create Research" },
                    Example {
                        summary: "Create a throwaway Space",
                        args: r#"{"name":"scratch","ephemeral":true}"#,
                        cli: "space create scratch --ephemeral",
                    },
                ],
            }
            .build(),
            create,
        )
        .with_text(summary_line),
        Command::new(
            Spec {
                id: "space.delete",
                title: "Delete Space",
                summary: "Close a Space's tabs, delete it and clear its website data store",
                when_to_use: "Use to remove a Space; agents may delete only ephemeral Spaces they created, anything else needs approval",
                group: "space",
                cli: &["space", "delete"],
                positionals: &["space"],
                params: vec![space_param()],
                output: Shape::object(vec![
                    Field::required("deleted", "Id of the deleted Space", Shape::string()),
                    Field::required("closed", "Tabs that were closed", Shape::array(Shape::string())),
                    Field::required("storeCleared", "Whether the website data store was emptied", Shape::Bool),
                ]),
                permission: Permission::Manage,
                effects: Effects { destructive: true, ..Effects::WRITE },
                examples: &[Example { summary: "Delete a Space", args: r#"{"space":"scratch"}"#, cli: "space delete scratch" }],
            }
            .build(),
            delete,
        )
        .with_text(|value| format!("ok deleted {}", field(value, "deleted"))),
        Command::new(
            Spec {
                id: "space.set",
                title: "Change Space",
                summary: "Rename a Space or change its icon, color or accent",
                when_to_use: "Use to rename or retheme a Space so it is easy to tell apart",
                group: "space",
                cli: &["space", "set"],
                positionals: &["space"],
                params: vec![
                    space_param(),
                    Field::optional("name", "New name", Shape::text(1, MAX_NAME)),
                    Field::optional("icon", "Symbol or emoji", Shape::text(0, MAX_ICON)),
                    Field::optional("color", "Theme color as #rrggbb", Shape::string()),
                    Field::optional("accent", "Accent color as #rrggbb", Shape::string()),
                ],
                output: summary_shape(),
                permission: Permission::Manage,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[
                    Example {
                        summary: "Retheme a Space",
                        args: "{\"space\":\"work\",\"color\":\"#2f9e8f\",\"accent\":\"#5ab0f0\"}",
                        cli: "space set work --color #2f9e8f --accent #5ab0f0",
                    },
                    Example {
                        summary: "Rename a Space",
                        args: r#"{"space":"research","name":"Reading"}"#,
                        cli: "space set research --name Reading",
                    },
                ],
            }
            .build(),
            set,
        )
        .with_text(summary_line),
        Command::new(
            Spec {
                id: "space.switch",
                title: "Switch Space",
                summary: "Show another Space in the window",
                when_to_use: "Use when the person asks to go to a Space; it changes what the user sees",
                group: "space",
                cli: &["space", "switch"],
                positionals: &["space"],
                params: vec![space_param()],
                output: summary_shape(),
                permission: Permission::Manage,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[Example { summary: "Switch to Work", args: r#"{"space":"work"}"#, cli: "space switch work" }],
            }
            .build(),
            switch,
        )
        .with_text(summary_line),
        Command::new(
            Spec {
                id: "space.next",
                title: "Next Space",
                summary: "Show the next Space in sidebar order, wrapping around",
                when_to_use: "Use for the keyboard and swipe gesture that moves one Space to the right",
                group: "space",
                cli: &["space", "next"],
                positionals: &[],
                params: vec![],
                output: summary_shape(),
                permission: Permission::Manage,
                effects: Effects::WRITE,
                examples: &[Example { summary: "Go to the next Space", args: "{}", cli: "space next" }],
            }
            .build(),
            next,
        )
        .with_text(summary_line),
        Command::new(
            Spec {
                id: "space.previous",
                title: "Previous Space",
                summary: "Show the previous Space in sidebar order, wrapping around",
                when_to_use: "Use for the keyboard and swipe gesture that moves one Space to the left",
                group: "space",
                cli: &["space", "previous"],
                positionals: &[],
                params: vec![],
                output: summary_shape(),
                permission: Permission::Manage,
                effects: Effects::WRITE,
                examples: &[Example { summary: "Go to the previous Space", args: "{}", cli: "space previous" }],
            }
            .build(),
            previous,
        )
        .with_text(summary_line),
        Command::new(
            Spec {
                id: "space.reorder",
                title: "Move Space",
                summary: "Move a Space to another position in the Space switcher",
                when_to_use: "Use when the person wants a Space earlier or later in the switcher; positions start at 0",
                group: "space",
                cli: &["space", "reorder"],
                positionals: &["space", "index"],
                params: vec![space_param(), Field::required("index", "New position, starting at 0", Shape::int_min(0))],
                output: Shape::object(vec![Field::required("order", "Space ids in their new order", Shape::array(Shape::string()))]),
                permission: Permission::Manage,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[Example { summary: "Make Work the first Space", args: r#"{"space":"work","index":0}"#, cli: "space reorder work 0" }],
            }
            .build(),
            reorder,
        )
        .with_text(|value| {
            let order: Vec<&str> =
                value.get("order").and_then(Value::as_array).map(|ids| ids.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            format!("ok order {}", order.join(" "))
        }),
        Command::new(
            Spec {
                id: "space.access",
                title: "Set agent access",
                summary: "Set what agents may do in a Space: full, read_only or off",
                when_to_use: "Use from your own terminal or the Space settings; agents can never change their own access",
                group: "space",
                cli: &["space", "access"],
                positionals: &["space", "level"],
                params: vec![space_param(), Field::required("level", "Access level for agents", Shape::one_of(AgentAccess::NAMES))],
                output: summary_shape(),
                permission: Permission::Admin,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[
                    Example { summary: "Hide a Space from agents", args: r#"{"space":"banking","level":"off"}"#, cli: "space access banking off" },
                    Example {
                        summary: "Let agents only read a Space",
                        args: r#"{"space":"research","level":"read_only"}"#,
                        cli: "space access research read_only",
                    },
                ],
            }
            .build(),
            access,
        )
        .with_text(summary_line),
    ]
}

pub fn valid_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn configured_access(browser: &Browser, space: &Space) -> AgentAccess {
    space.policy.agent_access.unwrap_or(browser.settings.agents.default_access)
}

fn visible_access(browser: &Browser, caller: &Caller, space: &Space) -> AgentAccess {
    if caller.is_agent() {
        policy::access(&browser.state, &browser.settings.agents, Some(&space.id))
    } else {
        configured_access(browser, space)
    }
}

pub fn describe(browser: &Browser, caller: &Caller, space: &Space) -> Value {
    json!({
        "space": space.id,
        "name": space.name,
        "icon": space.icon,
        "color": space.theme.color,
        "accent": space.theme.accent,
        "access": visible_access(browser, caller, space).as_str(),
        "ephemeral": space.ephemeral,
        "active": browser.state.active_space == space.id,
        "tabs": space.tabs().iter().filter(|tab| !tab.background).count(),
    })
}

fn describe_id(browser: &Browser, caller: &Caller, id: &str) -> Value {
    browser.state.space(id).map(|space| describe(browser, caller, space)).unwrap_or(Value::Null)
}

pub fn listed(browser: &Browser, caller: &Caller) -> Vec<Value> {
    browser
        .state
        .spaces
        .iter()
        .filter(|space| !caller.is_agent() || visible_access(browser, caller, space) != AgentAccess::Off)
        .map(|space| describe(browser, caller, space))
        .collect()
}

fn list(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    responder.ok(json!({ "spaces": listed(ctx.browser, ctx.caller) }));
}

fn find(browser: &Browser, caller: &Caller, name: &str) -> Result<String, CommandError> {
    let missing = || CommandError::not_found(format!("no Space named {name}")).with_hint("spaces_list");
    let space = browser.state.space(name).ok_or_else(missing)?;
    if caller.is_agent() && visible_access(browser, caller, space) == AgentAccess::Off {
        return Err(missing());
    }
    Ok(space.id.clone())
}

fn theme_arguments(args: &Value) -> Result<(Option<String>, Option<String>), Failure> {
    let color = text(args, "color").map(str::to_owned);
    let accent = text(args, "accent").map(str::to_owned);
    for value in [&color, &accent].into_iter().flatten() {
        if !valid_color(value) {
            return Err(invalid(format!("{value:?} is not a color like #2f9e8f")));
        }
    }
    Ok((color, accent))
}

fn name_taken(browser: &Browser, name: &str, except: Option<&str>) -> bool {
    browser.state.spaces.iter().any(|space| Some(space.id.as_str()) != except && space.name.eq_ignore_ascii_case(name))
}

fn free_name(spaces: &[Space], ephemeral: bool) -> String {
    let (base, first) = if ephemeral { ("Private", 1) } else { ("Space", spaces.len() + 1) };
    (first..)
        .map(|number| if ephemeral && number == 1 { base.to_owned() } else { format!("{base} {number}") })
        .find(|name| !spaces.iter().any(|space| space.name.eq_ignore_ascii_case(name)))
        .unwrap_or_else(|| base.to_owned())
}

fn copy_nodes(browser: &mut Browser, nodes: &[Node]) -> Vec<Node> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Tab(tab) if tab.background || tab.owner.is_some() => None,
            Node::Tab(tab) => {
                let mut copy = tab.clone();
                copy.id = browser.tabs.next_id();
                copy.owner = None;
                Some(Node::Tab(copy))
            }
            Node::Folder(folder) => {
                let children = copy_nodes(browser, &folder.children);
                Some(Node::Folder(Folder { id: new_id("f"), children, ..folder.clone() }))
            }
        })
        .collect()
}

fn create(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let ephemeral = flag(&args, "ephemeral").unwrap_or(ctx.caller.is_agent());
    let name = match text(&args, "name").map(str::trim) {
        Some("") => return responder.send(Err(invalid("a Space needs a name"))),
        Some(name) => name.to_owned(),
        None => free_name(&ctx.browser.state.spaces, ephemeral),
    };
    if name_taken(ctx.browser, &name, None) {
        return responder.send(Err(invalid(format!("a Space named {name} already exists"))));
    }
    let (color, accent) = match theme_arguments(&args) {
        Ok(theme) => theme,
        Err(failure) => return responder.send(Err(failure)),
    };
    let template = match text(&args, "from") {
        Some(from) => match find(ctx.browser, ctx.caller, from) {
            Ok(id) => ctx.browser.state.space(&id).cloned(),
            Err(error) => return responder.fail(error),
        },
        None => None,
    };
    let id = ctx.browser.state.add_space(&name, text(&args, "icon").unwrap_or_default());
    let pinned = template.as_ref().map(|template| copy_nodes(ctx.browser, &template.pinned)).unwrap_or_default();
    if let Some(space) = ctx.browser.state.space_mut(&id) {
        space.ephemeral = ephemeral;
        space.policy.created_by = ctx.caller.agent_id().map(str::to_owned);
        if let Some(template) = &template {
            space.theme = template.theme.clone();
            space.pinned = pinned;
            if space.icon.is_empty() {
                space.icon = template.icon.clone();
            }
        }
        if let Some(color) = color {
            space.theme.color = color;
        }
        if accent.is_some() {
            space.theme.accent = accent;
        }
    }
    ctx.browser.events.emit("space.created", json!({ "space": id, "ephemeral": ephemeral }));
    if flag(&args, "switch") == Some(true) {
        if ephemeral && !ctx.caller.is_agent() {
            let url = windows::initial_url(ctx.browser);
            let request = OpenTab { url, space: Some(id.clone()), background: false, owner: None, section: Some(Section::Today) };
            if let Err(error) = ctx.browser.open_tab_hidden(ctx.app, request) {
                return responder.fail(error);
            }
        }
        switch_to(ctx.browser, ctx.app, &id);
    }
    ctx.browser.changed();
    responder.ok(describe_id(ctx.browser, ctx.caller, &id));
}

fn may_delete(caller: &Caller, space: &Space) -> Result<(), CommandError> {
    match caller.agent_id() {
        None => Ok(()),
        Some(agent) if space.ephemeral && space.policy.created_by.as_deref() == Some(agent) => Ok(()),
        Some(_) => {
            Err(CommandError::new(ErrorCode::ApprovalRequired, "agents may delete only ephemeral Spaces they created")
                .with_hint("ask_human"))
        }
    }
}

fn delete(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = match find(ctx.browser, ctx.caller, text(&args, "space").unwrap_or_default()) {
        Ok(id) => id,
        Err(error) => return responder.fail(error),
    };
    let Some(space) = ctx.browser.state.space(&id).cloned() else {
        return responder.fail(CommandError::not_found("the Space is gone").with_hint("spaces_list"));
    };
    if let Err(error) = may_delete(ctx.caller, &space) {
        return responder.fail(error);
    }
    if ctx.browser.state.spaces.len() <= 1 {
        return responder.send(Err(invalid("the last Space cannot be deleted")));
    }
    let store = ctx.browser.space_store(&id);
    if ctx.browser.state.active_space == id {
        let position = ctx.browser.state.spaces.iter().position(|s| s.id == id).unwrap_or(0);
        let neighbour = if position + 1 < ctx.browser.state.spaces.len() { position + 1 } else { position.saturating_sub(1) };
        let neighbour = ctx.browser.state.spaces[neighbour].id.clone();
        switch_to(ctx.browser, ctx.app, &neighbour);
    }
    let closed: Vec<String> = space.tabs().iter().map(|tab| tab.id.clone()).collect();
    for tab in &closed {
        let _ = ctx.browser.close_tab(ctx.app, tab);
    }
    ctx.browser.state.closed.retain(|entry| entry.space_id != id);
    ctx.browser.state.remove_space(&id);
    crate::commands::browse::translate::clear(ctx.browser, &id);
    crate::commands::env::bounce::on_space_removed(ctx.browser);
    ctx.browser.events.emit("space.deleted", json!({ "space": id }));
    ctx.browser.changed();
    let answer = json!({ "deleted": id, "closed": closed });
    match store {
        Some(store) if !space.ephemeral => ctx.app.clear_store(
            store,
            Box::new(move |_app, cleared| {
                let mut answer = answer;
                answer["storeCleared"] = json!(cleared.is_ok());
                responder.ok(answer);
            }),
        ),
        _ => {
            let mut answer = answer;
            answer["storeCleared"] = json!(true);
            responder.ok(answer);
        }
    }
}

fn set(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = match find(ctx.browser, ctx.caller, text(&args, "space").unwrap_or_default()) {
        Ok(id) => id,
        Err(error) => return responder.fail(error),
    };
    let (color, accent) = match theme_arguments(&args) {
        Ok(theme) => theme,
        Err(failure) => return responder.send(Err(failure)),
    };
    let name = text(&args, "name").map(str::trim).map(str::to_owned);
    if name.as_deref() == Some("") {
        return responder.send(Err(invalid("a Space needs a name")));
    }
    if let Some(name) = &name
        && name_taken(ctx.browser, name, Some(&id))
    {
        return responder.send(Err(invalid(format!("a Space named {name} already exists"))));
    }
    if let Some(space) = ctx.browser.state.space_mut(&id) {
        if let Some(name) = name {
            space.name = name;
        }
        if let Some(icon) = args.get("icon").and_then(Value::as_str) {
            space.icon = icon.to_owned();
        }
        if let Some(color) = color {
            space.theme.color = color;
        }
        if accent.is_some() {
            space.theme.accent = accent;
        }
    }
    ctx.browser.events.emit("space.changed", json!({ "space": id }));
    ctx.browser.changed();
    responder.ok(describe_id(ctx.browser, ctx.caller, &id));
}

pub fn switch_to(browser: &mut Browser, app: &mut App, id: &str) {
    browser.state.active_space = id.to_owned();
    let shown = browser.state.space(id).and_then(|space| {
        let visible = |tab: &str| space.tab(tab).is_some_and(|entry| !entry.background);
        space
            .active_tab
            .clone()
            .filter(|tab| visible(tab))
            .or_else(|| space.tabs().into_iter().find(|tab| !tab.background && tab.owner.is_none()).map(|tab| tab.id.clone()))
    });
    match shown {
        Some(tab) => windows::show_tab(browser, app, &tab),
        None => {
            if let Some(window) = browser.windows.current_main().map(|window| window.id) {
                if let Some(entry) = browser.windows.by_id_mut(window) {
                    entry.active_tab = None;
                }
                windows::present(browser, app, window);
            }
        }
    }
    browser.state.active_space = id.to_owned();
    browser.events.emit("space.switched", json!({ "space": id }));
    browser.changed();
}

fn switch(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = match find(ctx.browser, ctx.caller, text(&args, "space").unwrap_or_default()) {
        Ok(id) => id,
        Err(error) => return responder.fail(error),
    };
    switch_to(ctx.browser, ctx.app, &id);
    responder.ok(describe_id(ctx.browser, ctx.caller, &id));
}

pub fn neighbour(ids: &[String], current: &str, step: isize) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let len = ids.len() as isize;
    let position = ids.iter().position(|id| id == current).unwrap_or(0) as isize;
    Some(ids[(position + step).rem_euclid(len) as usize].clone())
}

fn step(ctx: &mut Ctx<'_>, responder: Responder, by: isize) {
    let ids: Vec<String> = ctx
        .browser
        .state
        .spaces
        .iter()
        .filter(|space| !ctx.caller.is_agent() || visible_access(ctx.browser, ctx.caller, space) != AgentAccess::Off)
        .map(|space| space.id.clone())
        .collect();
    let current = ctx.browser.state.active().id.clone();
    let Some(id) = neighbour(&ids, &current, by) else {
        return responder.fail(CommandError::not_found("there is no Space to switch to").with_hint("space_create"));
    };
    switch_to(ctx.browser, ctx.app, &id);
    responder.ok(describe_id(ctx.browser, ctx.caller, &id));
}

fn next(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    step(ctx, responder, 1);
}

fn previous(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    step(ctx, responder, -1);
}

pub fn move_to(spaces: &mut Vec<Space>, id: &str, index: usize) -> bool {
    let Some(position) = spaces.iter().position(|space| space.id == id) else {
        return false;
    };
    let space = spaces.remove(position);
    let index = index.min(spaces.len());
    spaces.insert(index, space);
    true
}

fn reorder(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = match find(ctx.browser, ctx.caller, text(&args, "space").unwrap_or_default()) {
        Ok(id) => id,
        Err(error) => return responder.fail(error),
    };
    let index = args.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
    move_to(&mut ctx.browser.state.spaces, &id, index);
    ctx.browser.events.emit("space.reordered", json!({ "space": id, "index": index }));
    ctx.browser.changed();
    let order: Vec<&str> = ctx.browser.state.spaces.iter().map(|space| space.id.as_str()).collect();
    responder.ok(json!({ "order": order }));
}

fn access(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = match find(ctx.browser, ctx.caller, text(&args, "space").unwrap_or_default()) {
        Ok(id) => id,
        Err(error) => return responder.fail(error),
    };
    let Some(level) = text(&args, "level").and_then(AgentAccess::parse) else {
        return responder.send(Err(invalid("level must be full, read_only or off")));
    };
    if let Some(space) = ctx.browser.state.space_mut(&id) {
        space.policy.agent_access = Some(level);
    }
    ctx.browser.events.emit("space.access", json!({ "space": id, "access": level.as_str() }));
    ctx.browser.changed();
    responder.ok(describe_id(ctx.browser, ctx.caller, &id));
}

pub fn summary_line(value: &Value) -> String {
    let mut line = format!("{} {:?} {}", field(value, "space"), field(value, "name"), field(value, "access"));
    if value.get("ephemeral").and_then(Value::as_bool) == Some(true) {
        line.push_str(" ephemeral");
    }
    line
}

pub fn list_lines(value: &Value) -> String {
    let Some(spaces) = value.get("spaces").and_then(Value::as_array) else {
        return String::new();
    };
    spaces
        .iter()
        .map(|space| {
            let tabs = space.get("tabs").and_then(Value::as_u64).unwrap_or(0);
            let mut line = format!(
                "{:<10} {:<14} {:<9} {:>3} {}",
                field(space, "space"),
                format!("{:?}", field(space, "name")),
                field(space, "access"),
                tabs,
                if tabs == 1 { "tab" } else { "tabs" }
            );
            if space.get("ephemeral").and_then(Value::as_bool) == Some(true) {
                line.push_str("  ephemeral");
            }
            if space.get("active").and_then(Value::as_bool) == Some(true) {
                line.push_str("  (active)");
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Agent, Surface};

    fn agent(id: &str) -> Caller {
        Caller::Agent(Agent { id: id.into(), client: "cli".into(), connection: 1 })
    }

    #[test]
    fn a_space_without_a_name_gets_a_free_one() {
        let named = |names: &[&str]| -> Vec<Space> { names.iter().map(|name| Space::new(*name, "")).collect() };
        assert_eq!(free_name(&named(&["Personal", "Work"]), false), "Space 3");
        assert_eq!(free_name(&named(&["Work", "space 3"]), false), "Space 4");
        assert_eq!(free_name(&named(&["Personal"]), true), "Private");
        assert_eq!(free_name(&named(&["private", "Private 2"]), true), "Private 3");
    }

    #[test]
    fn colors_must_be_hex_triplets() {
        assert!(valid_color("#2f9e8f"));
        assert!(!valid_color("2f9e8f"));
        assert!(!valid_color("#2f9e8"));
        assert!(!valid_color("#2f9e8g"));
    }

    #[test]
    fn neighbours_wrap_around() {
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(neighbour(&ids, "a", 1).as_deref(), Some("b"));
        assert_eq!(neighbour(&ids, "c", 1).as_deref(), Some("a"));
        assert_eq!(neighbour(&ids, "a", -1).as_deref(), Some("c"));
        assert_eq!(neighbour(&ids, "missing", 1).as_deref(), Some("b"));
        assert_eq!(neighbour(&[], "a", 1), None);
    }

    #[test]
    fn reordering_clamps_the_index() {
        let mut spaces = vec![Space::new("A", ""), Space::new("B", ""), Space::new("C", "")];
        let first = spaces[0].id.clone();
        assert!(move_to(&mut spaces, &first, 10));
        assert_eq!(spaces[2].id, first);
        assert!(move_to(&mut spaces, &first, 0));
        assert_eq!(spaces[0].id, first);
        assert!(!move_to(&mut spaces, "nope", 0));
    }

    #[test]
    fn agents_delete_only_their_own_ephemeral_spaces() {
        let mut space = Space::new("scratch", "");
        space.ephemeral = true;
        space.policy.created_by = Some("codex".into());
        assert!(may_delete(&agent("codex"), &space).is_ok());
        assert_eq!(may_delete(&agent("claude-code"), &space).unwrap_err().code, ErrorCode::ApprovalRequired);
        space.ephemeral = false;
        assert_eq!(may_delete(&agent("codex"), &space).unwrap_err().code, ErrorCode::ApprovalRequired);
        assert!(may_delete(&Caller::Human(Surface::Terminal), &space).is_ok());
    }

    #[test]
    fn lines_follow_the_documented_layout() {
        let listed = json!({ "spaces": [
            { "space": "personal", "name": "Personal", "access": "full", "tabs": 12, "ephemeral": false, "active": true },
            { "space": "scratch", "name": "scratch", "access": "full", "tabs": 1, "ephemeral": true, "active": false },
        ]});
        let text = list_lines(&listed);
        assert!(text.starts_with("personal   \"Personal\"     full       12 tabs  (active)"), "{text}");
        assert!(text.ends_with("1 tab  ephemeral"), "{text}");
        let one = json!({ "space": "s1", "name": "Work", "access": "read_only", "ephemeral": false });
        assert_eq!(summary_line(&one), "s1 \"Work\" read_only");
    }
}
