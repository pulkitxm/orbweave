pub mod arc;
pub mod chromium;
pub mod firefox;
pub mod locate;
pub mod lz4;
pub mod plist;
pub mod safari;

use crate::error::{Error, Result};
use orbweave_core::{Favorite, Folder, Node, Space, State, Tab, new_id};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookmarkNode {
    Link { title: String, url: String },
    Folder { name: String, children: Vec<BookmarkNode> },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BookmarkRoots {
    pub bar: Vec<BookmarkNode>,
    pub other: Vec<(String, Vec<BookmarkNode>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Chrome,
    Edge,
    Brave,
    Firefox,
    Safari,
    Arc,
}

impl Browser {
    pub const ALL: [Browser; 6] = [Browser::Chrome, Browser::Edge, Browser::Brave, Browser::Firefox, Browser::Safari, Browser::Arc];

    pub fn label(self) -> &'static str {
        match self {
            Browser::Chrome => "Chrome",
            Browser::Edge => "Edge",
            Browser::Brave => "Brave",
            Browser::Firefox => "Firefox",
            Browser::Safari => "Safari",
            Browser::Arc => "Arc",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Browser::ALL.into_iter().find(|b| b.label().eq_ignore_ascii_case(name))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imported {
    pub spaces: Vec<Space>,
    pub favorites: Vec<Favorite>,
}

pub fn importable_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["http://", "https://", "file://"].iter().any(|p| lower.starts_with(p))
}

fn tab(title: &str, url: &str, pinned: bool) -> Tab {
    let mut tab = Tab::new(url.trim());
    tab.title = title.trim().to_owned();
    if pinned {
        tab.pinned_url = Some(tab.url.clone());
    }
    tab
}

pub fn to_nodes(items: &[BookmarkNode], pinned: bool) -> Vec<Node> {
    items
        .iter()
        .filter_map(|item| match item {
            BookmarkNode::Link { title, url } => importable_url(url).then(|| Node::Tab(tab(title, url, pinned))),
            BookmarkNode::Folder { name, children } => {
                let children = to_nodes(children, pinned);
                (!children.is_empty()).then(|| {
                    Node::Folder(Folder { id: new_id("f"), name: name.clone(), collapsed: true, owner: None, color: None, children })
                })
            }
        })
        .collect()
}

pub fn count_links(items: &[BookmarkNode]) -> usize {
    items
        .iter()
        .map(|i| match i {
            BookmarkNode::Link { url, .. } => usize::from(importable_url(url)),
            BookmarkNode::Folder { children, .. } => count_links(children),
        })
        .sum()
}

pub fn space_from_bookmarks(name: &str, roots: &BookmarkRoots) -> Space {
    let mut space = Space::new(name, "");
    space.pinned = to_nodes(&roots.bar, true);
    for (label, items) in &roots.other {
        let children = to_nodes(items, true);
        if !children.is_empty() {
            space.pinned.push(Node::Folder(Folder {
                id: new_id("f"),
                name: label.clone(),
                collapsed: true,
                owner: None,
                color: None,
                children,
            }));
        }
    }
    space
}

fn favorites_from(items: &[BookmarkNode]) -> Vec<Favorite> {
    let mut out = Vec::new();
    for item in items {
        match item {
            BookmarkNode::Link { title, url } if importable_url(url) => {
                out.push(Favorite { id: new_id("v"), url: url.trim().to_owned(), title: title.trim().to_owned(), favicon: None })
            }
            BookmarkNode::Folder { children, .. } => out.extend(favorites_from(children)),
            _ => {}
        }
    }
    out
}

pub fn from_arc(sidebar: &arc::ArcSidebar) -> Imported {
    let spaces = sidebar
        .spaces
        .iter()
        .map(|s| {
            let mut space = Space::new(s.name.as_str(), s.icon.as_str());
            space.pinned = to_nodes(&s.pinned, true);
            space.today = to_nodes(&s.unpinned, false);
            space
        })
        .collect();
    Imported { spaces, favorites: favorites_from(&sidebar.favorites) }
}

pub fn import_bytes(browser: Browser, data: &[u8]) -> Result<Imported> {
    let text = || std::str::from_utf8(data).map_err(|_| Error::Import(format!("{} file is not UTF-8", browser.label())));
    let roots = match browser {
        Browser::Chrome | Browser::Edge | Browser::Brave => chromium::parse(text()?),
        Browser::Firefox => firefox::parse(data),
        Browser::Safari => safari::parse(data),
        Browser::Arc => return arc::parse(text()?).map(|s| from_arc(&s)).map_err(Error::Import),
    }
    .map_err(Error::Import)?;
    Ok(Imported { spaces: vec![space_from_bookmarks(browser.label(), &roots)], favorites: Vec::new() })
}

pub fn import_file(browser: Browser, path: &Path) -> Result<Imported> {
    let data = std::fs::read(path).map_err(|e| Error::Import(format!("could not read {}: {e}", path.display())))?;
    import_bytes(browser, &data)
}

fn unique_name(state: &State, base: &str) -> String {
    let taken = |name: &str| state.spaces.iter().any(|s| s.name.eq_ignore_ascii_case(name));
    if !taken(base) {
        return base.to_owned();
    }
    (2..).map(|n| format!("{base} ({n})")).find(|candidate| !taken(candidate)).unwrap_or_else(|| base.to_owned())
}

pub fn merge_into(state: &mut State, imported: Imported) -> Vec<String> {
    let mut added = Vec::new();
    for mut space in imported.spaces {
        space.name = unique_name(state, &space.name);
        added.push(space.id.clone());
        state.spaces.push(space);
    }
    for favorite in imported.favorites {
        if !state.favorites.iter().any(|f| f.url == favorite.url) {
            state.favorites.push(favorite);
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(title: &str, url: &str) -> BookmarkNode {
        BookmarkNode::Link { title: title.into(), url: url.into() }
    }

    #[test]
    fn mapping_keeps_structure_and_drops_unusable_links() {
        let roots = BookmarkRoots {
            bar: vec![
                link("Example", "https://example.com/"),
                link("Bookmarklet", "javascript:alert(1)"),
                BookmarkNode::Folder { name: "Empty".into(), children: vec![link("Query", "place:sort=8")] },
                BookmarkNode::Folder { name: "Docs".into(), children: vec![link(" Rust ", " https://doc.rust-lang.org/ ")] },
            ],
            other: vec![("Other bookmarks".into(), vec![link("Local", "file:///tmp/a.html")])],
        };
        let space = space_from_bookmarks("Chrome", &roots);
        assert_eq!(space.pinned.len(), 3);
        let Node::Tab(first) = &space.pinned[0] else { panic!() };
        assert_eq!(first.pinned_url.as_deref(), Some("https://example.com/"));
        let Node::Folder(docs) = &space.pinned[1] else { panic!() };
        assert_eq!(docs.name, "Docs");
        let Node::Tab(rust) = &docs.children[0] else { panic!() };
        assert_eq!((rust.title.as_str(), rust.url.as_str()), ("Rust", "https://doc.rust-lang.org/"));
        assert_eq!(count_links(&roots.bar), 2);
    }

    #[test]
    fn merging_renames_clashing_spaces_and_dedupes_favorites() {
        let mut state = State::default();
        let mut imported = Imported { spaces: vec![Space::new("work", ""), Space::new("Work", "")], favorites: vec![] };
        imported.favorites.push(Favorite { id: "v_1".into(), url: "https://a.example/".into(), title: "A".into(), favicon: None });
        imported.favorites.push(Favorite { id: "v_2".into(), url: "https://a.example/".into(), title: "A again".into(), favicon: None });
        let added = merge_into(&mut state, imported);
        assert_eq!(added.len(), 2);
        let names: Vec<&str> = state.spaces.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["Personal", "Work", "work (2)", "Work (3)"]);
        assert_eq!(state.favorites.len(), 1);
    }

    #[test]
    fn browser_names_parse() {
        assert_eq!(Browser::from_name("firefox"), Some(Browser::Firefox));
        assert_eq!(Browser::from_name("ARC"), Some(Browser::Arc));
        assert_eq!(Browser::from_name("netscape"), None);
    }
}
