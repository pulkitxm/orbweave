use std::path::PathBuf;

use orbweave_backup::import::locate::{self, Source};
use orbweave_backup::import::{self as importer, Browser as Origin, Imported};
use orbweave_backup::targets::Env;
use orbweave_core::{Node, Space, State, Tab, Theme};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::jobs::background;
use super::{Spec, field, flag, invalid, text};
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

fn space_shape() -> Shape {
    Shape::object(vec![
        Field::required("space", "Space id", Shape::string()),
        Field::required("name", "Space name", Shape::string()),
        Field::required("icon", "Symbol or emoji shown for the Space, empty when it has none", Shape::string()),
        Field::required("color", "Theme color as #rrggbb", Shape::string()),
        Field::optional("accent", "Accent color as #rrggbb", Shape::string()),
        Field::required("links", "Links added to the Space", Shape::int_min(0)),
        Field::required("pinnedLinks", "Links added to the pinned section, folders included", Shape::int_min(0)),
        Field::required("folders", "Folders added, nested ones included", Shape::int_min(0)),
        Field::required("todayLinks", "Links added to Today", Shape::int_min(0)),
        Field::required("created", "False when the links go into a Space that already exists", Shape::Bool),
    ])
}

fn result_shape() -> Shape {
    Shape::object(vec![
        Field::required("browser", "Browser imported from", Shape::string()),
        Field::required("profile", "Profile imported", Shape::string()),
        Field::required("dryRun", "True when nothing was changed", Shape::Bool),
        Field::required("spaces", "Spaces created or filled, with their look and what was added", Shape::array(space_shape())),
        Field::required("favorites", "Favorites added", Shape::int_min(0)),
        Field::required("links", "Links imported in total", Shape::int_min(0)),
    ])
}

fn import_spec(origin: Origin) -> Spec {
    let (id, summary, examples): (&'static str, &'static str, &'static [Example]) = match origin {
        Origin::Arc => (
            "import.arc",
            "Import Arc Spaces with their colors and icons, pinned tabs, folders and favorites as orbweave Spaces",
            &[
                Example {
                    summary: "Import the file Arc's own export wrote",
                    args: r#"{"file":"/tmp/Arc Data Export.md"}"#,
                    cli: "import arc --file \"/tmp/Arc Data Export.md\"",
                },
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
            Field::optional("file", "Read this exported file instead of the browser's own", Shape::formatted("path")),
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

fn folders(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Tab(_) => 0,
            Node::Folder(folder) => 1 + folders(&folder.children),
        })
        .sum()
}

#[derive(Clone, Copy, Default)]
struct Counts {
    pinned: usize,
    folders: usize,
    today: usize,
}

impl Counts {
    fn of(space: &Space) -> Self {
        Counts { pinned: links(&space.pinned), folders: folders(&space.pinned) + folders(&space.today), today: links(&space.today) }
    }

    fn since(self, before: Counts) -> Self {
        Counts { pinned: self.pinned - before.pinned, folders: self.folders - before.folders, today: self.today - before.today }
    }

    fn links(self) -> usize {
        self.pinned + self.today
    }
}

fn describe_space(space: &Space, added: Counts, created: bool) -> Value {
    let mut value = json!({
        "space": space.id,
        "name": space.name,
        "icon": space.icon,
        "color": space.theme.color,
        "links": added.links(),
        "pinnedLinks": added.pinned,
        "folders": added.folders,
        "todayLinks": added.today,
        "created": created,
    });
    if let Some(accent) = &space.theme.accent {
        value["accent"] = json!(accent);
    }
    value
}

fn has_starter_look(space: &Space) -> bool {
    let plain = Space::new(space.name.as_str(), "");
    State::default()
        .spaces
        .iter()
        .chain([&plain])
        .any(|starter| starter.name == space.name && starter.icon == space.icon && starter.theme == space.theme)
}

fn adopt_look(target: &mut Space, icon: &str, theme: &Theme) {
    if !has_starter_look(target) {
        return;
    }
    if !icon.is_empty() {
        target.icon = icon.to_owned();
    }
    if *theme != Theme::default() {
        target.theme = theme.clone();
    }
}

fn prepare(imported: &mut Imported, space_name: Option<&str>) {
    if let Some(name) = space_name
        && imported.spaces.len() == 1
    {
        imported.spaces[0].name = name.to_owned();
    }
}

fn tab_url(tab: &Tab) -> &str {
    tab.pinned_url.as_deref().unwrap_or(&tab.url)
}

pub fn merge_nodes(target: &mut Vec<Node>, incoming: Vec<Node>) {
    for node in incoming {
        match node {
            Node::Tab(tab) => {
                let known = target.iter().any(|node| matches!(node, Node::Tab(existing) if tab_url(existing) == tab_url(&tab)));
                if !known {
                    target.push(Node::Tab(tab));
                }
            }
            Node::Folder(folder) => {
                let existing = target.iter_mut().find_map(|node| match node {
                    Node::Folder(existing) if existing.name == folder.name => Some(existing),
                    _ => None,
                });
                match existing {
                    Some(existing) => merge_nodes(&mut existing.children, folder.children),
                    None => target.push(Node::Folder(folder)),
                }
            }
        }
    }
}

pub struct Plan {
    pub spaces: Vec<Value>,
    pub favorites: usize,
    pub links: usize,
}

pub fn plan(state: &mut State, imported: Imported, into: Option<&str>) -> Plan {
    let mut spaces = Vec::new();
    let mut links = 0;
    let mut fresh = Vec::new();
    for space in imported.spaces {
        let destination = into.map(str::to_owned).or_else(|| {
            state.spaces.iter().find(|known| !known.ephemeral && known.name.eq_ignore_ascii_case(&space.name)).map(|known| known.id.clone())
        });
        match destination.and_then(|id| state.space_mut(&id)) {
            Some(target) => {
                if into.is_none() {
                    adopt_look(target, &space.icon, &space.theme);
                }
                let before = Counts::of(target);
                merge_nodes(&mut target.pinned, space.pinned);
                merge_nodes(&mut target.today, space.today);
                let added = Counts::of(target).since(before);
                links += added.links();
                spaces.push(describe_space(target, added, false));
            }
            None => fresh.push(space),
        }
    }
    let before = state.favorites.len();
    let added = importer::merge_into(state, Imported { spaces: fresh, favorites: imported.favorites });
    let favorites = state.favorites.len() - before;
    for space in added.iter().filter_map(|id| state.space(id)) {
        let counts = Counts::of(space);
        links += counts.links();
        spaces.push(describe_space(space, counts, true));
    }
    Plan { spaces, favorites, links: links + favorites }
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
            let planned = if dry_run {
                plan(&mut browser.state.clone(), imported, into.as_deref())
            } else {
                let planned = plan(&mut browser.state, imported, into.as_deref());
                browser.tabs.adopt(&mut browser.state);
                browser.changed();
                browser.events.emit("import.done", json!({ "browser": origin.label().to_lowercase(), "links": planned.links }));
                planned
            };
            responder.ok(json!({
                "browser": origin.label().to_lowercase(),
                "profile": source.profile,
                "dryRun": dry_run,
                "spaces": planned.spaces,
                "favorites": planned.favorites,
                "links": planned.links,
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

fn space_line(space: &Value) -> String {
    let count = |name: &str| space.get(name).and_then(Value::as_u64).unwrap_or(0);
    let look = [field(space, "icon"), field(space, "name"), field(space, "color")];
    format!(
        "  {}: {} pinned, {} in Today, folders: {}",
        look.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "),
        count("pinnedLinks"),
        count("todayLinks"),
        count("folders")
    )
}

pub fn result_line(value: &Value) -> String {
    let spaces = value.get("spaces").and_then(Value::as_array).cloned().unwrap_or_default();
    let names: Vec<String> = spaces.iter().map(|space| field(space, "name").to_owned()).collect();
    let verb = if value.get("dryRun").and_then(Value::as_bool) == Some(true) { "would import" } else { "ok imported" };
    let summary = format!(
        "{verb} {} links from {} into {}",
        value.get("links").and_then(Value::as_u64).unwrap_or(0),
        field(value, "browser"),
        if names.is_empty() { "favorites".to_owned() } else { names.join(", ") }
    );
    std::iter::once(summary).chain(spaces.iter().map(space_line)).collect::<Vec<_>>().join("\n")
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

    fn link(url: &str) -> Node {
        Node::Tab(Tab::new(url.to_owned()))
    }

    fn folder(name: &str, children: Vec<Node>) -> Node {
        Node::Folder(orbweave_core::Folder {
            id: orbweave_core::new_id("f"),
            name: name.into(),
            collapsed: false,
            owner: None,
            color: None,
            children,
        })
    }

    #[test]
    fn importing_twice_adds_nothing_new() {
        let mut state = State::default();
        let mut chrome = Space::new("Chrome", "");
        chrome.pinned = vec![link("https://a.test/"), folder("Docs", vec![link("https://docs.test/")])];
        let first = plan(&mut state, Imported { spaces: vec![chrome.clone()], favorites: Vec::new() }, None);
        assert_eq!(first.links, 2);
        assert_eq!(first.spaces[0]["created"], json!(true));
        let mut again = Space::new("Chrome", "");
        again.pinned = vec![link("https://a.test/"), folder("Docs", vec![link("https://docs.test/"), link("https://new.test/")])];
        let second = plan(&mut state, Imported { spaces: vec![again], favorites: Vec::new() }, None);
        assert_eq!(second.links, 1);
        assert_eq!(second.spaces[0]["created"], json!(false));
        assert_eq!(state.spaces.iter().filter(|space| space.name == "Chrome").count(), 1);
        let space = state.spaces.iter().find(|space| space.name == "Chrome").unwrap();
        assert_eq!(Counts::of(space).links(), 3);
    }

    #[test]
    fn imports_into_a_named_space_merge_by_url() {
        let mut state = State::default();
        let work = state.add_space("Work", "");
        state.space_mut(&work).unwrap().pinned.push(link("https://a.test/"));
        let mut chrome = Space::new("Chrome", "");
        chrome.pinned = vec![link("https://a.test/"), link("https://b.test/")];
        let planned = plan(&mut state, Imported { spaces: vec![chrome], favorites: Vec::new() }, Some(&work));
        assert_eq!(planned.links, 1);
        assert_eq!(planned.spaces[0]["space"], json!(work));
        assert_eq!(Counts::of(state.space(&work).unwrap()).links(), 2);
    }

    #[test]
    fn plans_describe_the_look_and_contents_of_each_space() {
        let mut state = State::default();
        let theme = Theme { color: "#ff8000".into(), accent: None };
        let mut fresh = Space::new("Research", "\u{2b50}");
        fresh.theme = theme.clone();
        fresh.pinned = vec![link("https://a.test/"), folder("Docs", vec![folder("Deep", vec![link("https://b.test/")])])];
        fresh.today = vec![link("https://c.test/")];
        let mut starter = fresh.clone();
        starter.name = "Work".into();
        let planned = plan(&mut state, Imported { spaces: vec![starter, fresh.clone()], favorites: Vec::new() }, None);
        assert_eq!(planned.links, 6);
        for (space, name, created) in [(&planned.spaces[0], "Work", false), (&planned.spaces[1], "Research", true)] {
            let expected = json!({
                "space": space["space"], "name": name, "icon": "\u{2b50}", "color": "#ff8000",
                "links": 3, "pinnedLinks": 2, "folders": 2, "todayLinks": 1, "created": created
            });
            assert_eq!(space, &expected);
        }
        fresh.theme.color = "#000000".into();
        fresh.icon = "\u{1f319}".into();
        let again = plan(&mut state, Imported { spaces: vec![fresh.clone()], favorites: Vec::new() }, None);
        assert_eq!((&again.spaces[0]["links"], &again.spaces[0]["folders"]), (&json!(0), &json!(0)));
        assert_eq!((&again.spaces[0]["color"], &again.spaces[0]["icon"]), (&json!("#ff8000"), &json!("\u{2b50}")));
        let personal = state.spaces[0].id.clone();
        let chosen = plan(&mut state, Imported { spaces: vec![fresh], favorites: Vec::new() }, Some(&personal));
        assert_eq!(chosen.spaces[0]["color"], json!(Theme::default().color));
    }

    #[test]
    fn result_lines_read_naturally() {
        let value = json!({ "browser": "chrome", "dryRun": false, "links": 3, "spaces": [
            { "name": "Chrome", "icon": "", "color": "#7c6cf2", "pinnedLinks": 2, "folders": 1, "todayLinks": 1 }
        ] });
        assert_eq!(result_line(&value), "ok imported 3 links from chrome into Chrome\n  Chrome #7c6cf2: 2 pinned, 1 in Today, folders: 1");
        assert_eq!(list_lines(&json!({ "sources": [] })), "no browsers found to import from");
    }
}
