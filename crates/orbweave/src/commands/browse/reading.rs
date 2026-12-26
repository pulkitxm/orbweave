use orbweave_core::reading::SavedPage;
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{current_tab, flag, guard_space, guard_tab, int, readable_spaces, space_of, spec, text};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

const STATES: &[&str] = &["read", "unread"];

pub fn commands() -> Vec<Command> {
    vec![add(), list(), mark(), remove(), show()]
}

fn page_shape() -> Shape {
    Shape::object(vec![
        Field::required("item", "Reading list id such as r2", Shape::string()),
        Field::required("url", "Page address", Shape::string()),
        Field::required("title", "Page title", Shape::string()),
        Field::required("space", "Space id it is saved in", Shape::string()),
        Field::required("added_ms", "When it was saved", Shape::integer()),
        Field::required("read", "It has been marked read", Shape::Bool),
    ])
}

fn page_json(space: &str, page: &SavedPage) -> Value {
    json!({
        "item": page.id,
        "url": page.url,
        "title": page.title,
        "space": space,
        "added_ms": page.added_ms,
        "read": page.read_ms.is_some(),
    })
}

fn page_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    let state = if flag(value, "read") == Some(true) { "read" } else { "unread" };
    format!("{} {state} {:?} {}", field("item"), field("title"), field("url"))
}

fn item_field() -> Field {
    Field::required("item", "Reading list id such as r2", Shape::string())
}

fn add() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["url"],
        params: vec![
            Field::optional("url", "Page to save; defaults to the current tab", Shape::string()),
            Field::optional("title", "Name for it; defaults to the page title", Shape::string()),
            Field::optional("tab", "Tab to take the page from", Shape::string()),
            Field::optional("space", "Space to save it in; defaults to the tab's Space", Shape::string()),
        ],
        output: page_shape(),
        examples: &[
            ex!("Save the current tab for later", "{}", "reading add"),
            ex!(
                "Save an address",
                r#"{"url":"https://example.com/essay","title":"Essay"}"#,
                "reading add https://example.com/essay --title Essay"
            ),
        ],
        ..spec(
            "reading.add",
            &["reading", "add"],
            "library",
            "Add to reading list",
            "Save a page to read later; saving it again moves it to the top as unread",
            "Use when the user wants to come back to a page without keeping its tab open",
            Permission::Manage,
        )
    };
    Command::new(spec, run_add).with_text(page_text)
}

fn run_add(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").map(str::to_owned).or_else(|| current_tab(ctx.browser, ctx.caller));
    let from_tab =
        tab.as_deref().and_then(|tab| ctx.browser.state.find_tab(tab)).map(|(_, entry)| (entry.url.clone(), entry.title.clone()));
    if text(&args, "tab").is_some() && from_tab.is_none() {
        return responder.fail(super::util::no_tab(tab.as_deref().unwrap_or_default()));
    }
    let (url, title) = match (text(&args, "url"), from_tab) {
        (Some(url), _) => (url.to_owned(), String::new()),
        (None, Some(found)) => {
            if let Some(tab) = tab.as_deref()
                && let Err(error) = guard_tab(ctx.browser, ctx.caller, tab, Permission::Read)
            {
                return responder.fail(error);
            }
            found
        }
        (None, None) => return responder.fail(CommandError::not_found("there is no current tab to save").with_hint("reading add <url>")),
    };
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "only web pages can go in the reading list"));
    }
    let named = text(&args, "space").map(str::to_owned).or_else(|| tab.as_deref().and_then(|tab| space_of(ctx.browser, tab)));
    let space = match ctx.browser.resolve_space(named.as_deref()) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    if let Err(error) = guard_space(ctx.browser, ctx.caller, &space, Permission::Manage) {
        return responder.fail(error);
    }
    let title = text(&args, "title").map(str::to_owned).unwrap_or(title);
    match ctx.browser.state.save_page(&space, &url, &title, orbweave_sys::now_ms()) {
        Some(page) => {
            ctx.browser.changed();
            responder.ok(page_json(&space, &page));
        }
        None => responder.fail(CommandError::not_found(format!("no Space named {space}")).with_hint("spaces_list")),
    }
}

fn list() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["query"],
        params: vec![
            Field::optional("query", "Words that must all appear in the title or URL", Shape::string()).with_default(json!("")),
            Field::optional("unread", "Only pages not read yet", Shape::Bool).with_default(json!(false)),
            Field::optional("space", "Only this Space; defaults to every Space you can read", Shape::string()),
            Field::optional("limit", "Most pages to return", Shape::int_range(1, 500)).with_default(json!(50)),
            Field::optional("offset", "Skip this many pages, to read further down the list", Shape::integer()).with_default(json!(0)),
        ],
        output: Shape::object(vec![Field::required("entries", "Saved pages, unread first, then newest", Shape::array(page_shape()))]),
        examples: &[
            ex!("List saved pages", "{}", "reading list"),
            ex!("Unread pages about spiders", r#"{"query":"spiders","unread":true}"#, "reading list spiders --unread"),
        ],
        ..spec(
            "reading.list",
            &["reading", "list"],
            "library",
            "List reading list",
            "List pages saved to read later",
            "Use to find something the user saved; open it with tab_open and mark it with reading_mark",
            Permission::Read,
        )
    };
    Command::new(spec, run_list).with_text(|value| {
        value
            .get("entries")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(page_text).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    })
}

fn run_list(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let spaces = match text(&args, "space") {
        Some(name) => {
            let found = ctx
                .browser
                .resolve_space(Some(name))
                .and_then(|space| guard_space(ctx.browser, ctx.caller, &space, Permission::Read).map(|()| space));
            match found {
                Ok(space) => vec![space],
                Err(error) => return responder.fail(error),
            }
        }
        None => readable_spaces(ctx.browser, ctx.caller),
    };
    let unread = flag(&args, "unread").unwrap_or(false);
    let limit = int(&args, "limit").unwrap_or(50).clamp(1, 500) as usize;
    let offset = int(&args, "offset").unwrap_or(0).max(0) as usize;
    let entries: Vec<Value> = ctx
        .browser
        .state
        .search_reading(text(&args, "query").unwrap_or_default())
        .into_iter()
        .filter(|(space, page)| spaces.contains(&space.id) && !(unread && page.read_ms.is_some()))
        .skip(offset)
        .take(limit)
        .map(|(space, page)| page_json(&space.id, page))
        .collect();
    responder.ok(json!({ "entries": entries }));
}

fn owned_item(ctx: &Ctx<'_>, args: &Value) -> Result<(String, String), CommandError> {
    let item = text(args, "item").unwrap_or_default().to_owned();
    let space = ctx.browser.state.saved_page(&item).map(|(space, _)| space.id.clone());
    let space = space.ok_or_else(|| missing(&item))?;
    guard_space(ctx.browser, ctx.caller, &space, Permission::Manage)?;
    Ok((space, item))
}

fn missing(item: &str) -> CommandError {
    CommandError::not_found(format!("no reading list item {item}")).with_hint("reading_list")
}

fn answer(ctx: &mut Ctx<'_>, responder: Responder, space: &str, item: &str, page: Option<SavedPage>) {
    match page {
        Some(page) => {
            ctx.browser.changed();
            responder.ok(page_json(space, &page));
        }
        None => responder.fail(missing(item)),
    }
}

fn mark() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["item"],
        params: vec![item_field(), Field::optional("state", "read or unread", Shape::one_of(STATES)).with_default(json!("read"))],
        output: page_shape(),
        examples: &[
            ex!("Mark a saved page as read", r#"{"item":"r2"}"#, "reading mark r2"),
            ex!("Keep it for later again", r#"{"item":"r2","state":"unread"}"#, "reading mark r2 --state unread"),
        ],
        ..spec(
            "reading.mark",
            &["reading", "mark"],
            "library",
            "Mark as read",
            "Mark a page in the reading list as read or unread",
            "Use after the user, or you, finished a saved page",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let (space, item) = match owned_item(ctx, &args) {
            Ok(found) => found,
            Err(error) => return responder.fail(error),
        };
        let read = (text(&args, "state") != Some("unread")).then(orbweave_sys::now_ms);
        let page = ctx.browser.state.mark_saved_page(&item, read);
        answer(ctx, responder, &space, &item, page);
    })
    .with_text(page_text)
}

fn remove() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["item"],
        params: vec![item_field()],
        output: page_shape(),
        examples: &[ex!("Remove a saved page", r#"{"item":"r2"}"#, "reading remove r2")],
        ..spec(
            "reading.remove",
            &["reading", "remove"],
            "library",
            "Remove from reading list",
            "Take a page out of the reading list",
            "Use when a saved page is no longer wanted",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let (space, item) = match owned_item(ctx, &args) {
            Ok(found) => found,
            Err(error) => return responder.fail(error),
        };
        let page = ctx.browser.state.remove_saved_page(&item);
        answer(ctx, responder, &space, &item, page);
    })
    .with_text(page_text)
}

fn show() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: super::util::tab_shape(),
        examples: &[ex!("Show the reading list", "{}", "reading show")],
        ..spec(
            "reading.show",
            &["reading", "show"],
            "library",
            "Show reading list",
            "Open the reading list in the library page",
            "Use when the user wants to browse saved pages by hand",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| super::window::show_page(ctx, responder, "library", Some("reading")))
        .with_text(super::util::tab_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_show_whether_a_page_was_read() {
        let mut page = SavedPage { id: "r2".into(), url: "https://a.test/".into(), title: "Webs".into(), added_ms: 1, read_ms: None };
        assert_eq!(page_text(&page_json("s1", &page)), "r2 unread \"Webs\" https://a.test/");
        page.read_ms = Some(5);
        assert_eq!(page_text(&page_json("s1", &page)), "r2 read \"Webs\" https://a.test/");
    }
}
