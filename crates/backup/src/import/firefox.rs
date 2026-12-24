use super::lz4::{MOZ_LZ4_MAGIC, decompress_moz_lz4};
use super::{BookmarkNode, BookmarkRoots};
use serde_json::Value;

const CONTAINER: &str = "text/x-moz-place-container";
const PLACE: &str = "text/x-moz-place";

fn node(value: &Value) -> Option<BookmarkNode> {
    let title = value.get("title").and_then(Value::as_str).unwrap_or_default().to_owned();
    match value.get("type").and_then(Value::as_str)? {
        PLACE => Some(BookmarkNode::Link { title, url: value.get("uri")?.as_str()?.to_owned() }),
        CONTAINER => Some(BookmarkNode::Folder { name: title, children: children(value) }),
        _ => None,
    }
}

fn children(value: &Value) -> Vec<BookmarkNode> {
    value.get("children").and_then(Value::as_array).map(|items| items.iter().filter_map(node).collect()).unwrap_or_default()
}

fn root_label(root: &Value) -> Option<(&'static str, bool)> {
    let key = root.get("root").and_then(Value::as_str).or_else(|| root.get("guid").and_then(Value::as_str))?;
    match key {
        "toolbarFolder" | "toolbar_____" => Some(("Bookmarks Toolbar", true)),
        "bookmarksMenuFolder" | "menu________" => Some(("Bookmarks Menu", false)),
        "unfiledBookmarksFolder" | "unfiled_____" => Some(("Other Bookmarks", false)),
        "mobileFolder" | "mobile______" => Some(("Mobile Bookmarks", false)),
        _ => None,
    }
}

pub fn parse_json(json: &[u8]) -> Result<BookmarkRoots, String> {
    let value: Value = serde_json::from_slice(json).map_err(|e| format!("bookmark backup is not valid JSON: {e}"))?;
    let mut out = BookmarkRoots::default();
    for root in value.get("children").and_then(Value::as_array).into_iter().flatten() {
        let Some((label, is_bar)) = root_label(root) else { continue };
        let items = children(root);
        if is_bar {
            out.bar = items;
        } else if !items.is_empty() {
            out.other.push((label.to_owned(), items));
        }
    }
    Ok(out)
}

pub fn parse(data: &[u8]) -> Result<BookmarkRoots, String> {
    if data.starts_with(MOZ_LZ4_MAGIC) { parse_json(&decompress_moz_lz4(data)?) } else { parse_json(data) }
}
