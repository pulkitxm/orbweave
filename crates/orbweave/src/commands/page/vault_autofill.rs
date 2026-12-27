use orbweave_core::{PageSettings, VaultEntry, origin_allows};
use orbweave_engine::{EvalArgs, Request, js_literal};
use orbweave_platform::{App, UserScript, WebViewId, World};
use serde_json::{Value, json};

use super::form_autofill::{self, RULES};
use super::vault::{remember_secret, secret_value, still_saved, touch};
use super::vault_store::{logins_for_page, site_origin};
use super::{engine, person_page, vault_queue};
use crate::browser::Browser;
use crate::commands::env::{AGENT_HANDLER, js::installer};
use crate::error::CommandError;

const EARLY: &str = include_str!("js/autofill_early.js");
const SCRIPT: &str = include_str!("js/autofill.js");
pub const FILL_TIMEOUT: u64 = 1_500;

pub fn scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    let page = &browser.settings.page;
    let wanted = page.autofill_passwords || page.autofill_addresses || page.autofill_cards;
    if !wanted || !person_page(browser, tab) {
        return Vec::new();
    }
    vec![UserScript { source: installer(EARLY, &config(browser)), world: World::Agent, all_frames: false }]
}

fn config(browser: &Browser) -> Value {
    json!({ "channel": browser.env.channel, "handler": AGENT_HANDLER })
}

fn script(config: &Value) -> String {
    format!("{}({}, {}());\n", SCRIPT.trim_end(), js_literal(config), RULES.trim_end())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Fields {
    Login { username: Option<String>, password: Option<String> },
    Code(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    List { code: bool },
    Fill { id: String, fields: Fields, document: String },
}

pub fn field_ref(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let digits = text.strip_prefix('e')?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.to_owned())
}

fn parse(record: &Value) -> Option<Ask> {
    let text = |key: &str| record.get(key).and_then(Value::as_str).map(str::to_owned);
    match record.get("ask").and_then(Value::as_str)? {
        "list" => Some(Ask::List { code: record.get("code").and_then(Value::as_bool).unwrap_or(false) }),
        "fill" => {
            let given = record.get("fields")?;
            let fields = match given.get("code") {
                Some(boxes) => {
                    let boxes = boxes.as_array()?.iter().map(field_ref).collect::<Option<Vec<String>>>()?;
                    Fields::Code(boxes)
                }
                None => Fields::Login {
                    username: given.get("username").and_then(field_ref),
                    password: given.get("password").and_then(field_ref),
                },
            };
            Some(Ask::Fill { id: text("id")?, fields, document: text("document")? })
        }
        _ => None,
    }
}

fn offers(settings: &PageSettings, page: &str, code: bool) -> Vec<Value> {
    logins_for_page(settings, page)
        .into_iter()
        .filter(|entry| entry.totp || !code)
        .map(|entry| json!({ "id": entry.id, "username": entry.username }))
        .collect()
}

fn login_for_page<'a>(settings: &'a PageSettings, page: &str, id: &str) -> Option<&'a VaultEntry> {
    settings.credential(id).filter(|entry| origin_allows(&entry.origin, page))
}

type Secret<'a> = &'a dyn Fn(&VaultEntry, &str) -> Result<String, CommandError>;

fn values(entry: &VaultEntry, fields: &Fields, secret: Secret) -> Result<Vec<(String, String)>, CommandError> {
    let mut pairs = Vec::new();
    match fields {
        Fields::Login { username, password } => {
            if let Some(target) = username.as_ref().filter(|_| !entry.username.is_empty()) {
                pairs.push((target.clone(), entry.username.clone()));
            }
            if let Some(target) = password {
                pairs.push((target.clone(), secret(entry, "password")?));
            }
        }
        Fields::Code(boxes) if boxes.len() > 1 => {
            let code = secret(entry, "totp")?;
            pairs.extend(boxes.iter().cloned().zip(code.chars().map(String::from)));
        }
        Fields::Code(boxes) => {
            if let Some(target) = boxes.first() {
                pairs.push((target.clone(), secret(entry, "totp")?));
            }
        }
    }
    Ok(pairs)
}

fn answer_script(channel: &str, origin: &str, answer: &Value) -> String {
    format!(
        "const offer = window[{}]; if (location.origin === {} && typeof offer === \"function\") offer({}); return true;",
        js_literal(&format!("{channel}:autofill")),
        js_literal(origin),
        js_literal(answer)
    )
}

pub fn offer(browser: &Browser, app: &mut App, webview: WebViewId, origin: &str, record: &Value, answer: &Value) {
    let loaded = record.get("loaded").and_then(Value::as_bool) == Some(true);
    let load = if loaded { String::new() } else { orbweave_engine::load_script(&browser.page.channel) };
    app.eval(webview, World::Agent, &(load + &answer_script(&browser.env.channel, origin, answer)), Box::new(|_, _| {}));
}

fn fill_script(origin: &str, document: &str, pairs: &[(String, String)]) -> String {
    format!(
        "if (location.origin !== {} || __orbweave.document !== {}) throw new Error(\"the page changed\");\n\
         for (const [ref, value] of {}) await __orbweave.run({{ op: \"fill\", args: {{ ref, value, timeout_ms: {FILL_TIMEOUT} }} }});\n\
         return true;",
        js_literal(origin),
        js_literal(document),
        js_literal(pairs)
    )
}

pub fn still_asking(browser: &Browser, tab: &str, origin: &str) -> bool {
    person_page(browser, tab) && site_origin(&browser.tab_url(tab)).as_deref() == Some(origin)
}

pub fn on_record(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId, record: &Value) {
    if !person_page(browser, tab) {
        return;
    }
    if record.get("ask").and_then(Value::as_str) == Some("script") {
        app.eval(webview, World::Agent, &script(&config(browser)), Box::new(|_, _| {}));
        return;
    }
    let page = browser.tab_url(tab);
    let Some(origin) = site_origin(&page) else {
        return;
    };
    if record.get("form").is_some() {
        return form_autofill::on_record(browser, app, tab, webview, &page, &origin, record);
    }
    let Some(ask) = parse(record).filter(|_| browser.settings.page.autofill_passwords) else {
        return;
    };
    match ask {
        Ask::List { code } => {
            let logins = offers(&browser.settings.page, &page, code);
            if !logins.is_empty() {
                let answer = json!({ "code": code, "logins": logins });
                offer(browser, app, webview, &origin, record, &answer);
            }
        }
        Ask::Fill { id, fields, document } => {
            let Some(entry) = login_for_page(&browser.settings.page, &page, &id).cloned() else {
                return;
            };
            let tab = tab.to_owned();
            vault_queue::read(
                browser,
                move || (values(&entry, &fields, &secret_value), entry, fields),
                move |browser, app, (pairs, entry, fields)| match pairs {
                    _ if !still_asking(browser, &tab, &origin) || !browser.settings.page.autofill_passwords => {}
                    _ if still_saved(browser, &entry).is_err() => {}
                    Ok(pairs) if pairs.is_empty() => {}
                    Ok(pairs) => fill(browser, app, &tab, &entry, &fields, &pairs, &fill_script(&origin, &document, &pairs)),
                    Err(error) => crate::commands::browse::window::toast(browser, app, &error.message),
                },
            );
        }
    }
}

fn fill(browser: &mut Browser, app: &mut App, tab: &str, entry: &VaultEntry, fields: &Fields, pairs: &[(String, String)], script: &str) {
    match fields {
        Fields::Login { password: Some(target), .. } => {
            if let Some((_, password)) = pairs.iter().find(|(field, _)| field == target) {
                remember_secret(browser, tab, password, format!("[vault:{}/password]", entry.id));
            }
        }
        Fields::Login { .. } => {}
        Fields::Code(_) => {
            let code: String = pairs.iter().map(|(_, digits)| digits.as_str()).collect();
            remember_secret(browser, tab, &code, format!("[vault:{}/totp]", entry.id));
        }
    }
    let body = orbweave_engine::call_body(&Request::Eval(EvalArgs { body: script.to_owned(), args: Value::Null }));
    let id = entry.id.clone();
    engine::call_eval(
        browser,
        app,
        tab,
        World::Agent,
        body,
        Box::new(move |browser, app, result| match result {
            Ok(_) => touch(browser, &id),
            Err(_) => crate::commands::browse::window::toast(browser, app, "The saved password could not be filled"),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    #[test]
    fn damaged_requests_only_ever_name_plain_fields() {
        let sources = [
            r#"{"ask":"fill","id":"c1","document":"d","fields":{"username":"e1","password":"e2"}}"#,
            r#"{"ask":"fill","id":"c1","document":"d","fields":{"code":["e1","e2"]}}"#,
            r#"{"ask":"list","code":true}"#,
        ];
        let words: [&[u8]; 9] = [b"\"", b"e", b"\\u0000", b"null", b"{", b"]", b",", b"\"code\":", b"99999999999999999999"];
        let mut rng = crate::mutate::Rng::new(65);
        for round in 0..crate::mutate::rounds(20_000) {
            let damaged = crate::mutate::mutate(&mut rng, sources[round % sources.len()].as_bytes(), &words);
            let Ok(record) = serde_json::from_slice::<Value>(&damaged) else { continue };
            let Some(Ask::Fill { fields, .. }) = parse(&record) else { continue };
            let refs = match &fields {
                Fields::Login { username, password } => username.iter().chain(password).collect::<Vec<_>>(),
                Fields::Code(boxes) => boxes.iter().collect(),
            };
            assert!(refs.iter().all(|field| field.strip_prefix('e').is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))));
            let _ = values(&entry("c2", "https://example.com", "grace", true), &fields, &secret);
        }
    }

    fn entry(id: &str, origin: &str, username: &str, totp: bool) -> VaultEntry {
        VaultEntry { id: id.into(), origin: origin.into(), username: username.into(), totp, last_used_ms: None }
    }

    fn settings() -> PageSettings {
        PageSettings {
            vault: vec![
                entry("c1", "https://example.com", "ada", false),
                entry("c2", "https://example.com", "grace", true),
                entry("c3", "https://other.test", "ada", true),
                entry("c4", "example.com", "bare", false),
            ],
            ..PageSettings::default()
        }
    }

    fn ids(page: &str, code: bool) -> Vec<String> {
        offers(&settings(), page, code).iter().filter_map(|login| login["id"].as_str().map(str::to_owned)).collect()
    }

    fn secret(entry: &VaultEntry, field: &str) -> Result<String, CommandError> {
        match (entry.id.as_str(), field) {
            ("c1" | "c2", "password") => Ok("correct horse".into()),
            ("c2", "totp") => Ok("123456".into()),
            _ => Err(CommandError::new(ErrorCode::NeedsHuman, "nothing stored")),
        }
    }

    fn login(username: Option<&str>, password: Option<&str>) -> Fields {
        Fields::Login { username: username.map(str::to_owned), password: password.map(str::to_owned) }
    }

    #[test]
    fn a_page_is_offered_only_its_own_logins() {
        assert_eq!(ids("https://example.com/login", false), ["c1", "c2", "c4"]);
        assert_eq!(ids("https://other.test/", false), ["c3"]);
        for page in ["http://example.com/login", "https://example.com.evil.test/", "https://notexample.com/", "about:blank", ""] {
            assert!(ids(page, false).is_empty(), "{page}");
        }
    }

    #[test]
    fn offers_hold_ids_and_user_names_and_nothing_else() {
        assert_eq!(offers(&settings(), "https://other.test/", false), [json!({ "id": "c3", "username": "ada" })]);
    }

    #[test]
    fn code_fields_are_offered_only_logins_with_a_code() {
        assert_eq!(ids("https://example.com/verify", true), ["c2"]);
    }

    #[test]
    fn a_choice_is_checked_against_the_current_site_again() {
        let settings = settings();
        let allowed = |page: &str, id: &str| login_for_page(&settings, page, id).is_some();
        assert!(allowed("https://example.com/login", "c1"));
        assert!(!allowed("http://example.com/login", "c1"));
        assert!(!allowed("http://example.com/login", "c4"));
        assert!(!allowed("https://example.com/login", "c3"));
        assert!(!allowed("https://example.com/login", "c9"));
        assert!(!allowed("https://example.com:8443.evil.test/", "c1"));
    }

    #[test]
    fn records_need_known_shapes() {
        assert_eq!(parse(&json!({ "ask": "list" })), Some(Ask::List { code: false }));
        assert_eq!(parse(&json!({ "ask": "list", "code": true })), Some(Ask::List { code: true }));
        let fill = |fields: Value| parse(&json!({ "ask": "fill", "id": "c1", "document": "1.5", "fields": fields }));
        assert_eq!(
            fill(json!({ "username": "e1", "password": "e2" })),
            Some(Ask::Fill { id: "c1".into(), fields: login(Some("e1"), Some("e2")), document: "1.5".into() })
        );
        assert_eq!(
            fill(json!({ "code": ["e3"] })),
            Some(Ask::Fill { id: "c1".into(), fields: Fields::Code(vec!["e3".into()]), document: "1.5".into() })
        );
        assert_eq!(fill(json!({ "code": ["css:input"] })), None);
        assert_eq!(
            fill(json!({ "password": "label:Password" })),
            Some(Ask::Fill { id: "c1".into(), fields: login(None, None), document: "1.5".into() })
        );
        assert_eq!(parse(&json!({ "ask": "fill", "id": "c1", "fields": { "password": "e2" } })), None);
        assert_eq!(parse(&json!({ "ask": "reveal", "id": "c1" })), None);
        assert_eq!(parse(&json!({})), None);
    }

    #[test]
    fn only_the_chosen_fields_get_a_value() {
        let settings = settings();
        let (first, second) = (settings.credential("c1").unwrap(), settings.credential("c2").unwrap());
        let pair = |target: &str, value: &str| (target.to_owned(), value.to_owned());
        assert_eq!(values(first, &login(Some("e1"), Some("e2")), &secret).unwrap(), [pair("e1", "ada"), pair("e2", "correct horse")]);
        assert_eq!(values(settings.credential("c4").unwrap(), &login(Some("e1"), None), &secret).unwrap(), [pair("e1", "bare")]);
        assert_eq!(values(second, &Fields::Code(vec!["e3".into()]), &secret).unwrap(), [pair("e3", "123456")]);
        let boxes: Vec<String> = (1..=6).map(|n| format!("e{n}")).collect();
        let split = values(second, &Fields::Code(boxes), &secret).unwrap();
        assert_eq!((split.len(), &split[0], &split[5]), (6, &pair("e1", "1"), &pair("e6", "6")));
        assert!(values(first, &Fields::Code(vec!["e3".into()]), &secret).is_err());
        assert!(values(settings.credential("c4").unwrap(), &login(None, Some("e2")), &secret).is_err());
        assert!(values(first, &Fields::Code(Vec::new()), &secret).unwrap().is_empty());
    }

    #[test]
    fn page_scripts_are_bound_to_the_site_and_quote_their_values() {
        let answer =
            answer_script("ow-env-1", "https://example.com", &json!({ "logins": offers(&settings(), "https://other.test/", false) }));
        assert!(answer.contains("window[\"ow-env-1:autofill\"]"));
        assert!(answer.contains("location.origin === \"https://example.com\""));
        let fill = fill_script("https://example.com", "1.5", &[("e2".into(), "a\"b\u{2028}".into())]);
        assert!(fill.contains("location.origin !== \"https://example.com\""));
        assert!(fill.contains("__orbweave.document !== \"1.5\""));
        assert!(fill.contains(r#"[["e2","a\"b\u2028"]]"#));
    }

    #[test]
    fn the_script_trusts_only_people() {
        assert!(SCRIPT.starts_with("(function (config, rules) {"));
        assert!(SCRIPT.trim_end().ends_with("})"));
        assert!(EARLY.starts_with("(function (config) {") && EARLY.trim_end().ends_with("})") && EARLY.contains("isTrusted"));
        assert!(!EARLY.contains("//") && !EARLY.contains("/*") && !EARLY.contains('\u{2014}'));
        assert!(!SCRIPT.contains("//") && !SCRIPT.contains("/*") && !SCRIPT.contains('\u{2014}'));
        assert!(SCRIPT.contains("mode: \"closed\""));
        assert!(SCRIPT.contains("isTrusted"));
        assert!(!SCRIPT.contains(".submit(") && !SCRIPT.contains("requestSubmit"));
    }
}
