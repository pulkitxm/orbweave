use orbweave_platform::{App, Menu, MenuEntry, MenuItem, StandardItem, WebViewId};
use serde_json::{Value, json};

use super::shortcuts::{Binding, run_binding};
use crate::browser::Browser;
use crate::command::{Caller, Surface};

pub const CONTEXT_BASE: u32 = 3000;
const SEARCH_LABEL_MAX: usize = 24;
pub const LINK_IN_TAB: &str = "context.link.tab";
pub const KEY_NEEDS_HELP: bool = cfg!(target_os = "linux");

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Target {
    pub link: Option<String>,
    pub link_text: Option<String>,
    pub image: Option<String>,
    pub selection: Option<String>,
    pub editable: bool,
    pub translation: Option<bool>,
}

impl Target {
    pub fn from_record(record: &Value) -> Self {
        let text = |key: &str| record.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned);
        let web = |key: &str| text(key).filter(|value| value.starts_with("http://") || value.starts_with("https://"));
        Self {
            link: web("link"),
            link_text: text("linkText"),
            image: web("image"),
            selection: text("selection"),
            editable: record.get("editable").and_then(Value::as_bool).unwrap_or(false),
            translation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Action { key: String, title: String, command: String, args: Value, enabled: bool },
    Edit(StandardItem),
    Separator,
}

pub struct Search {
    pub engine: String,
    pub url: String,
}

#[derive(Default)]
pub struct Open {
    pub webview: Option<WebViewId>,
    pub actions: Vec<Binding>,
}

fn action(key: &str, title: impl Into<String>, command: &str, args: Value) -> Entry {
    Entry::Action { key: key.to_owned(), title: title.into(), command: command.to_owned(), args, enabled: true }
}

fn clipped(text: &str) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= SEARCH_LABEL_MAX {
        return single;
    }
    format!("{}...", single.chars().take(SEARCH_LABEL_MAX).collect::<String>())
}

pub fn entries(target: &Target, back: bool, forward: bool, search: Option<&Search>) -> Vec<Entry> {
    let mut out = Vec::new();
    let group = |items: Vec<Entry>, out: &mut Vec<Entry>| {
        if items.is_empty() {
            return;
        }
        if !out.is_empty() {
            out.push(Entry::Separator);
        }
        out.extend(items);
    };
    if let Some(link) = &target.link {
        group(vec![action(LINK_IN_TAB, "Open link in new tab", "tab.open", json!({ "url": link }))], &mut out);
        let mut copies = vec![action("context.link.copy", "Copy link", "clipboard.copy", json!({ "text": link }))];
        copies.push(action("context.link.clean", "Copy clean link", "clipboard.copy", json!({ "text": super::tabs::clean_link(link) })));
        if let Some(text) = target.link_text.as_ref().filter(|text| *text != link) {
            copies.push(action("context.link.text", "Copy link text", "clipboard.copy", json!({ "text": text })));
        }
        group(copies, &mut out);
        let title = target.link_text.as_deref().unwrap_or_default();
        group(
            vec![action("context.link.reading", "Add link to reading list", "reading.add", json!({ "url": link, "title": title }))],
            &mut out,
        );
    }
    if let Some(image) = &target.image {
        group(
            vec![
                action("context.image.tab", "Open image in new tab", "tab.open", json!({ "url": image, "background": false })),
                action("context.image.copy", "Copy image link", "clipboard.copy", json!({ "text": image })),
            ],
            &mut out,
        );
    }
    if target.editable {
        group(vec![Entry::Edit(StandardItem::Undo), Entry::Edit(StandardItem::Redo)], &mut out);
        group(
            vec![
                Entry::Edit(StandardItem::Cut),
                Entry::Edit(StandardItem::Copy),
                Entry::Edit(StandardItem::Paste),
                Entry::Edit(StandardItem::PasteAndMatchStyle),
                Entry::Edit(StandardItem::SelectAll),
            ],
            &mut out,
        );
    } else if let Some(selection) = target.selection.as_ref().filter(|_| target.link.is_none()) {
        let mut items = vec![action("context.selection.copy", "Copy", "clipboard.copy", json!({ "text": selection }))];
        if let Some(search) = search {
            items.push(action(
                "context.selection.search",
                format!("Search {} for \u{201c}{}\u{201d}", search.engine, clipped(selection)),
                "tab.open",
                json!({ "url": search.url, "background": false }),
            ));
        }
        group(items, &mut out);
    }
    if out.is_empty() {
        let nav = |key: &str, title: &str, verb: &str, enabled: bool| Entry::Action {
            key: key.to_owned(),
            title: title.to_owned(),
            command: "history.nav".to_owned(),
            args: json!({ "action": verb, "wait": false }),
            enabled,
        };
        group(
            vec![
                nav("context.back", "Back", "back", back),
                nav("context.forward", "Forward", "forward", forward),
                nav("context.reload", "Reload", "reload", true),
            ],
            &mut out,
        );
        group(
            vec![
                action("context.save", "Save page as PDF", "tab.save", json!({})),
                action("context.print", "Print", "tab.print", json!({})),
                action("context.copy.url", "Copy link", "tab.copy.url", json!({})),
                action("context.copy.clean", "Copy clean link", "tab.copy.clean", json!({})),
                action("context.reader", "Reader view", "tab.reader", json!({})),
                action("context.reading", "Add to reading list", "reading.add", json!({})),
            ],
            &mut out,
        );
        if let Some(translated) = target.translation {
            let title = if translated { "Show original page" } else { "Translate page" };
            group(vec![action("context.translate", title, "tab.translate", json!({}))], &mut out);
        }
        group(vec![action("context.source", "View source", "tab.view.source", json!({ "open": true }))], &mut out);
    }
    group(vec![action("context.inspect", "Developer tools", "devtools.open", json!({}))], &mut out);
    out
}

pub fn menu(entries: &[Entry]) -> (Menu, Vec<Binding>) {
    let mut items = Vec::new();
    let mut actions = Vec::new();
    for entry in entries {
        match entry {
            Entry::Action { key, title, command, args, enabled } => {
                let id = CONTEXT_BASE + actions.len() as u32;
                actions.push(Binding {
                    key: key.clone(),
                    command: command.clone(),
                    args: args.clone(),
                    title: title.clone(),
                    group: "context",
                    menu: "Context",
                    mac: None,
                    other: None,
                });
                items.push(MenuEntry::Item(MenuItem { id, title: title.clone(), shortcut: None, enabled: *enabled }));
            }
            Entry::Edit(item) => items.push(MenuEntry::Standard(*item)),
            Entry::Separator => items.push(MenuEntry::Separator),
        }
    }
    (Menu { title: String::new(), items }, actions)
}

fn place(record: &Value) -> Option<(f64, f64)> {
    let share = |key: &str| record.get("place")?.get(key)?.as_f64().map(|share| share.clamp(0.0, 1.0));
    Some((share("x")?, share("y")?))
}

pub fn native_menus_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux"))
}

pub fn enabled(browser: &Browser) -> bool {
    native_menus_supported() && !browser.settings.general.system_context_menu
}

pub fn open(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId, record: &Value) {
    let place = place(record);
    if !(enabled(browser) || KEY_NEEDS_HELP && place.is_some())
        || browser.state.find_tab(tab).is_none_or(|(_, entry)| entry.owner.is_some() || entry.background)
    {
        return;
    }
    let mut target = Target::from_record(record);
    target.translation = super::translate::supported().then(|| super::translate::translated(browser, tab));
    let search = target.selection.as_ref().map(|selection| {
        let engine = browser.settings.default_engine();
        Search { engine: engine.name.clone(), url: super::engines::search_url(&engine.url, selection) }
    });
    let list = entries(&target, app.can_go_back(webview), app.can_go_forward(webview), search.as_ref());
    let (menu, actions) = menu(&list);
    let titles: Vec<String> = actions.iter().map(|action| action.title.clone()).collect();
    browser.browse.context = Open { webview: Some(webview), actions };
    let shown = browser.windows.showing(tab).is_some() && !orbweave_platform::is_hidden() && app.popup_menu(webview, menu, place);
    browser.events.emit("context_menu", json!({ "tab": tab, "items": titles, "shown": shown }));
}

pub fn run(browser: &mut Browser, app: &mut App, id: u32) -> bool {
    let Some(index) = id.checked_sub(CONTEXT_BASE) else {
        return false;
    };
    let Some(binding) = browser.browse.context.actions.get(index as usize).cloned() else {
        return false;
    };
    if binding.key == LINK_IN_TAB
        && let (Some(webview), Some(url)) = (browser.browse.context.webview, binding.args.get("url").and_then(Value::as_str))
    {
        super::window::popup(browser, app, webview, url, true, true);
        return true;
    }
    run_binding(browser, app, &binding, Caller::Human(Surface::Menu));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[Entry]) -> Vec<String> {
        list.iter()
            .map(|entry| match entry {
                Entry::Action { key, .. } => key.clone(),
                Entry::Edit(item) => format!("{item:?}"),
                Entry::Separator => "-".to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_plain_page_gets_navigation_save_source_and_inspect() {
        let list = entries(&Target::default(), false, true, None);
        assert_eq!(
            keys(&list),
            [
                "context.back",
                "context.forward",
                "context.reload",
                "-",
                "context.save",
                "context.print",
                "context.copy.url",
                "context.copy.clean",
                "context.reader",
                "context.reading",
                "-",
                "context.source",
                "-",
                "context.inspect"
            ]
        );
        assert!(matches!(&list[0], Entry::Action { enabled: false, .. }));
        assert!(matches!(&list[1], Entry::Action { enabled: true, .. }));
    }

    #[test]
    fn a_page_can_be_translated_and_shown_as_it_was() {
        let title = |translation: Option<bool>| {
            entries(&Target { translation, ..Target::default() }, false, false, None).into_iter().find_map(|entry| match entry {
                Entry::Action { key, title, command, .. } if key == "context.translate" => Some((title, command)),
                _ => None,
            })
        };
        assert_eq!(title(None), None);
        assert_eq!(title(Some(false)), Some(("Translate page".to_owned(), "tab.translate".to_owned())));
        assert_eq!(title(Some(true)), Some(("Show original page".to_owned(), "tab.translate".to_owned())));
    }

    #[test]
    fn links_and_images_get_their_own_groups() {
        let target = Target {
            link: Some("https://a.test/x".into()),
            link_text: Some("Read more".into()),
            image: Some("https://a.test/i.png".into()),
            selection: Some("Read".into()),
            ..Target::default()
        };
        let list = entries(&target, true, true, None);
        assert_eq!(
            keys(&list),
            [
                LINK_IN_TAB,
                "-",
                "context.link.copy",
                "context.link.clean",
                "context.link.text",
                "-",
                "context.link.reading",
                "-",
                "context.image.tab",
                "context.image.copy",
                "-",
                "context.inspect"
            ]
        );
    }

    #[test]
    fn clean_links_leave_tracking_parameters_out() {
        let link = "https://a.test/x?id=7&utm_source=mail&fbclid=abc#part";
        let copied = |link: &str| {
            let list = entries(&Target { link: Some(link.into()), ..Target::default() }, true, true, None);
            let args = |wanted: &str| {
                list.iter().find_map(|entry| match entry {
                    Entry::Action { key, args, .. } if key == wanted => Some(args["text"].clone()),
                    _ => None,
                })
            };
            (args("context.link.copy").unwrap(), args("context.link.clean").unwrap())
        };
        assert_eq!(copied(link), (json!(link), json!("https://a.test/x?id=7#part")));
        assert_eq!(copied("https://a.test/x?id=7"), (json!("https://a.test/x?id=7"), json!("https://a.test/x?id=7")));
    }

    #[test]
    fn selections_copy_and_search_with_the_default_engine() {
        let target = Target { selection: Some("orb weaver spiders".into()), ..Target::default() };
        let search = Search { engine: "DuckDuckGo".into(), url: "https://duckduckgo.com/?q=orb+weaver+spiders".into() };
        let list = entries(&target, true, true, Some(&search));
        assert_eq!(keys(&list), ["context.selection.copy", "context.selection.search", "-", "context.inspect"]);
        let Entry::Action { title, args, .. } = &list[1] else { panic!("search entry") };
        assert_eq!(title, "Search DuckDuckGo for \u{201c}orb weaver spiders\u{201d}");
        assert_eq!(args["url"], "https://duckduckgo.com/?q=orb+weaver+spiders");
    }

    #[test]
    fn editable_fields_get_native_edit_items() {
        let target = Target { editable: true, selection: Some("typed".into()), ..Target::default() };
        let list = entries(&target, true, true, None);
        assert_eq!(keys(&list), ["Undo", "Redo", "-", "Cut", "Copy", "Paste", "PasteAndMatchStyle", "SelectAll", "-", "context.inspect"]);
    }

    #[test]
    fn records_keep_only_web_links_and_trimmed_text() {
        let record = json!({ "link": "javascript:alert(1)", "image": "https://a.test/i.png", "selection": "  hi  ", "editable": false });
        let target = Target::from_record(&record);
        assert_eq!(target.link, None);
        assert_eq!(target.image.as_deref(), Some("https://a.test/i.png"));
        assert_eq!(target.selection.as_deref(), Some("hi"));
    }

    #[test]
    fn menu_ids_follow_the_actions_and_skip_edit_items() {
        let target = Target { editable: true, ..Target::default() };
        let (menu, actions) = menu(&entries(&target, true, true, None));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command, "devtools.open");
        assert!(menu.items.iter().any(|item| matches!(item, MenuEntry::Item(MenuItem { id: CONTEXT_BASE, .. }))));
    }

    #[test]
    fn long_selections_are_clipped_in_the_search_title() {
        assert_eq!(clipped("a b"), "a b");
        assert_eq!(clipped(&"x".repeat(40)), format!("{}...", "x".repeat(SEARCH_LABEL_MAX)));
    }
}
