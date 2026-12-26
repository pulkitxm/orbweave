use orbweave_core::Settings;
use orbweave_core::settings_browse::ThemeMode;
use orbweave_platform::App;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::{Spec, field, invalid, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, Failure};

const MANAGED: &[&str] = &["backup.schedules", "backup.targets", "backup.last_backup_ms"];

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: "settings.get",
                title: "Read settings",
                summary: "Read one setting, a section of settings or all of them",
                when_to_use: "Use to check a setting such as tabs.sleep_after_minutes before explaining behaviour",
                group: "settings",
                cli: &["settings", "get"],
                positionals: &["key"],
                params: vec![Field::optional("key", "Dotted setting name or section such as tabs or tabs.max_awake_tabs", Shape::string())],
                output: Shape::object(vec![
                    Field::required("key", "The setting read, empty for all settings", Shape::string()),
                    Field::required("value", "Its current value", Shape::Any),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[
                    Example { summary: "Read the tab settings", args: r#"{"key":"tabs"}"#, cli: "settings get tabs" },
                    Example { summary: "Read every setting", args: "{}", cli: "settings get" },
                ],
            }
            .build(),
            get,
        )
        .with_text(value_lines),
        Command::new(
            Spec {
                id: "settings.set",
                title: "Change setting",
                summary: "Change one setting by its dotted name",
                when_to_use: "Use to change how the browser behaves; agents need the user's approval, and the agents, backup, page and env sections are for the user only",
                group: "settings",
                cli: &["settings", "set"],
                positionals: &["key", "value"],
                params: vec![
                    Field::required("key", "Dotted setting name such as tabs.sleep_after_minutes", Shape::string()),
                    Field::required("value", "New value; JSON is parsed, anything else is text", Shape::Any),
                ],
                output: Shape::object(vec![
                    Field::required("key", "The setting changed", Shape::string()),
                    Field::required("value", "Its new value", Shape::Any),
                    Field::required("previous", "Its value before", Shape::Any),
                ]),
                permission: Permission::Sensitive,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[
                    Example {
                        summary: "Sleep tabs after 30 minutes",
                        args: r#"{"key":"tabs.sleep_after_minutes","value":30}"#,
                        cli: "settings set tabs.sleep_after_minutes 30",
                    },
                    Example {
                        summary: "Always use dark colors",
                        args: r#"{"key":"appearance.mode","value":"dark"}"#,
                        cli: "settings set appearance.mode dark",
                    },
                ],
            }
            .build(),
            set,
        )
        .with_text(|value| format!("ok {} = {}", field(value, "key"), scalar(&value["value"]))),
        Command::new(
            Spec {
                id: "settings.reset",
                title: "Reset settings",
                summary: "Put one setting, a section or every setting back to its default",
                when_to_use: "Use when a setting was changed by mistake; saved logins, addresses, cards, Boosts, backup targets and schedules are kept unless you name them",
                group: "settings",
                cli: &["settings", "reset"],
                positionals: &["key"],
                params: vec![Field::optional("key", "Dotted setting name or section; leave out to reset everything", Shape::string())],
                output: Shape::object(vec![
                    Field::required("key", "The setting reset, empty for all settings", Shape::string()),
                    Field::required("value", "The default value now in place", Shape::Any),
                ]),
                permission: Permission::Sensitive,
                effects: Effects { idempotent: true, destructive: true, ..Effects::WRITE },
                examples: &[
                    Example { summary: "Reset the tab settings", args: r#"{"key":"tabs"}"#, cli: "settings reset tabs" },
                    Example { summary: "Reset everything", args: "{}", cli: "settings reset" },
                ],
            }
            .build(),
            reset,
        )
        .with_text(|value| {
            let key = field(value, "key");
            if key.is_empty() { "ok settings reset".to_owned() } else { format!("ok {key} reset") }
        }),
    ]
}

pub const USER_ONLY: &[&str] = &[
    "agents",
    "backup",
    "boosts",
    "env",
    "general.default_search",
    "general.downloads_dir",
    "general.shortcuts",
    "page",
    "privacy.safe_browsing",
    "search_engines",
];

fn overlaps(key: &str, reserved: &str) -> bool {
    let within = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
    key.is_empty() || within(key, reserved) || within(reserved, key)
}

pub fn agent_refusal(id: &str, args: &Value) -> Option<CommandError> {
    if id != "settings.set" && id != "settings.reset" {
        return None;
    }
    let key = text(args, "key").unwrap_or_default();
    let reserved = USER_ONLY.iter().find(|reserved| overlaps(key, reserved))?;
    let what = if key.is_empty() { "every setting".to_owned() } else { format!("the {reserved} settings") };
    Some(CommandError::denied(format!("{what} can only be changed by the user")).with_hint("ask_human"))
}

fn pointer(key: &str) -> String {
    if key.is_empty() { String::new() } else { format!("/{}", key.replace('.', "/")) }
}

fn valid_key(key: &str) -> bool {
    key.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

pub fn read(settings: &Settings, key: &str) -> Result<Value, Failure> {
    if !key.is_empty() && !valid_key(key) {
        return Err(invalid(format!("{key:?} is not a setting name")));
    }
    let all = serde_json::to_value(settings).map_err(|e| Failure::Internal(e.to_string()))?;
    all.pointer(&pointer(key))
        .cloned()
        .ok_or_else(|| Failure::Command(CommandError::not_found(format!("there is no setting {key}")).with_hint("settings_get")))
}

fn coerce(current: &Value, value: Value) -> Value {
    match (current, value) {
        (Value::String(_), Value::Number(number)) => Value::String(number.to_string()),
        (Value::String(_), Value::Bool(flag)) => Value::String(flag.to_string()),
        (Value::Number(_), Value::String(text)) => {
            serde_json::from_str::<Value>(text.trim()).ok().filter(Value::is_number).unwrap_or(Value::String(text))
        }
        (Value::Bool(_), Value::String(text)) => match text.as_str() {
            "true" | "on" | "yes" => Value::Bool(true),
            "false" | "off" | "no" => Value::Bool(false),
            _ => Value::String(text),
        },
        (Value::Null, Value::String(text)) if text == "null" => Value::Null,
        (_, value) => value,
    }
}

pub fn write(settings: &Settings, key: &str, value: Value) -> Result<(Settings, Value), Failure> {
    if key.is_empty() || !valid_key(key) {
        return Err(invalid(format!("{key:?} is not a setting name")));
    }
    if MANAGED.iter().any(|managed| key == *managed || key.starts_with(&format!("{managed}."))) {
        return Err(invalid(format!("{key} is managed by the backup commands")));
    }
    let mut all = serde_json::to_value(settings).map_err(|e| Failure::Internal(e.to_string()))?;
    let path = pointer(key);
    let Some(slot) = all.pointer_mut(&path) else {
        return Err(Failure::Command(CommandError::not_found(format!("there is no setting {key}")).with_hint("settings_get")));
    };
    let value = coerce(slot, value);
    *slot = value.clone();
    let updated: Settings = serde_json::from_value(all).map_err(|e| invalid(format!("{key} cannot be {value}: {e}")))?;
    let stored = serde_json::to_value(&updated).map_err(|e| Failure::Internal(e.to_string()))?;
    let kept = stored.pointer(&path).cloned().unwrap_or(Value::Null);
    if !covers(&kept, &value) {
        return Err(invalid(format!("{key} cannot be {value}")));
    }
    Ok((updated, kept))
}

fn covers(kept: &Value, given: &Value) -> bool {
    match (kept, given) {
        (Value::Object(kept), Value::Object(given)) => {
            given.iter().all(|(name, value)| kept.get(name).is_some_and(|stored| covers(stored, value)))
        }
        (Value::Array(kept), Value::Array(given)) => {
            kept.len() == given.len() && kept.iter().zip(given).all(|(stored, value)| covers(stored, value))
        }
        _ => kept == given,
    }
}

pub fn reset_key(settings: &Settings, key: &str) -> Result<Settings, Failure> {
    let defaults = Settings::default();
    if key.is_empty() {
        return Ok(keep_saved(defaults, settings, key));
    }
    let value = read(&defaults, key)?;
    let mut all = serde_json::to_value(settings).map_err(|e| Failure::Internal(e.to_string()))?;
    if let Some(slot) = all.pointer_mut(&pointer(key)) {
        *slot = value;
    }
    let reset: Settings = serde_json::from_value(all).map_err(|e| Failure::Internal(e.to_string()))?;
    Ok(keep_saved(reset, settings, key))
}

fn keep_saved(mut reset: Settings, saved: &Settings, key: &str) -> Settings {
    reset.backup.targets = saved.backup.targets.clone();
    reset.backup.schedules = saved.backup.schedules.clone();
    reset.backup.last_backup_ms = saved.backup.last_backup_ms;
    if key != "boosts" {
        reset.boosts = saved.boosts.clone();
    }
    if !key.starts_with("page.") {
        reset.page.vault = saved.page.vault.clone();
        reset.page.passkeys = saved.page.passkeys.clone();
        reset.page.profiles = saved.page.profiles.clone();
        reset.page.cards = saved.page.cards.clone();
    }
    reset
}

pub fn apply_color_mode(browser: &Browser, app: &mut App) {
    app.set_color_mode(match browser.settings.appearance.mode {
        ThemeMode::System => None,
        ThemeMode::Light => Some(false),
        ThemeMode::Dark => Some(true),
    });
}

fn get(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let key = text(&args, "key").unwrap_or_default().to_owned();
    responder.send(read(&ctx.browser.settings, &key).map(|value| json!({ "key": key, "value": value })));
}

pub fn applied(ctx: &mut Ctx<'_>, settings: Settings) {
    let menu_changed = ctx.browser.settings.general.system_context_menu != settings.general.system_context_menu;
    let spelling_changed = ctx.browser.settings.general.spell_check != settings.general.spell_check;
    let backup_changed = ctx.browser.settings.backup != settings.backup;
    let (old, new) = (&ctx.browser.settings.privacy, &settings.privacy);
    let shields_changed = old.block_trackers != new.block_trackers
        || old.block_cookie_notices != new.block_cookie_notices
        || old.filter_lists != new.filter_lists
        || old.filter_update_hours != new.filter_update_hours;
    let shields_scope = shields_changed
        || ctx.browser.settings.env.block_agent_ads != settings.env.block_agent_ads
        || old.cosmetic_filtering != new.cosmetic_filtering
        || old.shields_off != new.shields_off;
    let signal_changed = old.global_privacy_control != new.global_privacy_control
        || old.fingerprint_protection != new.fingerprint_protection
        || old.clean_links != new.clean_links
        || old.trim_referrer != new.trim_referrer
        || old.webrtc != new.webrtc
        || old.autoplay != new.autoplay
        || old.shields_off != new.shields_off;
    let forget_changed = old.forget_on_close != new.forget_on_close;
    let (old, new) = (&ctx.browser.settings.page, &settings.page);
    let autofill_changed = old.save_passwords != new.save_passwords
        || old.autofill_passwords != new.autofill_passwords
        || old.autofill_addresses != new.autofill_addresses
        || old.autofill_cards != new.autofill_cards
        || old.never_save != new.never_save;
    let http_changed =
        ctx.browser.settings.agents.enabled != settings.agents.enabled || ctx.browser.settings.agents.port != settings.agents.port;
    let shortcuts_changed = ctx.browser.settings.general.shortcuts != settings.general.shortcuts;
    let boosts = (ctx.browser.settings.boosts != settings.boosts).then(|| ctx.browser.settings.boosts.clone());
    ctx.browser.settings = settings;
    apply_color_mode(ctx.browser, ctx.app);
    crate::commands::env::refresh_download_directories(ctx.browser, ctx.app);
    if http_changed {
        crate::server::restart_local(ctx.browser);
    }
    if shortcuts_changed {
        crate::commands::browse::shortcuts::install_menus(ctx.browser, ctx.app);
    }
    if let Some(old) = boosts {
        crate::commands::browse::engines::boosts_replaced(ctx.browser, ctx.app, &old);
    }
    crate::commands::env::shields::apply_privacy(ctx.browser, ctx.app);
    crate::commands::env::bounce::settle(ctx.browser, ctx.app);
    if forget_changed {
        crate::commands::env::forget::sites_changed(ctx.browser);
    }
    if backup_changed {
        super::schedule::reschedule(ctx.browser);
    }
    if shields_changed {
        crate::commands::env::shields::on_start(ctx.browser, ctx.app);
    }
    if shields_scope {
        crate::commands::env::shields::refresh_all(ctx.browser, ctx.app);
    }
    if signal_changed || spelling_changed || autofill_changed || menu_changed {
        for tab in ctx.browser.tabs.live_ids() {
            crate::commands::env::push_config(ctx.browser, ctx.app, &tab);
        }
    }
    ctx.browser.changed();
}

fn set(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let key = text(&args, "key").unwrap_or_default().to_owned();
    let value = args.get("value").cloned().unwrap_or(Value::Null);
    let previous = match read(&ctx.browser.settings, &key) {
        Ok(previous) => previous,
        Err(failure) => return responder.send(Err(failure)),
    };
    responder.send(store(ctx, &key, value).map(|value| json!({ "key": key, "value": value, "previous": previous })));
}

pub fn store(ctx: &mut Ctx<'_>, key: &str, value: Value) -> Result<Value, Failure> {
    let (settings, value) = write(&ctx.browser.settings, key, value)?;
    applied(ctx, settings);
    ctx.browser.events.emit("settings.changed", json!({ "key": key }));
    Ok(value)
}

fn reset(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let key = text(&args, "key").unwrap_or_default().to_owned();
    match reset_key(&ctx.browser.settings, &key) {
        Ok(settings) => {
            let value = read(&settings, &key).unwrap_or(Value::Null);
            applied(ctx, settings);
            ctx.browser.events.emit("settings.changed", json!({ "key": key }));
            responder.ok(json!({ "key": key, "value": value }));
        }
        Err(failure) => responder.send(Err(failure)),
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn flatten(prefix: &str, value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(entries) if !entries.is_empty() => {
            for (key, child) in entries {
                let name = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
                flatten(&name, child, out);
            }
        }
        other => out.push(format!("{prefix} = {}", scalar(other))),
    }
}

pub fn value_lines(value: &Value) -> String {
    let key = field(value, "key");
    let inner = value.get("value").cloned().unwrap_or(Value::Null);
    match &inner {
        Value::Object(_) => {
            let mut lines = Vec::new();
            flatten(key, &inner, &mut lines);
            lines.join("\n")
        }
        Value::Array(_) => serde_json::to_string_pretty(&inner).unwrap_or_default(),
        other => scalar(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_follows_dotted_names() {
        let settings = Settings::default();
        assert_eq!(read(&settings, "tabs.sleep_after_minutes").unwrap(), json!(15));
        assert!(read(&settings, "tabs").unwrap().is_object());
        assert!(read(&settings, "").unwrap().get("agents").is_some());
        assert!(matches!(read(&settings, "tabs.nope"), Err(Failure::Command(_))));
        assert!(matches!(read(&settings, "tabs..x"), Err(Failure::Usage(_))));
    }

    #[test]
    fn writing_coerces_cli_text_to_the_current_type() {
        let settings = Settings::default();
        let (changed, value) = write(&settings, "tabs.sleep_after_minutes", json!("30")).unwrap();
        assert_eq!(value, json!(30));
        assert_eq!(changed.tabs.sleep_after_minutes, 30);
        let (changed, _) = write(&settings, "general.ask_where_to_save", json!("true")).unwrap();
        assert!(changed.general.ask_where_to_save);
        let (changed, _) = write(&settings, "general.new_tab_url", json!(42)).unwrap();
        assert_eq!(changed.general.new_tab_url, "42");
        let (changed, _) = write(&settings, "agents.default_access", json!("read_only")).unwrap();
        assert_eq!(changed.agents.default_access, orbweave_core::AgentAccess::ReadOnly);
        let (changed, _) = write(&settings, "general.downloads_dir", json!("~/Downloads/web")).unwrap();
        assert_eq!(changed.general.downloads_dir.as_deref(), Some("~/Downloads/web"));
    }

    #[test]
    fn writing_rejects_unknown_keys_and_wrong_types() {
        let settings = Settings::default();
        let vault = json!([{ "id": "acme", "origin": "https://acme.test", "username": "ada@example.com", "totp": true }]);
        let (changed, kept) = write(&settings, "page.vault", vault).unwrap();
        assert_eq!(changed.page.vault.len(), 1);
        assert_eq!(kept[0]["username"], json!("ada@example.com"));
        assert!(kept[0].as_object().is_some_and(|entry| entry.contains_key("last_used_ms")), "{kept}");
        assert!(matches!(
            write(&settings, "page.vault", json!([{ "id": "acme", "origin": "https://acme.test", "colour": "red" }])),
            Err(Failure::Usage(_))
        ));
        assert!(matches!(write(&settings, "tabs.nope", json!(1)), Err(Failure::Command(_))));
        assert!(matches!(write(&settings, "tabs.sleep_after_minutes", json!("soon")), Err(Failure::Usage(_))));
        assert!(matches!(write(&settings, "tabs.sleep_after_minutes", json!(-4)), Err(Failure::Usage(_))));
        assert!(matches!(write(&settings, "agents.default_access", json!("readonly")), Err(Failure::Usage(_))));
        assert!(matches!(write(&settings, "backup.schedules", json!([])), Err(Failure::Usage(_))));
        assert!(matches!(write(&settings, "", json!(1)), Err(Failure::Usage(_))));
    }

    #[test]
    fn resetting_restores_defaults_but_keeps_backup_targets() {
        let mut settings = Settings::default();
        settings.tabs.sleep_after_minutes = 99;
        settings.tabs.max_awake_tabs = 3;
        settings.general.new_tab_url = "https://a.test/".into();
        settings.backup.targets.push(orbweave_core::NamedTarget { id: "nas".into(), target: orbweave_core::BackupTarget::Local });
        let one = reset_key(&settings, "tabs.sleep_after_minutes").unwrap();
        assert_eq!(one.tabs.sleep_after_minutes, 15);
        assert_eq!(one.tabs.max_awake_tabs, 3);
        let section = reset_key(&settings, "tabs").unwrap();
        assert_eq!(section.tabs, Settings::default().tabs);
        assert_eq!(section.general.new_tab_url, "https://a.test/");
        let all = reset_key(&settings, "").unwrap();
        assert_eq!(all.general.new_tab_url, "");
        assert_eq!(all.backup.targets.len(), 1);
    }

    #[test]
    fn a_wide_reset_keeps_what_the_user_saved() {
        let mut settings = Settings::default();
        settings.page.vault.push(orbweave_core::settings_page::VaultEntry { id: "acme".into(), ..Default::default() });
        settings.page.passkeys.push(orbweave_core::PasskeyEntry { id: "pk1".into(), ..Default::default() });
        settings.page.profiles.insert("home".into(), Default::default());
        settings.page.cards.push(orbweave_core::settings_page::CardEntry { id: "blue".into(), ..Default::default() });
        settings.boosts = serde_json::from_value(json!([{ "id": "x1", "name": "Quiet", "domain": "a.test", "enabled": true }])).unwrap();
        settings.backup.last_backup_ms = Some(5);
        settings.page.max_parallel = 2;
        for key in ["", "page", "backup"] {
            let reset = reset_key(&settings, key).unwrap();
            assert_eq!(reset.page.vault, settings.page.vault, "{key:?}");
            assert_eq!(reset.page.passkeys, settings.page.passkeys, "{key:?}");
            assert_eq!(reset.page.profiles, settings.page.profiles, "{key:?}");
            assert_eq!(reset.page.cards, settings.page.cards, "{key:?}");
            assert_eq!(reset.boosts, settings.boosts, "{key:?}");
            assert_eq!(reset.backup.last_backup_ms, Some(5), "{key:?}");
        }
        assert_eq!(reset_key(&settings, "page").unwrap().page.max_parallel, 16);
        assert!(reset_key(&settings, "boosts").unwrap().boosts.is_empty());
        assert!(reset_key(&settings, "page.vault").unwrap().page.vault.is_empty());
    }

    #[test]
    fn text_output_flattens_sections() {
        let value = json!({ "key": "privacy", "value": { "https_upgrade": true, "record_history": false } });
        assert_eq!(value_lines(&value), "privacy.https_upgrade = true\nprivacy.record_history = false");
        assert_eq!(value_lines(&json!({ "key": "tabs.max_awake_tabs", "value": 10 })), "10");
    }
}
