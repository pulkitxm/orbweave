use super::plist::{Value, parse_binary};
use super::{BookmarkNode, BookmarkRoots};

fn title(item: &Value) -> String {
    item.get("Title").and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn node(item: &Value) -> Option<BookmarkNode> {
    match item.get("WebBookmarkType")?.as_str()? {
        "WebBookmarkTypeLeaf" => {
            let url = item.get("URLString")?.as_str()?.to_owned();
            let title = item.get("URIDictionary").and_then(|d| d.get("title")).and_then(Value::as_str).unwrap_or_default().to_owned();
            Some(BookmarkNode::Link { title, url })
        }
        "WebBookmarkTypeList" => Some(BookmarkNode::Folder { name: title(item), children: children(item) }),
        _ => None,
    }
}

fn children(item: &Value) -> Vec<BookmarkNode> {
    item.get("Children").and_then(Value::as_array).map(|items| items.iter().filter_map(node).collect()).unwrap_or_default()
}

pub fn parse(data: &[u8]) -> Result<BookmarkRoots, String> {
    let root = parse_binary(data)?;
    let mut out = BookmarkRoots::default();
    let mut loose = Vec::new();
    for item in root.get("Children").and_then(Value::as_array).unwrap_or_default() {
        let Some(parsed) = node(item) else { continue };
        match (title(item).as_str(), parsed) {
            ("BookmarksBar", BookmarkNode::Folder { children, .. }) => out.bar = children,
            ("BookmarksMenu", BookmarkNode::Folder { children, .. }) if !children.is_empty() => {
                out.other.push(("Bookmarks Menu".into(), children))
            }
            ("com.apple.ReadingList", BookmarkNode::Folder { children, .. }) if !children.is_empty() => {
                out.other.push(("Reading List".into(), children))
            }
            (_, BookmarkNode::Folder { children, .. }) if children.is_empty() => {}
            (_, other) => loose.push(other),
        }
    }
    if !loose.is_empty() {
        out.other.push(("Other Bookmarks".into(), loose));
    }
    Ok(out)
}
