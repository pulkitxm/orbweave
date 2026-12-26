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
}
