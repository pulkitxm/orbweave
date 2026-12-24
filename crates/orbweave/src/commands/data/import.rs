use std::path::PathBuf;

use orbweave_backup::import::locate::{self, Source};
use orbweave_backup::import::{self as importer, Browser as Origin, Imported};
use orbweave_backup::targets::Env;
use orbweave_core::{Node, Space};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::jobs::background;
use super::{Spec, field, flag, invalid, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, Failure};

pub const ORIGINS: [(Origin, &str); 6] = [
    (Origin::Arc, "arc"),
    (Origin::Brave, "brave"),
    (Origin::Chrome, "chrome"),
    (Origin::Edge, "edge"),
    (Origin::Firefox, "firefox"),
    (Origin::Safari, "safari"),
];

fn source_shape() -> Shape {
    Shape::object(vec![
        Field::required("browser", "Browser name", Shape::string()),
        Field::required("profile", "Profile name", Shape::string()),
        Field::required("path", "File that would be read", Shape::string()),
    ])
}

fn result_shape() -> Shape {
    Shape::object(vec![
        Field::required("browser", "Browser imported from", Shape::string()),
        Field::required("profile", "Profile imported", Shape::string()),
        Field::required("dryRun", "True when nothing was changed", Shape::Bool),
        Field::required("spaces", "Spaces created or filled, with link counts", Shape::array(Shape::Any)),
        Field::required("favorites", "Favorites added", Shape::int_min(0)),
        Field::required("links", "Links imported in total", Shape::int_min(0)),
    ])
}

fn import_spec(origin: Origin) -> Spec {
    let (id, summary, examples): (&'static str, &'static str, &'static [Example]) = match origin {
        Origin::Arc => (
            "import.arc",
            "Import Arc Spaces, pinned tabs, folders and favorites as orbweave Spaces",
            &[
                Example { summary: "Preview an Arc import", args: r#"{"dryRun":true}"#, cli: "import arc --dry-run" },
                Example { summary: "Import from Arc", args: "{}", cli: "import arc" },
            ],
        ),
        Origin::Brave => (
            "import.brave",
            "Import Brave bookmarks into a new Space or an existing one",
            &[Example { summary: "Import Brave bookmarks", args: "{}", cli: "import brave" }],
        ),
        Origin::Chrome => (
            "import.chrome",
            "Import Chrome bookmarks into a new Space or an existing one",
            &[Example {
                summary: "Import one Chrome profile into Work",
                args: r#"{"profile":"Profile 1","into":"work"}"#,
                cli: "import chrome --profile \"Profile 1\" --into work",
            }],
        ),
        Origin::Edge => (
            "import.edge",
            "Import Edge favorites into a new Space or an existing one",
            &[Example { summary: "Import Edge favorites", args: "{}", cli: "import edge" }],
        ),
        Origin::Firefox => (
            "import.firefox",
            "Import Firefox bookmarks from its newest bookmark backup",
            &[Example { summary: "Import Firefox bookmarks", args: "{}", cli: "import firefox" }],
        ),
        Origin::Safari => (
            "import.safari",
            "Import Safari bookmarks into a new Space or an existing one",
            &[Example { summary: "Import Safari bookmarks", args: "{}", cli: "import safari" }],
        ),
    };
    Spec {
        id,
        title: match origin {
            Origin::Arc => "Import from Arc",
            Origin::Brave => "Import from Brave",
            Origin::Chrome => "Import from Chrome",
            Origin::Edge => "Import from Edge",
            Origin::Firefox => "Import from Firefox",
            Origin::Safari => "Import from Safari",
        },
        summary,
        when_to_use: "Use from your own terminal or the import screen; preview first with dry run",
        group: "import",
        cli: match origin {
            Origin::Arc => &["import", "arc"],
            Origin::Brave => &["import", "brave"],
            Origin::Chrome => &["import", "chrome"],
            Origin::Edge => &["import", "edge"],
            Origin::Firefox => &["import", "firefox"],
            Origin::Safari => &["import", "safari"],
        },
        positionals: &[],
        params: vec![
            Field::optional("profile", "Profile to read; defaults to the first one found", Shape::string()),
            Field::optional("into", "Put the links in this existing Space instead of a new one", Shape::string()),
            Field::optional("spaceName", "Name for the new Space", Shape::text(1, 64)),
            Field::optional("file", "Read this exported file instead of the browser's own", Shape::string()),
            Field::optional("dryRun", "Show what would be imported without changing anything", Shape::Bool).with_default(json!(false)),
        ],
        output: result_shape(),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples,
    }
}

pub fn commands() -> Vec<Command> {
    let mut all = vec![
        Command::new(
            Spec {
                id: "import.list",
                title: "List import sources",
                summary: "List the browsers and profiles on this computer that orbweave can import from",
                when_to_use: "Use before an import to see which browsers and profiles were found",
                group: "import",
                cli: &["import", "list"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![Field::required("sources", "Browsers and profiles found", Shape::array(source_shape()))]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "List import sources", args: "{}", cli: "import list" }],
            }
            .build(),
            list,
        )
        .with_text(list_lines),
    ];
    for (origin, _) in ORIGINS {
        let handler: crate::command::Handler = match origin {
            Origin::Arc => run_arc,
            Origin::Brave => run_brave,
            Origin::Chrome => run_chrome,
            Origin::Edge => run_edge,
            Origin::Firefox => run_firefox,
            Origin::Safari => run_safari,
        };
        all.push(Command::new(import_spec(origin).build(), handler).with_text(result_line));
    }
    all
}

fn describe_source(source: &Source) -> Value {
    json!({ "browser": source.browser.label().to_lowercase(), "profile": source.profile, "path": source.path.to_string_lossy() })
}

fn list(_ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let sources: Vec<Value> = locate::all_sources(&Env::current()).iter().map(describe_source).collect();
    responder.ok(json!({ "sources": sources }));
}

pub fn pick_source(origin: Origin, sources: &[Source], profile: Option<&str>) -> Result<Source, CommandError> {
    let found: Vec<&Source> = sources.iter().filter(|source| source.browser == origin).collect();
    let chosen = match profile {
        Some(profile) => found.iter().find(|source| source.profile.eq_ignore_ascii_case(profile)).copied(),
        None => found.first().copied(),
    };
    chosen.cloned().ok_or_else(|| {
        let what = match profile {
            Some(profile) => format!("no {} profile named {profile}", origin.label()),
            None => format!("{} was not found on this computer", origin.label()),
        };
        CommandError::not_found(what).with_hint("import_list")
    })
}

fn links(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Tab(_) => 1,
            Node::Folder(folder) => links(&folder.children),
        })
        .sum()
}

pub fn space_links(space: &Space) -> usize {
    links(&space.pinned) + links(&space.today)
}

fn prepare(imported: &mut Imported, space_name: Option<&str>) {
    if let Some(name) = space_name
        && imported.spaces.len() == 1
    {
        imported.spaces[0].name = name.to_owned();
    }
}

fn apply(browser: &mut Browser, mut imported: Imported, into: Option<&str>) -> Vec<Value> {
    let mut report = Vec::new();
    if let Some(into) = into {
        let mut favorites = std::mem::take(&mut imported.favorites);
        for space in std::mem::take(&mut imported.spaces) {
            let count = space_links(&space);
            if let Some(target) = browser.state.space_mut(into) {
                target.pinned.extend(space.pinned);
                target.today.extend(space.today);
            }
            report.push(json!({ "space": into, "name": space.name, "links": count, "created": false }));
        }
        imported.favorites = std::mem::take(&mut favorites);
    }
    let counts: Vec<(String, usize)> = imported.spaces.iter().map(|space| (space.name.clone(), space_links(space))).collect();
    let added = importer::merge_into(&mut browser.state, imported);
    for (id, (_, count)) in added.iter().zip(counts) {
        let name = browser.state.space(id).map(|space| space.name.clone()).unwrap_or_default();
        report.push(json!({ "space": id, "name": name, "links": count, "created": true }));
    }
    browser.tabs.adopt(&mut browser.state);
    browser.changed();
    report
}

fn run(ctx: &mut Ctx<'_>, origin: Origin, args: Value, responder: Responder) {
    let into = match text(&args, "into") {
        Some(into) => match ctx.browser.resolve_space(Some(into)) {
            Ok(id) => Some(id),
            Err(error) => return responder.fail(error),
        },
        None => None,
    };
    let source = match text(&args, "file") {
        Some(file) => {
            let path = PathBuf::from(file);
            if !path.is_absolute() {
                return responder.send(Err(invalid("file must be an absolute path")));
            }
            Source { browser: origin, profile: "file".into(), path }
        }
        None => match pick_source(origin, &locate::sources(origin, &Env::current()), text(&args, "profile")) {
            Ok(source) => source,
            Err(error) => return responder.fail(error),
        },
    };
    let dry_run = flag(&args, "dryRun").unwrap_or(false);
    let space_name = text(&args, "spaceName").map(str::to_owned);
    let path = source.path.clone();
    background(
        ctx.browser,
        "import",
        move || importer::import_file(origin, &path),
        move |browser, _app, imported| {
            let mut imported = match imported {
                Ok(imported) => imported,
                Err(error) => {
                    return responder.send(Err(Failure::Command(CommandError::not_found(error.to_string()).with_hint("import_list"))));
                }
            };
            prepare(&mut imported, space_name.as_deref());
            let favorites = imported.favorites.iter().filter(|f| !browser.state.favorites.iter().any(|known| known.url == f.url)).count();
            let total: usize = imported.spaces.iter().map(space_links).sum::<usize>() + favorites;
            let spaces = if dry_run {
                imported.spaces.iter().map(|space| json!({ "space": into.clone().unwrap_or_default(), "name": space.name, "links": space_links(space), "created": into.is_none() })).collect()
            } else {
                apply(browser, imported, into.as_deref())
            };
            if !dry_run {
                browser.events.emit("import.done", json!({ "browser": origin.label().to_lowercase(), "links": total }));
            }
            responder.ok(json!({
                "browser": origin.label().to_lowercase(),
                "profile": source.profile,
                "dryRun": dry_run,
                "spaces": spaces,
                "favorites": favorites,
                "links": total,
            }));
        },
    );
}

fn run_arc(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    run(ctx, Origin::Arc, args, responder);
}

fn run_brave(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    run(ctx, Origin::Brave, args, responder);
}

fn run_chrome(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    run(ctx, Origin::Chrome, args, responder);
}

fn run_edge(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    run(ctx, Origin::Edge, args, responder);
}

fn run_firefox(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    run(ctx, Origin::Firefox, args, responder);
}

fn run_safari(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    run(ctx, Origin::Safari, args, responder);
}

pub fn list_lines(value: &Value) -> String {
    let sources = value.get("sources").and_then(Value::as_array).cloned().unwrap_or_default();
    if sources.is_empty() {
        return "no browsers found to import from".into();
    }
    sources
        .iter()
        .map(|source| format!("{:<8} {:<14} {}", field(source, "browser"), field(source, "profile"), field(source, "path")))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn result_line(value: &Value) -> String {
    let spaces = value.get("spaces").and_then(Value::as_array).cloned().unwrap_or_default();
    let names: Vec<String> = spaces.iter().map(|space| field(space, "name").to_owned()).collect();
    let verb = if value.get("dryRun").and_then(Value::as_bool) == Some(true) { "would import" } else { "ok imported" };
    format!(
        "{verb} {} links from {} into {}",
        value.get("links").and_then(Value::as_u64).unwrap_or(0),
        field(value, "browser"),
        if names.is_empty() { "favorites".to_owned() } else { names.join(", ") }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(browser: Origin, profile: &str) -> Source {
        Source { browser, profile: profile.into(), path: PathBuf::from(format!("/fixtures/{profile}")) }
    }

    #[test]
    fn sources_are_picked_by_browser_and_profile() {
        let sources = vec![source(Origin::Chrome, "Default"), source(Origin::Chrome, "Profile 1"), source(Origin::Firefox, "dev")];
        assert_eq!(pick_source(Origin::Chrome, &sources, None).unwrap().profile, "Default");
        assert_eq!(pick_source(Origin::Chrome, &sources, Some("profile 1")).unwrap().profile, "Profile 1");
        assert!(pick_source(Origin::Chrome, &sources, Some("Work")).is_err());
        assert!(pick_source(Origin::Safari, &sources, None).is_err());
    }

    #[test]
    fn every_browser_has_a_command() {
        let ids: Vec<&str> = commands().iter().map(|command| command.spec.id).collect();
        for (_, name) in ORIGINS {
            assert!(ids.contains(&format!("import.{name}").as_str()), "import.{name}");
        }
        assert!(ids.contains(&"import.list"));
    }

    #[test]
    fn a_single_imported_space_can_be_renamed() {
        let mut imported = Imported { spaces: vec![Space::new("Chrome", "")], favorites: Vec::new() };
        prepare(&mut imported, Some("Reading"));
        assert_eq!(imported.spaces[0].name, "Reading");
    }

    #[test]
    fn result_lines_read_naturally() {
        let value = json!({ "browser": "chrome", "dryRun": false, "links": 3, "spaces": [{ "name": "Chrome" }] });
        assert_eq!(result_line(&value), "ok imported 3 links from chrome into Chrome");
        assert_eq!(list_lines(&json!({ "sources": [] })), "no browsers found to import from");
    }
}
