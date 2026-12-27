use orbweave_core::{Node, Section};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{current_tab, flag, spec, text};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const COLORS: &[&str] = &["gray", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink"];
const SECTIONS: &[&str] = &["pinned", "today"];

pub fn commands() -> Vec<Command> {
    vec![
        favorite_add(),
        favorite_remove(),
        favorites_list(),
        folder_create(),
        folder_rename(),
        folder_delete(),
        folder_collapse(),
        folder_color(),
        group_create(),
        group_close(),
    ]
}

fn favorite_shape() -> Shape {
    Shape::object(vec![
        Field::required("favorite", "Favorite id such as b2", Shape::string()),
        Field::required("url", "Address it opens", Shape::string()),
        Field::required("title", "Name shown on hover", Shape::string()),
    ])
}

fn favorite_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {:?} {}", field("favorite"), field("title"), field("url"))
}

fn favorite_add() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["url"],
        params: vec![
            Field::optional("url", "Address to keep; defaults to the current tab", Shape::string()),
            Field::optional("title", "Name for it; defaults to the page title", Shape::string()),
            Field::optional("tab", "Tab to take the address from", Shape::string()),
        ],
        output: favorite_shape(),
        examples: &[
            ex!("Add the current tab to favorites", "{}", "favorite add"),
            ex!(
                "Add an address",
                r#"{"url":"https://mail.example.com/","title":"Mail"}"#,
                "favorite add https://mail.example.com/ --title Mail"
            ),
        ],
        ..spec(
            "favorite.add",
            &["favorite", "add"],
            "bookmarks",
            "Add to favorites",
            "Keep a site in the favorites row at the top of the sidebar, shared by every Space",
            "Use for the few sites the user opens all the time",
            Permission::Manage,
        )
    };
    Command::new(spec, run_favorite_add).with_text(favorite_text)
}

fn run_favorite_add(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").map(str::to_owned).or_else(|| current_tab(ctx.browser, ctx.caller));
    if text(&args, "url").is_none()
        && let Some(tab) = tab.as_deref()
        && let Err(error) = super::util::guard_tab(ctx.browser, ctx.caller, tab, Permission::Read)
    {
        return responder.fail(error);
    }
    let from_tab = tab
        .as_deref()
        .and_then(|tab| ctx.browser.state.find_tab(tab))
        .map(|(_, entry)| (entry.url.clone(), entry.title.clone(), entry.favicon.clone()));
    let (url, title, favicon) = match (text(&args, "url"), from_tab) {
        (Some(url), _) => (url.to_owned(), String::new(), None),
        (None, Some(found)) => found,
        (None, None) => return responder.fail(CommandError::not_found("there is no current tab to add").with_hint("favorite add <url>")),
    };
    let title = text(&args, "title").map(str::to_owned).unwrap_or(title);
    let id = ctx.browser.state.add_favorite(&url, &title, favicon);
    ctx.browser.changed();
    responder.ok(json!({ "favorite": id, "url": url, "title": title }));
}

fn favorite_remove() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["favorite"],
        params: vec![Field::required("favorite", "Favorite id such as b2, or its address", Shape::string())],
        output: favorite_shape(),
        examples: &[ex!("Remove a favorite", r#"{"favorite":"b2"}"#, "favorite remove b2")],
        ..spec(
            "favorite.remove",
            &["favorite", "remove"],
            "bookmarks",
            "Remove favorite",
            "Take a site out of the favorites row",
            "Use when a favorite is no longer wanted",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let key = text(&args, "favorite").unwrap_or_default().to_owned();
        match ctx.browser.state.remove_favorite(&key) {
            Some(removed) => {
                ctx.browser.changed();
                responder.ok(json!({ "favorite": removed.id, "url": removed.url, "title": removed.title }));
            }
            None => responder.fail(CommandError::not_found(format!("no favorite {key}")).with_hint("favorites_list")),
        }
    })
    .with_text(favorite_text)
}

fn favorites_list() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: Shape::object(vec![Field::required("favorites", "Favorites in sidebar order", Shape::array(favorite_shape()))]),
        examples: &[ex!("List favorites", "{}", "favorites list")],
        ..spec(
            "favorites.list",
            &["favorites", "list"],
            "bookmarks",
            "List favorites",
            "List the sites in the favorites row",
            "Use to find a favorite's id or address",
            Permission::Read,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let favorites: Vec<Value> = ctx
            .browser
            .state
            .favorites
            .iter()
            .map(|favorite| json!({ "favorite": favorite.id, "url": favorite.url, "title": favorite.title }))
            .collect();
        responder.ok(json!({ "favorites": favorites }));
    })
    .with_text(|value| {
        value
            .get("favorites")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(favorite_text).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    })
}

fn folder_shape() -> Shape {
    Shape::object(vec![
        Field::required("folder", "Folder id such as f2 or group id such as g1", Shape::string()),
        Field::required("name", "Folder name", Shape::string()),
        Field::required("collapsed", "The folder is collapsed in the sidebar", Shape::Bool),
        Field::optional("color", "Folder color", Shape::string()),
        Field::required("tabs", "Tab ids inside", Shape::array(Shape::string())),
    ])
}

fn folder_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {:?}", field("folder"), field("name"))
}

fn folder_json(ctx: &Ctx<'_>, id: &str) -> Option<Value> {
    let space = ctx.browser.state.space_of(id)?;
    let folder = space.folder(id)?;
    let mut tabs = Vec::new();
    collect(&folder.children, &mut tabs);
    Some(json!({ "folder": folder.id, "name": folder.name, "collapsed": folder.collapsed, "color": folder.color, "tabs": tabs }))
}

fn collect(nodes: &[Node], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            Node::Tab(tab) => out.push(tab.id.clone()),
            Node::Folder(folder) => collect(&folder.children, out),
        }
    }
}

fn answer_folder(ctx: &mut Ctx<'_>, responder: Responder, id: &str) {
    ctx.browser.changed();
    match folder_json(ctx, id) {
        Some(value) => responder.ok(value),
        None => responder.fail(no_folder(id)),
    }
}

fn no_folder(id: &str) -> CommandError {
    CommandError::not_found(format!("no folder {id}")).with_hint("tabs_list")
}

fn checked_color(args: &Value) -> Result<Option<String>, CommandError> {
    match text(args, "color") {
        None => Ok(None),
        Some(color) if COLORS.contains(&color) => Ok(Some(color.to_owned())),
        Some(color) => Err(CommandError::not_found(format!("unknown color {color}")).with_hint(COLORS.join(", "))),
    }
}

fn folder_space(ctx: &Ctx<'_>, args: &Value, tabs: &[String]) -> Result<String, CommandError> {
    let space = match (text(args, "space"), tabs.first()) {
        (None, Some(first)) => super::util::space_of(ctx.browser, first).ok_or_else(|| super::util::no_tab(first))?,
        (space, _) => ctx.browser.resolve_space(space)?,
    };
    for tab in tabs {
        super::util::guard_node(ctx.browser, ctx.caller, tab, Permission::Manage)?;
        if ctx.browser.state.space(&space).is_none_or(|space| space.tab(tab).is_none()) {
            return Err(CommandError::new(ErrorCode::NotActionable, format!("{tab} is in another Space than the folder"))
                .with_hint(format!("tab move {tab} --space {space}")));
        }
    }
    Ok(space)
}

fn create(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, owner: Option<String>, default_section: Section) {
    let tabs = super::util::strings(args, "tabs");
    let space = match folder_space(ctx, args, &tabs) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let color = match checked_color(args) {
        Ok(color) => color,
        Err(error) => return responder.fail(error),
    };
    let section = match text(args, "section") {
        Some("pinned") => Section::Pinned,
        Some(_) => Section::Today,
        None => default_section,
    };
    let name = text(args, "name").unwrap_or("New folder").to_owned();
    let Some(id) = ctx.browser.state.create_folder(&space, &name, section, owner) else {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "the folder could not be created"));
    };
    if let Some(folder) = ctx.browser.state.space_mut(&space).and_then(|s| s.folder_mut(&id)) {
        folder.color = color;
    }
    for tab in tabs {
        ctx.browser.state.move_node(&tab, &space, section, Some(&id), None);
    }
    answer_folder(ctx, responder, &id);
}

fn folder_create() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["name"],
        params: vec![
            Field::required("name", "Folder name", Shape::text(1, 80)),
            Field::optional("space", "Space for the folder; defaults to the Space of the tabs, else the active Space", Shape::string()),
            Field::optional("section", "Sidebar section", Shape::one_of(SECTIONS)).with_default(json!("pinned")),
            Field::optional("color", "Folder color", Shape::one_of(COLORS)),
            Field::optional("tabs", "Tabs to move into the new folder", Shape::array(Shape::string())),
        ],
        output: folder_shape(),
        examples: &[ex!("Create a folder", r#"{"name":"Trip","tabs":["t4","t5"]}"#, "folder create Trip --tabs t4 --tabs t5")],
        ..spec(
            "folder.create",
            &["folder", "create"],
            "bookmarks",
            "New folder",
            "Create a sidebar folder, optionally moving tabs into it",
            "Use to group related pinned tabs, such as everything for one project",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| create(ctx, &args, responder, None, Section::Pinned)).with_text(folder_text)
}

fn folder_rename() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["folder", "name"],
        params: vec![
            Field::required("folder", "Folder id such as f2", Shape::string()),
            Field::required("name", "New name", Shape::text(1, 80)),
        ],
        output: folder_shape(),
        examples: &[ex!("Rename a folder", r#"{"folder":"f2","name":"Travel"}"#, "folder rename f2 Travel")],
        ..spec(
            "folder.rename",
            &["folder", "rename"],
            "bookmarks",
            "Rename folder",
            "Give a sidebar folder a new name",
            "Use when a folder's name no longer fits",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let id = text(&args, "folder").unwrap_or_default().to_owned();
        if let Err(error) = super::util::guard_node(ctx.browser, ctx.caller, &id, Permission::Manage) {
            return responder.fail(error);
        }
        let name = text(&args, "name").unwrap_or_default().to_owned();
        let Some(folder) = ctx
            .browser
            .state
            .space_of(&id)
            .map(|s| s.id.clone())
            .and_then(|space| ctx.browser.state.space_mut(&space))
            .and_then(|s| s.folder_mut(&id))
        else {
            return responder.fail(no_folder(&id));
        };
        folder.name = name;
        answer_folder(ctx, responder, &id);
    })
    .with_text(folder_text)
}

fn folder_delete() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["folder"],
        params: vec![
            Field::required("folder", "Folder id such as f2", Shape::string()),
            Field::optional("keepTabs", "Keep the tabs, moving them out of the folder", Shape::Bool).with_default(json!(true)),
        ],
        output: Shape::object(vec![
            Field::required("folder", "Folder id that was deleted", Shape::string()),
            Field::required("closed", "Tabs that were closed with it", Shape::array(Shape::string())),
        ]),
        examples: &[
            ex!("Delete a folder and keep its tabs", r#"{"folder":"f2"}"#, "folder delete f2"),
            ex!("Delete a folder and its tabs", r#"{"folder":"f2","keepTabs":false}"#, "folder delete f2 --no-keep-tabs"),
        ],
        ..spec(
            "folder.delete",
            &["folder", "delete"],
            "bookmarks",
            "Delete folder",
            "Remove a sidebar folder, keeping or closing the tabs inside",
            "Use to tidy the sidebar once a project is done",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let id = text(&args, "folder").unwrap_or_default().to_owned();
        if let Err(error) = super::util::guard_node(ctx.browser, ctx.caller, &id, Permission::Manage) {
            return responder.fail(error);
        }
        let Some(tabs) = folder_json(ctx, &id).map(|value| value["tabs"].as_array().cloned().unwrap_or_default()) else {
            return responder.fail(no_folder(&id));
        };
        let mut closed = Vec::new();
        if !flag(&args, "keepTabs").unwrap_or(true) {
            for tab in tabs.iter().filter_map(Value::as_str) {
                ctx.browser.state.set_pinned(tab, false);
                if ctx.browser.close_tab(ctx.app, tab).is_ok() {
                    closed.push(tab.to_owned());
                }
            }
        }
        ctx.browser.state.remove_folder(&id, true);
        ctx.browser.changed();
        responder.ok(json!({ "folder": id, "closed": closed }));
    })
    .with_text(|value| format!("deleted {}", value.get("folder").and_then(Value::as_str).unwrap_or_default()))
}

fn folder_collapse() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["folder"],
        params: vec![
            Field::required("folder", "Folder id such as f2", Shape::string()),
            Field::optional("collapsed", "Collapse or expand; leaving it out toggles", Shape::Bool),
        ],
        output: folder_shape(),
        examples: &[
            ex!("Toggle a folder", r#"{"folder":"f2"}"#, "folder collapse f2"),
            ex!("Expand a folder", r#"{"folder":"f2","collapsed":false}"#, "folder collapse f2 --no-collapsed"),
        ],
        ..spec(
            "folder.collapse",
            &["folder", "collapse"],
            "bookmarks",
            "Collapse folder",
            "Collapse or expand a sidebar folder",
            "Use to hide a folder's tabs or show them again",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let id = text(&args, "folder").unwrap_or_default().to_owned();
        if let Err(error) = super::util::guard_node(ctx.browser, ctx.caller, &id, Permission::Manage) {
            return responder.fail(error);
        }
        let wanted = flag(&args, "collapsed");
        let Some(folder) = ctx
            .browser
            .state
            .space_of(&id)
            .map(|s| s.id.clone())
            .and_then(|space| ctx.browser.state.space_mut(&space))
            .and_then(|s| s.folder_mut(&id))
        else {
            return responder.fail(no_folder(&id));
        };
        folder.collapsed = wanted.unwrap_or(!folder.collapsed);
        answer_folder(ctx, responder, &id);
    })
    .with_text(folder_text)
}

fn folder_color() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["folder", "color"],
        params: vec![
            Field::required("folder", "Folder id such as f2", Shape::string()),
            Field::required("color", "Folder color", Shape::one_of(COLORS)),
        ],
        output: folder_shape(),
        examples: &[ex!("Color a folder", r#"{"folder":"f2","color":"blue"}"#, "folder color f2 blue")],
        ..spec(
            "folder.color",
            &["folder", "color"],
            "bookmarks",
            "Folder color",
            "Set the color of a sidebar folder's icon",
            "Use to tell folders apart at a glance",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let id = text(&args, "folder").unwrap_or_default().to_owned();
        if let Err(error) = super::util::guard_node(ctx.browser, ctx.caller, &id, Permission::Manage) {
            return responder.fail(error);
        }
        let color = match checked_color(&args) {
            Ok(color) => color,
            Err(error) => return responder.fail(error),
        };
        let Some(folder) = ctx
            .browser
            .state
            .space_of(&id)
            .map(|s| s.id.clone())
            .and_then(|space| ctx.browser.state.space_mut(&space))
            .and_then(|s| s.folder_mut(&id))
        else {
            return responder.fail(no_folder(&id));
        };
        folder.color = color;
        answer_folder(ctx, responder, &id);
    })
    .with_text(folder_text)
}

fn group_create() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["name"],
        params: vec![
            Field::required("name", "What the task is, shown as the group name", Shape::text(1, 80)),
            Field::optional("space", "Space for the group; defaults to the active Space", Shape::string()),
            Field::optional("color", "Group color", Shape::one_of(COLORS)),
            Field::optional("tabs", "Tabs to move into the group", Shape::array(Shape::string())),
        ],
        output: folder_shape(),
        examples: &[ex!(
            "Group the tabs of a task",
            r#"{"name":"Compare flights","color":"teal"}"#,
            "group create \"Compare flights\" --color teal"
        )],
        ..spec(
            "group.create",
            &["group", "create"],
            "bookmarks",
            "New task group",
            "Create a group in Today for the tabs of one task, so the user can watch and close them together",
            "Use when an agent works on a task with several tabs; move tabs in with tab_move --group",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let owner = Some(ctx.caller.agent_id().unwrap_or("user").to_owned());
        create(ctx, &args, responder, owner, Section::Today);
    })
    .with_text(folder_text)
}

fn group_close() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["group"],
        params: vec![
            Field::required("group", "Group id such as g1", Shape::string()),
            Field::optional("archive", "Archive the user's tabs so they stay searchable instead of closing them", Shape::Bool)
                .with_default(json!(true)),
        ],
        output: Shape::object(vec![
            Field::required("group", "Group id that was closed", Shape::string()),
            Field::required("closed", "Tabs that were closed", Shape::array(Shape::string())),
        ]),
        examples: &[
            ex!("Close a task group", r#"{"group":"g1"}"#, "group close g1"),
            ex!("Close without archiving", r#"{"group":"g1","archive":false}"#, "group close g1 --no-archive"),
        ],
        ..spec(
            "group.close",
            &["group", "close"],
            "bookmarks",
            "Close group",
            "Close a group and every tab in it",
            "Use when a task is done; archived tabs can be found again with archive_search",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let id = text(&args, "group").unwrap_or_default().to_owned();
        if let Err(error) = super::util::guard_node(ctx.browser, ctx.caller, &id, Permission::Manage) {
            return responder.fail(error);
        }
        let Some(tabs) = folder_json(ctx, &id).map(|value| value["tabs"].as_array().cloned().unwrap_or_default()) else {
            return responder.fail(no_folder(&id));
        };
        let is_group = ctx.browser.state.space_of(&id).and_then(|space| space.folder(&id)).is_some_and(|folder| folder.owner.is_some());
        if !is_group {
            return responder.fail(
                CommandError::new(ErrorCode::NotActionable, format!("{id} is a folder, not a task group")).with_hint("folder_delete"),
            );
        }
        let archive = flag(&args, "archive").unwrap_or(true);
        let mut closed = Vec::new();
        for tab in tabs.iter().filter_map(Value::as_str) {
            let result = if archive { ctx.browser.close_tab(ctx.app, tab) } else { ctx.browser.discard_tab(ctx.app, tab) };
            if result.is_ok() {
                closed.push(tab.to_owned());
            }
        }
        ctx.browser.state.remove_folder(&id, true);
        ctx.browser.changed();
        responder.ok(json!({ "group": id, "closed": closed }));
    })
    .with_text(|value| format!("closed {} tabs", value.get("closed").and_then(Value::as_array).map_or(0, Vec::len)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_named_presets() {
        assert!(COLORS.contains(&"blue"));
        assert!(checked_color(&json!({ "color": "blue" })).unwrap().is_some());
        assert!(checked_color(&json!({ "color": "#fff" })).is_err());
        assert_eq!(checked_color(&json!({})).unwrap(), None);
    }
}
