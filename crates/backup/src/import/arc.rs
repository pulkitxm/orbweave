mod export;
mod icon;
mod theme;

use super::BookmarkNode;
use orbweave_core::Theme;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

pub const MAX_DEPTH: usize = 32;
pub const MAX_SPACES: usize = 256;
pub const MAX_ITEMS: usize = 20_000;
const MAX_SPACE_NAME: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct ArcSpace {
    pub name: String,
    pub icon: String,
    pub theme: Option<Theme>,
    pub pinned: Vec<BookmarkNode>,
    pub unpinned: Vec<BookmarkNode>,
}

impl ArcSpace {
    fn new(name: &str, number: usize) -> Self {
        let name: String = name.trim().chars().take(MAX_SPACE_NAME).collect();
        ArcSpace {
            name: if name.is_empty() { format!("Space {number}") } else { name },
            icon: String::new(),
            theme: None,
            pinned: Vec::new(),
            unpinned: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArcSidebar {
    pub spaces: Vec<ArcSpace>,
    pub favorites: Vec<BookmarkNode>,
}

fn too_many(what: &str, limit: usize) -> String {
    format!("the Arc file has more than {limit} {what}")
}

fn too_deep() -> String {
    format!("the Arc file has folders more than {MAX_DEPTH} levels deep")
}

struct Items<'a> {
    by_id: HashMap<&'a str, &'a Value>,
    by_parent: HashMap<&'a str, Vec<&'a Value>>,
    seen: RefCell<HashSet<&'a str>>,
}

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

impl<'a> Items<'a> {
    fn new(list: &'a [Value]) -> Result<Self, String> {
        let objects = || list.iter().filter(|v| v.is_object());
        if objects().count() > MAX_ITEMS {
            return Err(too_many("tabs and folders", MAX_ITEMS));
        }
        let by_id = objects().filter_map(|v| Some((v.get("id")?.as_str()?, v))).collect();
        let mut by_parent: HashMap<&str, Vec<&Value>> = HashMap::new();
        for item in objects() {
            if let Some(parent) = item.get("parentID").and_then(Value::as_str) {
                by_parent.entry(parent).or_default().push(item);
            }
        }
        Ok(Items { by_id, by_parent, seen: RefCell::new(HashSet::new()) })
    }

    fn container(&self, id: Option<&'a str>) -> Result<Vec<BookmarkNode>, String> {
        match id {
            Some(id) if self.seen.borrow_mut().insert(id) => self.children(id, 0),
            _ => Ok(Vec::new()),
        }
    }

    fn children(&self, id: &'a str, depth: usize) -> Result<Vec<BookmarkNode>, String> {
        if depth > MAX_DEPTH {
            return Err(too_deep());
        }
        let explicit: Option<Vec<&Value>> = self
            .by_id
            .get(id)
            .and_then(|item| item.get("childrenIds"))
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(|i| self.by_id.get(i.as_str()?).copied()).collect());
        let children = explicit.unwrap_or_else(|| self.by_parent.get(id).cloned().unwrap_or_default());
        let mut out = Vec::new();
        for child in children {
            self.push_node(child, depth + 1, &mut out)?;
        }
        Ok(out)
    }

    fn push_node(&self, item: &'a Value, depth: usize, out: &mut Vec<BookmarkNode>) -> Result<(), String> {
        let id = item.get("id").and_then(Value::as_str);
        if id.is_some_and(|id| !self.seen.borrow_mut().insert(id)) {
            return Ok(());
        }
        if let Some(tab) = item.get("data").and_then(|d| d.get("tab")) {
            if let Some(url) = text(tab.get("savedURL")) {
                let title = text(item.get("title")).or_else(|| text(tab.get("savedTitle"))).unwrap_or_default();
                out.push(BookmarkNode::Link { title: title.to_owned(), url: url.to_owned() });
            }
            return Ok(());
        }
        let Some(id) = id else { return Ok(()) };
        let children = self.children(id, depth)?;
        match text(item.get("title")) {
            Some(name) => out.push(BookmarkNode::Folder { name: name.to_owned(), children }),
            None => out.extend(children),
        }
        Ok(())
    }
}

fn container_after<'a>(list: Option<&'a Value>, marker: &str) -> Option<&'a str> {
    let list = list?.as_array()?;
    let at = list.iter().position(|v| v.get(marker).is_some() || v.as_str() == Some(marker))?;
    list.get(at + 1)?.as_str()
}

pub fn parse(content: &str) -> Result<ArcSidebar, String> {
    let content = content.trim_start_matches('\u{feff}').trim_start();
    if content.starts_with('{') { parse_sidebar(content) } else { export::parse(content) }
}

fn parse_sidebar(json: &str) -> Result<ArcSidebar, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("StorableSidebar.json is not valid JSON: {e}"))?;
    let containers = value.get("sidebar").and_then(|s| s.get("containers")).and_then(Value::as_array).ok_or("no sidebar containers")?;
    let target = containers
        .iter()
        .position(|c| c.get("global").is_some())
        .and_then(|i| containers.get(i + 1))
        .filter(|c| c.get("spaces").is_some())
        .or_else(|| containers.iter().find(|c| c.get("spaces").is_some()))
        .ok_or("no container with spaces")?;
    let item_list = target.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let items = Items::new(item_list)?;
    let mut sidebar = ArcSidebar::default();
    let spaces = target.get("spaces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    if spaces.iter().filter(|s| s.is_object()).count() > MAX_SPACES {
        return Err(too_many("Spaces", MAX_SPACES));
    }
    for (n, space) in spaces.iter().filter(|s| s.is_object()).enumerate() {
        let ids = space.get("newContainerIDs").or_else(|| space.get("containerIDs"));
        let fallback = space.get("containerIDs");
        let pinned = container_after(ids, "pinned").or_else(|| container_after(fallback, "pinned"));
        let unpinned = container_after(ids, "unpinned").or_else(|| container_after(fallback, "unpinned"));
        sidebar.spaces.push(ArcSpace {
            icon: icon::icon(space),
            theme: theme::theme(space),
            pinned: items.container(pinned)?,
            unpinned: items.container(unpinned)?,
            ..ArcSpace::new(text(space.get("title")).unwrap_or_default(), n + 1)
        });
    }
    for id in target.get("topAppsContainerIDs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        sidebar.favorites.extend(items.container(Some(id))?);
    }
    Ok(sidebar)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_cycles_and_shared_children_terminate() {
        let mut items = vec![serde_json::json!({ "id": "pins", "childrenIds": ["loop", "loop"] })];
        items.push(serde_json::json!({ "id": "loop", "title": "Loop", "childrenIds": ["loop", "loop", "tab"] }));
        items.push(serde_json::json!({ "id": "tab", "data": { "tab": { "savedURL": "https://example.com/" } } }));
        let sidebar = serde_json::json!({
            "sidebar": { "containers": [
                { "global": {} },
                { "spaces": [{ "title": "S", "newContainerIDs": [{ "pinned": {} }, "pins"] }], "items": items }
            ] }
        });
        let started = std::time::Instant::now();
        let parsed = parse(&sidebar.to_string()).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(
            parsed.spaces[0].pinned,
            vec![BookmarkNode::Folder {
                name: "Loop".into(),
                children: vec![BookmarkNode::Link { title: String::new(), url: "https://example.com/".into() }],
            }]
        );
    }

    fn sidebar(spaces: Vec<Value>, items: Vec<Value>) -> String {
        serde_json::json!({ "sidebar": { "containers": [{ "global": {} }, { "spaces": spaces, "items": items }] } }).to_string()
    }

    #[test]
    fn oversized_and_deep_sidebars_are_refused() {
        let space = serde_json::json!({ "title": "S", "newContainerIDs": [{ "pinned": {} }, "0"] });
        let nested = |levels: usize| {
            let items =
                (0..=levels).map(|n| serde_json::json!({ "id": n.to_string(), "title": "F", "childrenIds": [(n + 1).to_string()] }));
            sidebar(vec![space.clone()], items.collect())
        };
        assert!(parse(&nested(MAX_DEPTH)).is_ok());
        assert!(parse(&nested(MAX_ITEMS - 1)).unwrap_err().contains("deep"));
        assert!(parse(&nested(MAX_ITEMS)).unwrap_err().contains("more than"));
        assert!(parse(&sidebar(vec![space.clone(); MAX_SPACES + 1], Vec::new())).unwrap_err().contains("Spaces"));
    }

    #[test]
    fn the_content_decides_the_format() {
        let json = sidebar(vec![serde_json::json!({ "title": "n".repeat(500) })], Vec::new());
        assert_eq!(parse(&format!("\u{feff}\n{json}")).unwrap().spaces[0].name.len(), MAX_SPACE_NAME);
        assert_eq!(parse("\u{feff}# Home\n## Favorites\n- https://example.com/\n").unwrap().spaces[0].name, "Home");
        assert!(parse("{\"sidebar\": ").unwrap_err().contains("not valid JSON"));
    }
}
