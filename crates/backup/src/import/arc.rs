use super::BookmarkNode;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArcSpace {
    pub name: String,
    pub icon: String,
    pub pinned: Vec<BookmarkNode>,
    pub unpinned: Vec<BookmarkNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArcSidebar {
    pub spaces: Vec<ArcSpace>,
    pub favorites: Vec<BookmarkNode>,
}

struct Items<'a> {
    by_id: HashMap<&'a str, &'a Value>,
    ordered: Vec<&'a Value>,
    expanded: RefCell<HashSet<&'a str>>,
}

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

impl<'a> Items<'a> {
    fn new(list: &'a [Value]) -> Self {
        let ordered: Vec<&Value> = list.iter().filter(|v| v.is_object()).collect();
        let by_id = ordered.iter().filter_map(|v| Some((v.get("id")?.as_str()?, *v))).collect();
        Items { by_id, ordered, expanded: RefCell::new(HashSet::new()) }
    }

    fn children(&self, id: &'a str, depth: usize) -> Vec<BookmarkNode> {
        if depth > MAX_DEPTH || !self.expanded.borrow_mut().insert(id) {
            return Vec::new();
        }
        let explicit: Option<Vec<&Value>> = self
            .by_id
            .get(id)
            .and_then(|item| item.get("childrenIds"))
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(|i| self.by_id.get(i.as_str()?).copied()).collect());
        let children = explicit
            .unwrap_or_else(|| self.ordered.iter().copied().filter(|v| v.get("parentID").and_then(Value::as_str) == Some(id)).collect());
        let mut out = Vec::new();
        for child in children {
            self.push_node(child, depth + 1, &mut out);
        }
        out
    }

    fn push_node(&self, item: &'a Value, depth: usize, out: &mut Vec<BookmarkNode>) {
        let data = item.get("data");
        if let Some(tab) = data.and_then(|d| d.get("tab")) {
            let Some(url) = text(tab.get("savedURL")) else { return };
            let title = text(item.get("title")).or_else(|| text(tab.get("savedTitle"))).unwrap_or_default();
            out.push(BookmarkNode::Link { title: title.to_owned(), url: url.to_owned() });
            return;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else { return };
        if self.expanded.borrow().contains(id) {
            return;
        }
        let children = self.children(id, depth);
        match text(item.get("title")) {
            Some(name) => out.push(BookmarkNode::Folder { name: name.to_owned(), children }),
            None => out.extend(children),
        }
    }
}

fn container_after<'a>(list: Option<&'a Value>, marker: &str) -> Option<&'a str> {
    let list = list?.as_array()?;
    let at = list.iter().position(|v| v.get(marker).is_some() || v.as_str() == Some(marker))?;
    list.get(at + 1)?.as_str()
}

fn icon(space: &Value) -> String {
    let info = space.get("customInfo").and_then(|c| c.get("iconType"));
    text(info.and_then(|i| i.get("emoji_v2"))).or_else(|| text(info.and_then(|i| i.get("emoji")))).unwrap_or_default().to_owned()
}

pub fn parse(json: &str) -> Result<ArcSidebar, String> {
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
    let items = Items::new(item_list);
    let mut sidebar = ArcSidebar::default();
    let spaces = target.get("spaces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    for (n, space) in spaces.iter().filter(|s| s.is_object()).enumerate() {
        let ids = space.get("newContainerIDs").or_else(|| space.get("containerIDs"));
        let fallback = space.get("containerIDs");
        let pinned = container_after(ids, "pinned").or_else(|| container_after(fallback, "pinned"));
        let unpinned = container_after(ids, "unpinned").or_else(|| container_after(fallback, "unpinned"));
        sidebar.spaces.push(ArcSpace {
            name: text(space.get("title")).map(str::to_owned).unwrap_or_else(|| format!("Space {}", n + 1)),
            icon: icon(space),
            pinned: pinned.map(|id| items.children(id, 0)).unwrap_or_default(),
            unpinned: unpinned.map(|id| items.children(id, 0)).unwrap_or_default(),
        });
    }
    for id in target.get("topAppsContainerIDs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        sidebar.favorites.extend(items.children(id, 0));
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
}
