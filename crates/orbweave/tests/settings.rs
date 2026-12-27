use std::collections::BTreeSet;
use std::path::Path;

use orbweave::commands::data::settings::{USER_ONLY, agent_refusal, read, reset_key, write};
use orbweave_core::Settings;
use serde_json::{Value, json};

const NEVER_EDITED_BY_HAND: &[&str] = &["backup.schedules", "backup.targets"];
const LISTED_WITH_THE_LOGINS: &str = "page.passkeys";
const CONTROLS: &[&str] = &["toggle", "number", "select", "text", "folder", "engine", "target", "time", "panel", "list"];
const WRITE_DOCS: &str = "ORBWEAVE_WRITE_DOCS";

fn sections() -> Vec<Value> {
    serde_json::from_str(orbweave_ui::settings_fields()).expect("settings-fields.js holds JSON")
}

fn fields() -> Vec<Value> {
    sections().iter().flat_map(|section| section["fields"].as_array().expect("fields").clone()).collect()
}

fn part<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_else(|| panic!("{name} is missing in {value}"))
}

fn keys() -> BTreeSet<String> {
    let fields = fields();
    let keys: BTreeSet<String> = fields.iter().map(|field| part(field, "key").to_owned()).collect();
    assert_eq!(keys.len(), fields.len(), "a setting has two controls");
    keys
}

fn without_control(prefix: &str, value: &Value, known: &BTreeSet<String>, missing: &mut Vec<String>) {
    if known.contains(prefix) || NEVER_EDITED_BY_HAND.contains(&prefix) || prefix == LISTED_WITH_THE_LOGINS {
        return;
    }
    match value.as_object().filter(|entries| !entries.is_empty()) {
        Some(entries) => {
            for (name, child) in entries {
                let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}.{name}") };
                without_control(&key, child, known, missing);
            }
        }
        None => missing.push(prefix.to_owned()),
    }
}

fn defaults() -> Value {
    serde_json::to_value(Settings::default()).expect("settings serialize")
}

#[test]
fn every_setting_has_a_control_in_the_settings_page() {
    let mut missing = Vec::new();
    without_control("", &defaults(), &keys(), &mut missing);
    assert!(missing.is_empty(), "add these to crates/ui/assets/settings-fields.js: {missing:?}");
}

#[test]
fn a_setting_without_a_control_is_reported() {
    let mut settings = defaults();
    settings["tabs"]["brand_new"] = json!(true);
    settings["fresh"] = json!({ "choices": {} });
    let mut missing = Vec::new();
    without_control("", &settings, &keys(), &mut missing);
    assert_eq!(missing, ["fresh.choices", "tabs.brand_new"]);
}

#[test]
fn every_control_has_a_label_a_hint_and_a_real_setting() {
    for field in fields() {
        let key = part(&field, "key");
        assert!(read(&Settings::default(), key).is_ok(), "{key} is not a setting");
        assert!(!part(&field, "label").is_empty() && !part(&field, "hint").is_empty(), "{key} needs a label and a hint");
        assert!(CONTROLS.contains(&part(&field, "type")), "{key} has an unknown control");
        for os in field["on"].as_array().into_iter().flatten() {
            assert!(["macos", "windows", "linux"].contains(&os.as_str().unwrap_or_default()), "{key} names an unknown platform");
        }
    }
    for key in NEVER_EDITED_BY_HAND {
        assert!(read(&Settings::default(), key).is_ok(), "{key} is not a setting");
    }
}

#[test]
fn the_page_knows_the_default_of_every_setting_it_can_put_back() {
    for field in fields() {
        let key = part(&field, "key");
        let stored = field.get("default");
        if ["panel", "time"].contains(&part(&field, "type")) {
            assert!(stored.is_none(), "{key} cannot be put back");
        } else {
            assert_eq!(stored, Some(&read(&Settings::default(), key).expect("a real setting")), "{key} has another default");
        }
        assert!(!part(&field, "words").is_empty(), "{key} needs other words to search for");
    }
}

fn samples(field: &Value) -> Vec<Value> {
    match part(field, "type") {
        "toggle" => vec![json!(true), json!(false)],
        "number" => vec![field["min"].clone(), field["max"].clone()],
        "select" => field["options"].as_array().expect("options").iter().map(|option| option["value"].clone()).collect(),
        "text" if field["nullable"] == true => vec![json!("/tmp/orbweave"), Value::Null],
        "text" => vec![json!("https://example.com/"), json!("")],
        "engine" => vec![json!("ddg")],
        "target" => vec![
            json!({ "kind": "local" }),
            json!({ "kind": "folder", "path": "/tmp/backups" }),
            json!({ "kind": "github", "repo": "example/backups" }),
        ],
        "list" => list_samples(field),
        _ => Vec::new(),
    }
}

fn list_samples(field: &Value) -> Vec<Value> {
    let columns = field["columns"].as_array().expect("columns");
    let sample = |column: &Value| match part(column, "kind") {
        "words" => json!(["say", "page changed"]),
        "select" => column["options"][0]["value"].clone(),
        "origin" => json!("https://example.com"),
        "site" => json!("example.com"),
        "space" => json!("s1"),
        _ => json!("/tmp"),
    };
    let first = sample(&columns[0]);
    match part(field, "shape") {
        "strings" => vec![json!([first]), json!([])],
        "map" => vec![json!({ "s1": sample(&columns[1]) }), json!({})],
        "records" => {
            let mut record = serde_json::Map::new();
            for column in columns {
                record.insert(part(column, "name").to_owned(), sample(column));
            }
            if let Some(switch) = field["switch"].as_str() {
                record.insert(switch.to_owned(), json!(true));
            }
            vec![json!([record]), json!([])]
        }
        shape => panic!("unknown list shape {shape}"),
    }
}

#[test]
fn get_set_and_reset_work_for_every_control() {
    let settings = Settings::default();
    for field in fields() {
        let key = part(&field, "key");
        let default = read(&settings, key).unwrap_or_else(|error| panic!("get {key}: {error:?}"));
        for value in samples(&field) {
            let (changed, _) = write(&settings, key, value.clone()).unwrap_or_else(|error| panic!("set {key} {value}: {error:?}"));
            assert_eq!(read(&changed, key).unwrap_or_default(), value, "{key} was not kept");
            let reset = reset_key(&changed, key).unwrap_or_else(|error| panic!("reset {key}: {error:?}"));
            assert_eq!(read(&reset, key).unwrap_or_default(), default, "{key} was not reset");
        }
    }
}

#[test]
fn agents_need_the_user_for_their_own_limits_and_may_ask_for_the_rest() {
    for field in fields() {
        let key = part(&field, "key");
        let reserved = USER_ONLY.iter().any(|reserved| key == *reserved || key.starts_with(&format!("{reserved}.")));
        for command in ["settings.set", "settings.reset"] {
            assert_eq!(agent_refusal(command, &json!({ "key": key })).is_some(), reserved, "{command} {key}");
        }
        assert!(agent_refusal("settings.get", &json!({ "key": key })).is_none(), "{key} cannot be read");
    }
}

#[test]
fn agents_cannot_reach_people_only_settings_another_way() {
    let refused = |key: &str| agent_refusal("settings.set", &json!({ "key": key })).is_some();
    for key in ["", "general", "general.shortcuts.tab", "boosts", "search_engines", "general.default_search", "general.downloads_dir"] {
        assert!(refused(key), "{key:?}");
    }
    for key in ["appearance", "tabs", "privacy.clean_links", "general.spell_check", "general.short"] {
        assert!(!refused(key), "{key:?}");
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn default_text(field: &Value, value: &Value) -> String {
    let unit = field["unit"].as_str().map(|unit| format!(" {unit}")).unwrap_or_default();
    match value {
        Value::Bool(on) => if *on { "On" } else { "Off" }.to_owned(),
        Value::Number(number) => format!("{number}{unit}"),
        Value::String(text) if text.is_empty() => "Empty".to_owned(),
        Value::String(text) => format!("<code>{}</code>", escape(text)),
        Value::Object(map) if map.contains_key("kind") => format!("<code>{}</code>", escape(part(value, "kind"))),
        Value::Array(items) if !items.is_empty() => {
            let name = |item: &Value| item["name"].as_str().unwrap_or_default().to_owned();
            escape(&items.iter().map(name).collect::<Vec<_>>().join(", "))
        }
        Value::Array(_) | Value::Object(_) => "Empty".to_owned(),
        Value::Null => "Not set".to_owned(),
    }
}

fn values_text(field: &Value) -> String {
    match part(field, "type") {
        "toggle" => "<code>true</code> or <code>false</code>".to_owned(),
        "number" => format!("{} to {}", field["min"], field["max"]),
        "select" => {
            let options = field["options"].as_array().expect("options");
            options
                .iter()
                .map(|option| format!("<code>{}</code>", option["value"].to_string().trim_matches('"')))
                .collect::<Vec<_>>()
                .join(", ")
        }
        "engine" => "Keyword of a search engine".to_owned(),
        "target" => "Destination, as JSON".to_owned(),
        "time" => "Written by orbweave".to_owned(),
        "list" | "panel" => "List, as JSON".to_owned(),
        _ => "Text".to_owned(),
    }
}

fn platform_text(field: &Value) -> String {
    let name = |os: &str| match os {
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    };
    let mut parts = Vec::new();
    if let Some(on) = field["on"].as_array() {
        parts.push(if on.is_empty() {
            "Not available yet.".to_owned()
        } else {
            format!("{} only.", on.iter().filter_map(Value::as_str).map(name).collect::<Vec<_>>().join(" and "))
        });
    }
    parts.extend(field["notes"].as_object().into_iter().flatten().filter_map(|(_, note)| note.as_str().map(escape)));
    parts.iter().map(|part| format!(" {part}")).collect()
}

fn reference_page() -> String {
    let mut page = String::from(
        "title: Settings\n\
         description: Every orbweave setting with its default, the values it takes, where it works, and how to change it by hand, from the command line or through an agent.\n\
         ---\n\
         <p>Every setting has a control in the settings page and a name you can use on the command line. Open the page with <code>orbweave settings show</code>, or type part of a setting's name in the command bar to go straight to it. The search field at the top of the page finds settings in every section, best match first, and knows the words other browsers use. A setting you changed has a mark and a Reset button.</p>\n\
         <pre data-lang=\"sh\" data-title=\"Terminal\"><code>$ orbweave settings get tabs\n\
         $ orbweave settings set tabs.sleep_after_minutes 30\n\
         $ orbweave settings reset tabs.sleep_after_minutes\n\
         $ orbweave settings show --setting appearance.mode</code></pre>\n\
         <p>Changes take effect at once unless the setting says otherwise. Resetting a section or everything keeps your saved logins, addresses, cards and Boosts. Agents can read settings, and can change them after you approve. Passwords, card numbers and tokens are never stored in settings.</p>\n",
    );
    page.push_str(&format!(
        "<p>Only you can change these settings and sections: {}.</p>\n",
        USER_ONLY.iter().map(|key| format!("<code>{key}</code>")).collect::<Vec<_>>().join(", ")
    ));
    for section in sections() {
        let fields = section["fields"].as_array().expect("fields");
        if fields.is_empty() {
            continue;
        }
        page.push_str(&format!(
            "\n<h2>{}</h2>\n{}<table>\n<thead><tr><th>Setting</th><th>Key</th><th>Default</th><th>Values</th></tr></thead>\n<tbody>\n",
            escape(part(&section, "title")),
            section["hint"].as_str().map(|hint| format!("<p>{}</p>\n", escape(hint))).unwrap_or_default()
        ));
        for field in fields {
            let key = part(field, "key");
            let default = read(&Settings::default(), key).expect("a real setting");
            page.push_str(&format!(
                "<tr><td><strong>{}</strong><br>{}{}</td><td><code>{key}</code></td><td>{}</td><td>{}</td></tr>\n",
                escape(part(field, "label")),
                escape(part(field, "hint")),
                platform_text(field),
                default_text(field, &default),
                values_text(field)
            ));
        }
        page.push_str("</tbody>\n</table>\n");
    }
    page.push_str(&format!(
        "\n<h2>Kept by orbweave</h2>\n<p>The backup commands manage {}. See <a href=\"/docs/backups/\">Backups</a>.</p>\n",
        NEVER_EDITED_BY_HAND.iter().map(|key| format!("<code>{key}</code>")).collect::<Vec<_>>().join(" and ")
    ));
    page
}

#[test]
fn the_site_reference_matches_the_settings() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/pages/docs/settings.html");
    let page = reference_page();
    if std::env::var_os(WRITE_DOCS).is_some() {
        std::fs::write(&path, &page).expect("write the settings reference");
    }
    let stored = std::fs::read_to_string(&path).expect("site/pages/docs/settings.html").replace("\r\n", "\n");
    assert!(stored == page, "site/pages/docs/settings.html is out of date; run {WRITE_DOCS}=1 cargo test -p orbweave --test settings");
}
