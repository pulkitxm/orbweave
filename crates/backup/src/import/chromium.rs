use super::{BookmarkNode, BookmarkRoots};
use serde_json::Value;

const ROOTS: [(&str, &str); 3] = [("bookmark_bar", "Bookmarks bar"), ("other", "Other bookmarks"), ("synced", "Mobile bookmarks")];

fn node(value: &Value) -> Option<BookmarkNode> {
    let name = value.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
    match value.get("type").and_then(Value::as_str)? {
        "url" => Some(BookmarkNode::Link { title: name, url: value.get("url")?.as_str()?.to_owned() }),
        "folder" => Some(BookmarkNode::Folder { name, children: children(value) }),
        _ => None,
    }
}

fn children(value: &Value) -> Vec<BookmarkNode> {
    value.get("children").and_then(Value::as_array).map(|items| items.iter().filter_map(node).collect()).unwrap_or_default()
}

pub fn parse(json: &str) -> Result<BookmarkRoots, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("Bookmarks is not valid JSON: {e}"))?;
    let roots = value.get("roots").ok_or("Bookmarks has no roots")?;
    let mut out = BookmarkRoots::default();
    for (key, label) in ROOTS {
        let Some(root) = roots.get(key) else { continue };
        let items = children(root);
        if key == "bookmark_bar" {
            out.bar = items;
        } else if !items.is_empty() {
            out.other.push((label.to_owned(), items));
        }
    }
    Ok(out)
}
