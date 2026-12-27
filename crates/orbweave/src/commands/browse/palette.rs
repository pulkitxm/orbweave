use orbweave_registry::{CommandSpec, Permission, Registry};
use serde_json::{Value, json};

use super::shortcuts::Binding;
use crate::browser::Browser;

const FILLED_IN: [&str; 2] = ["tab.close", "find.in.page"];
const SEEN: [&str; 7] = ["find.close", "find.next", "find.previous", "tab.view.source", "update.check", "tab.print", "tab.save"];

fn useful(spec: &CommandSpec) -> bool {
    let quiet = matches!(spec.permission, Permission::Read | Permission::Sensitive);
    let complete = spec.surfaces.palette && !spec.params.iter().any(|field| field.required);
    FILLED_IN.contains(&spec.id) || (complete && (!quiet || SEEN.contains(&spec.id)))
}

fn offered(registry: &Registry, binding: &Binding) -> bool {
    binding.args.as_object().is_some_and(|args| !args.is_empty())
        && registry.get(&binding.command).is_some_and(|spec| spec.validate_args(binding.args.clone()).is_ok())
}

pub fn commands_json(browser: &Browser) -> Value {
    let bindings = super::shortcuts::effective(browser);
    let shortcut_for = |id: &str| -> Option<String> {
        bindings
            .iter()
            .find(|binding| binding.command == id && binding.args.as_object().is_none_or(|args| args.is_empty()))
            .and_then(|binding| super::shortcuts::chord_of(binding).map(str::to_owned))
    };
    let mut entries: Vec<Value> = browser
        .catalogue
        .registry
        .commands()
        .filter(|spec| useful(spec))
        .map(|spec| {
            let summary = if FILLED_IN.contains(&spec.id) { spec.title } else { spec.summary };
            json!({ "id": spec.id, "title": spec.title, "summary": summary, "group": spec.group, "shortcut": shortcut_for(spec.id) })
        })
        .collect();
    for binding in bindings.iter().filter(|binding| offered(&browser.catalogue.registry, binding)) {
        entries.push(json!({
            "id": binding.command,
            "args": binding.args,
            "title": binding.title,
            "summary": binding.title,
            "group": binding.group,
            "shortcut": super::shortcuts::chord_of(binding),
        }));
    }
    Value::Array(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::browse::context::{Entry, Target, entries};
    use crate::commands::browse::shortcuts::defaults;

    #[test]
    fn the_command_bar_offers_only_bindings_that_run_as_they_are() {
        let catalogue = crate::catalogue::Catalogue::load();
        let offered: Vec<String> =
            defaults().iter().filter(|binding| offered(&catalogue.registry, binding)).map(|binding| binding.key.clone()).collect();
        assert!(offered.contains(&"space.create".to_owned()) && offered.contains(&"tab.goto.3".to_owned()), "{offered:?}");
        assert!(!offered.iter().any(|key| key.starts_with("space.switch.")), "{offered:?}");
    }

    #[test]
    fn the_command_bar_offers_what_a_person_can_see_and_take_back() {
        let catalogue = crate::catalogue::Catalogue::load();
        let ids: Vec<&str> = catalogue.registry.commands().filter(|spec| useful(spec)).map(|spec| spec.id).collect();
        for id in ["tab.close", "find.in.page", "tab.print", "tab.save", "tab.reopen", "history.show", "update.check"] {
            assert!(ids.contains(&id), "{id} is missing");
        }
        for id in ["history.clear", "settings.reset", "data.clear", "backup.prune", "spaces.list", "capabilities", "history.search"] {
            assert!(!ids.contains(&id), "{id} is offered");
        }
    }

    #[test]
    fn a_command_has_one_name_in_the_menus_and_in_the_command_bar() {
        let catalogue = crate::catalogue::Catalogue::load();
        let title = |id: &str| catalogue.registry.get(id).map(|spec| spec.title);
        let other_as_a_shortcut = ["palette.open", "tab.pin", "agents.pause"];
        let plain = |binding: &&Binding| binding.args.as_object().is_some_and(serde_json::Map::is_empty);
        let differ: Vec<_> = defaults()
            .iter()
            .filter(plain)
            .filter(|binding| !other_as_a_shortcut.contains(&binding.command.as_str()))
            .filter_map(|binding| Some((binding.command.clone(), binding.title.clone(), title(&binding.command)?)))
            .filter(|(_, shown, named)| shown != named)
            .collect();
        assert!(differ.is_empty(), "{differ:#?}");
    }

    #[test]
    fn every_name_a_person_reads_is_in_sentence_case() {
        const NAMES: [&str; 12] =
            ["Space", "Spaces", "Today", "PDF", "Markdown", "HTTP", "Arc", "Brave", "Chrome", "Edge", "Firefox", "Safari"];
        let catalogue = crate::catalogue::Catalogue::load();
        let commands = catalogue.registry.commands().filter(|spec| useful(spec)).map(|spec| spec.title.to_owned());
        let loud: Vec<String> = commands
            .chain(defaults().into_iter().map(|binding| binding.title))
            .chain(page_menu().into_iter().map(|(_, title)| title))
            .filter(|title| title.split(' ').skip(1).any(|word| word.starts_with(char::is_uppercase) && !NAMES.contains(&word)))
            .collect();
        assert!(loud.is_empty(), "{loud:#?}");
    }

    fn page_menu() -> Vec<(String, String)> {
        let link = Target {
            link: Some("https://a.test/x".into()),
            link_text: Some("more".into()),
            image: Some("https://a.test/i.png".into()),
            ..Target::default()
        };
        [Some(false), Some(true)]
            .map(|translation| Target { translation, ..Target::default() })
            .iter()
            .chain([&link])
            .flat_map(|target| entries(target, true, true, None))
            .filter_map(|entry| match entry {
                Entry::Action { title, command, .. } => Some((command, title)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_page_menu_uses_the_names_of_the_other_menus() {
        let bindings = defaults();
        let names: Vec<&str> = bindings.iter().map(|binding| binding.title.as_str()).chain(["Copy clean link"]).collect();
        let plain = entries(&Target { translation: Some(false), ..Target::default() }, true, true, None);
        let unknown: Vec<String> = plain
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Action { title, .. } => Some(title),
                _ => None,
            })
            .filter(|title| !names.contains(&title.as_str()))
            .collect();
        assert!(unknown.is_empty(), "{unknown:#?}");
    }
}
