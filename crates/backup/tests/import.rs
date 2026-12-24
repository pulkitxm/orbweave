use orbweave_backup::import::{BookmarkNode, BookmarkRoots};
use orbweave_backup::import::{Browser, Imported, arc, chromium, firefox, import_bytes, lz4, merge_into, safari};
use orbweave_core::{Node, State};

const CHROME: &str = include_str!("fixtures/chrome-bookmarks.json");
const FIREFOX: &[u8] = include_bytes!("fixtures/firefox-bookmarks.jsonlz4");
const SAFARI: &[u8] = include_bytes!("fixtures/safari-bookmarks.plist");
const ARC: &str = include_str!("fixtures/arc-sidebar.json");

fn link(title: &str, url: &str) -> BookmarkNode {
    BookmarkNode::Link { title: title.into(), url: url.into() }
}

fn folder(name: &str, children: Vec<BookmarkNode>) -> BookmarkNode {
    BookmarkNode::Folder { name: name.into(), children }
}

fn urls(nodes: &[Node]) -> Vec<String> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Tab(tab) => out.push(tab.url.clone()),
            Node::Folder(folder) => out.extend(urls(&folder.children)),
        }
    }
    out
}

#[test]
fn chromium_bookmarks_parse_with_folders() {
    let roots = chromium::parse(CHROME).unwrap();
    assert_eq!(
        roots,
        BookmarkRoots {
            bar: vec![
                link("Example Docs", "https://docs.example.com/start"),
                folder("Tools", vec![link("Search", "https://search.example.org/?q=orbweave"), link("Bookmarklet", "javascript:void(0)")]),
            ],
            other: vec![("Other bookmarks".into(), vec![link("Local Page", "file:///Users/example/page.html")])],
        }
    );
    for browser in [Browser::Chrome, Browser::Edge, Browser::Brave] {
        let imported = import_bytes(browser, CHROME.as_bytes()).unwrap();
        assert_eq!(imported.spaces[0].name, browser.label());
        assert_eq!(
            urls(&imported.spaces[0].pinned),
            vec!["https://docs.example.com/start", "https://search.example.org/?q=orbweave", "file:///Users/example/page.html"]
        );
    }
    assert!(chromium::parse("{}").is_err());
}

#[test]
fn firefox_mozlz4_backup_parses() {
    let json = lz4::decompress_moz_lz4(FIREFOX).unwrap();
    assert!(json.starts_with(b"{\"guid\":\"root________\""));
    let roots = firefox::parse(FIREFOX).unwrap();
    assert_eq!(
        roots.bar,
        vec![
            link("Example Wiki", "https://wiki.example.org/Main_Page"),
            folder(
                "Reading",
                vec![
                    link("Example Blog", "https://blog.example.net/post/1"),
                    link("Example Blog Again", "https://blog.example.net/post/2")
                ]
            ),
        ]
    );
    let labels: Vec<&str> = roots.other.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(labels, vec!["Bookmarks Menu", "Mobile Bookmarks"]);
    assert_eq!(firefox::parse(&json).unwrap(), roots);
    let imported = import_bytes(Browser::Firefox, FIREFOX).unwrap();
    let all = urls(&imported.spaces[0].pinned);
    assert_eq!(all.len(), 5);
    assert!(!all.iter().any(|u| u.starts_with("place:")));
    let mut truncated = FIREFOX.to_vec();
    truncated.truncate(FIREFOX.len() - 20);
    assert!(firefox::parse(&truncated).is_err());
}

#[test]
fn safari_binary_plist_parses() {
    let roots = safari::parse(SAFARI).unwrap();
    assert_eq!(
        roots.bar,
        vec![
            link("Example Caf\u{e9}", "https://cafe.example.com/menu"),
            folder("Travel", vec![link("Example Maps", "https://maps.example.org/")])
        ]
    );
    assert_eq!(
        roots.other,
        vec![
            ("Bookmarks Menu".into(), vec![link("Example Menu Item", "https://menu.example.net/")]),
            ("Reading List".into(), vec![link("Example Article", "https://read.example.com/article")]),
        ]
    );
    assert!(safari::parse(CHROME.as_bytes()).is_err());
    assert!(safari::parse(&SAFARI[..SAFARI.len() - 1]).is_err());
}

#[test]
fn arc_sidebar_maps_spaces_pins_and_favorites() {
    let sidebar = arc::parse(ARC).unwrap();
    assert_eq!(sidebar.spaces.len(), 2);
    let research = &sidebar.spaces[0];
    assert_eq!((research.name.as_str(), research.icon.as_str()), ("Research", "\u{1f52c}"));
    assert_eq!(
        research.pinned,
        vec![
            link("Example Papers", "https://papers.example.org/"),
            folder("Datasets", vec![link("Renamed Data", "https://data.example.com/a"), link("Extensions", "arc://extensions")]),
        ]
    );
    assert_eq!(research.unpinned, vec![link("Today", "https://today.example.net/")]);
    assert_eq!(sidebar.spaces[1].name, "Space 2");
    assert_eq!(sidebar.spaces[1].pinned, vec![link("Mail", "https://mail.example.com/")]);
    assert_eq!(sidebar.favorites, vec![link("Calendar", "https://calendar.example.com/")]);

    let imported = import_bytes(Browser::Arc, ARC.as_bytes()).unwrap();
    let space = &imported.spaces[0];
    assert_eq!(urls(&space.pinned), vec!["https://papers.example.org/", "https://data.example.com/a"]);
    assert_eq!(urls(&space.today), vec!["https://today.example.net/"]);
    let Node::Tab(today) = &space.today[0] else { panic!() };
    assert!(today.pinned_url.is_none());
    assert_eq!(imported.favorites[0].url, "https://calendar.example.com/");
    assert!(arc::parse("{\"sidebar\":{\"containers\":[]}}").is_err());
}

#[test]
fn imports_merge_into_existing_state() {
    let mut state = State::default();
    let before = state.spaces.len();
    let mut imported = import_bytes(Browser::Arc, ARC.as_bytes()).unwrap();
    let chrome: Imported = import_bytes(Browser::Chrome, CHROME.as_bytes()).unwrap();
    imported.spaces.extend(chrome.spaces);
    let added = merge_into(&mut state, imported.clone());
    assert_eq!(added.len(), 3);
    assert_eq!(state.spaces.len(), before + 3);
    assert_eq!(state.favorites.len(), 1);
    merge_into(&mut state, imported);
    assert!(state.spaces.iter().any(|s| s.name == "Research (2)"));
    assert_eq!(state.favorites.len(), 1);
    state.sanitize();
    assert_eq!(state.spaces.len(), before + 6);
}
