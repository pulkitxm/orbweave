use serde_json::{Value, json};

use crate::browser::Browser;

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
        .filter(|spec| spec.surfaces.palette && !spec.params.iter().any(|field| field.required))
        .map(|spec| json!({ "id": spec.id, "title": spec.title, "summary": spec.summary, "group": spec.group, "shortcut": shortcut_for(spec.id) }))
        .collect();
    for binding in bindings.iter().filter(|binding| binding.args.as_object().is_some_and(|args| !args.is_empty())) {
        if browser.catalogue.registry.get(&binding.command).is_none() {
            continue;
        }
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
