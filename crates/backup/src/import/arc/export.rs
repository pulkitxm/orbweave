use super::{ArcSidebar, ArcSpace, BookmarkNode, MAX_DEPTH, MAX_ITEMS, MAX_SPACES, too_deep, too_many};
use crate::import::importable_url;

struct Section {
    level: usize,
    name: String,
    children: Vec<BookmarkNode>,
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let name = line.trim_start_matches('#');
    let level = line.len() - name.len();
    (level > 0 && (name.is_empty() || name.starts_with(char::is_whitespace))).then(|| (level, name.trim()))
}

fn close_to(sections: &mut Vec<Section>, level: usize) {
    while sections.len() > 1 && sections.last().is_some_and(|open| open.level >= level) {
        if let Some(Section { name, children, .. }) = sections.pop()
            && let Some(parent) = sections.last_mut()
        {
            parent.children.push(BookmarkNode::Folder { name, children });
        }
    }
}

fn finish(sections: &mut Vec<Section>, sidebar: &mut ArcSidebar) {
    close_to(sections, 0);
    if let Some(space) = sections.pop() {
        sidebar.spaces.push(ArcSpace { pinned: space.children, ..ArcSpace::new(&space.name, sidebar.spaces.len() + 1) });
    }
}

pub fn parse(text: &str) -> Result<ArcSidebar, String> {
    let mut sidebar = ArcSidebar::default();
    let mut sections: Vec<Section> = Vec::new();
    let mut items = 0;
    let mut links = 0;
    let mut first_section = false;
    for line in text.lines().map(str::trim) {
        if let Some((level, name)) = heading(line) {
            if level == 1 {
                finish(&mut sections, &mut sidebar);
                if sidebar.spaces.len() == MAX_SPACES {
                    return Err(too_many("Spaces", MAX_SPACES));
                }
                first_section = true;
            } else if sections.is_empty() {
                continue;
            } else {
                close_to(&mut sections, level);
                if std::mem::take(&mut first_section) && level == 2 && name == "Favorites" {
                    continue;
                }
                if sections.len() > MAX_DEPTH {
                    return Err(too_deep());
                }
                items += 1;
            }
            sections.push(Section { level, name: name.to_owned(), children: Vec::new() });
        } else if let Some(url) = line.strip_prefix("- ").map(str::trim).filter(|url| url.contains(':'))
            && let Some(open) = sections.last_mut()
        {
            open.children.push(BookmarkNode::Link { title: String::new(), url: url.to_owned() });
            items += 1;
            links += usize::from(importable_url(url));
        }
        if items > MAX_ITEMS {
            return Err(too_many("tabs and folders", MAX_ITEMS));
        }
    }
    finish(&mut sections, &mut sidebar);
    if links == 0 {
        return Err("this is neither Arc's StorableSidebar.json nor its Arc Data Export.md with links in it".into());
    }
    Ok(sidebar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(url: &str) -> BookmarkNode {
        BookmarkNode::Link { title: String::new(), url: url.into() }
    }

    fn folder(name: &str, children: Vec<BookmarkNode>) -> BookmarkNode {
        BookmarkNode::Folder { name: name.into(), children }
    }

    #[test]
    fn spaces_favorites_and_nested_folders_are_read() {
        let text = "# Work\r\n\r\n## Favorites\r\n- https://mail.example.com/\r\n\r\n## Projects\r\n- https://example.com/board\r\n\r\n\
                    ### Specs\r\n- https://example.com/spec\r\n\r\n#### Drafts\r\n- https://example.com/draft\r\n\r\n\
                    ## Favorites\r\n- https://example.com/named\r\n\r\n# \r\n\r\n## Favorites\r\n- https://home.example.com/\r\n";
        let sidebar = parse(text).unwrap();
        assert_eq!(sidebar.spaces.len(), 2);
        assert_eq!(sidebar.spaces[0].name, "Work");
        assert_eq!(
            sidebar.spaces[0].pinned,
            vec![
                link("https://mail.example.com/"),
                folder(
                    "Projects",
                    vec![
                        link("https://example.com/board"),
                        folder("Specs", vec![link("https://example.com/spec"), folder("Drafts", vec![link("https://example.com/draft")])]),
                    ]
                ),
                folder("Favorites", vec![link("https://example.com/named")]),
            ]
        );
        assert_eq!(sidebar.spaces[1].name, "Space 2");
        assert_eq!(sidebar.spaces[1].pinned, vec![link("https://home.example.com/")]);
        assert!(sidebar.favorites.is_empty());
    }

    #[test]
    fn skipped_levels_and_stray_lines_do_not_break_the_tree() {
        let text = "- https://lost.example.com/\n## Lost\n# S\ntext\n#### Deep\n- https://a.example.com/\n- not an address\n#tag\n## Next\n- https://b.example.com/";
        let sidebar = parse(text).unwrap();
        assert_eq!(
            sidebar.spaces[0].pinned,
            vec![folder("Deep", vec![link("https://a.example.com/")]), folder("Next", vec![link("https://b.example.com/")])]
        );
    }

    #[test]
    fn hostile_and_unrelated_files_are_refused() {
        for text in ["", "hello", "# Readme\n\nSome text\n- a list\n- note: words", &"#".repeat(1_000_000)] {
            assert!(parse(text).is_err());
        }
        let deep: String = (1..5000).map(|n| format!("{} f\n- https://example.com/\n", "#".repeat(n))).collect();
        assert!(parse(&deep).unwrap_err().contains("deep"));
        assert!(parse(&"# s\n- https://example.com/\n".repeat(MAX_SPACES + 1)).unwrap_err().contains("Spaces"));
        assert!(parse(&format!("# s\n{}", "- https://example.com/\n".repeat(MAX_ITEMS + 1))).unwrap_err().contains("more than"));
        let widest = format!("# s\n{}", "- https://example.com/\n".repeat(MAX_ITEMS));
        assert_eq!(parse(&widest).unwrap().spaces[0].pinned.len(), MAX_ITEMS);
    }
}
