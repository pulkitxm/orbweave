use std::collections::BTreeMap;

use orbweave_core::{CardEntry, PageSettings, secure_page};
use orbweave_engine::{EvalArgs, Request, js_literal};
use orbweave_platform::{App, WebViewId, World};
use serde::Serialize;
use serde_json::{Value, json};

use super::cards::{card_number, expiry_text, remember_number, still_kept, touch_card};
use super::vault_autofill::{FILL_TIMEOUT, field_ref, offer, still_asking};
use super::{engine, vault_queue};
use crate::browser::Browser;
use crate::error::CommandError;

pub const RULES: &str = include_str!("js/fields.js");
const FILL: &str = include_str!("js/form_fill.js");

const ADDRESS_KINDS: &[&str] = &[
    "name",
    "given-name",
    "family-name",
    "organization",
    "email",
    "tel",
    "street-address",
    "address-line1",
    "address-line2",
    "address-line3",
    "address-level2",
    "address-level1",
    "postal-code",
    "country",
];
const CARD_KINDS: &[&str] = &["cc-name", "cc-number", "cc-exp", "cc-exp-month", "cc-exp-year"];

type Profile = BTreeMap<String, String>;
type Number<'a> = &'a dyn Fn(&str) -> Result<String, CommandError>;
type Values = Vec<(String, &'static str, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Address,
    Card,
}

impl Form {
    fn parse(text: &str) -> Option<Form> {
        match text {
            "address" => Some(Form::Address),
            "card" => Some(Form::Card),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Form::Address => "address",
            Form::Card => "card",
        }
    }

    fn kinds(self) -> &'static [&'static str] {
        match self {
            Form::Address => ADDRESS_KINDS,
            Form::Card => CARD_KINDS,
        }
    }

    fn enabled(self, settings: &PageSettings) -> bool {
        match self {
            Form::Address => settings.autofill_addresses,
            Form::Card => settings.autofill_cards,
        }
    }

    fn still_saved(self, browser: &Browser, id: &str) -> bool {
        match self {
            Form::Address => browser.settings.page.profiles.contains_key(id),
            Form::Card => still_kept(browser, id),
        }
    }

    pub fn allowed_on(self, page: &str) -> bool {
        self == Form::Address || secure_page(page)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    List,
    Fill { id: String, fields: Vec<(String, &'static str)>, document: String },
}

fn parse(form: Form, record: &Value) -> Option<Ask> {
    let text = |key: &str| record.get(key).and_then(Value::as_str).map(str::to_owned);
    match record.get("ask").and_then(Value::as_str)? {
        "list" => Some(Ask::List),
        "fill" => {
            let read = |pair: &Value| {
                let kind = pair.get(1)?.as_str()?;
                Some((field_ref(pair.get(0)?)?, *form.kinds().iter().find(|known| **known == kind)?))
            };
            let fields = record.get("fields")?.as_array()?.iter().map(read).collect::<Option<Vec<_>>>()?;
            Some(Ask::Fill { id: text("id")?, fields, document: text("document")? })
        }
        _ => None,
    }
}

fn address_value(profile: &Profile, kind: &str) -> Option<String> {
    let get = |key: &str| profile.get(key).map(|value| value.trim()).filter(|value| !value.is_empty()).map(str::to_owned);
    let join = |keys: &[&str], mark: &str| {
        let parts: Vec<String> = keys.iter().filter_map(|key| get(key)).collect();
        (!parts.is_empty()).then(|| parts.join(mark))
    };
    let line = |at: usize| get("street-address").and_then(|street| street.lines().nth(at).map(|line| line.trim().to_owned()));
    get(kind)
        .or_else(|| match kind {
            "name" => join(&["given-name", "family-name"], " "),
            "given-name" => get("name").map(|name| name.rsplit_once(' ').map_or(name.clone(), |(given, _)| given.trim().to_owned())),
            "family-name" => get("name").and_then(|name| name.rsplit_once(' ').map(|(_, family)| family.to_owned())),
            "street-address" => join(&["address-line1", "address-line2", "address-line3"], "\n"),
            "address-line1" => line(0),
            "address-line2" => line(1),
            "address-line3" => line(2),
            "country" => get("country-name"),
            _ => None,
        })
        .filter(|value| !value.is_empty())
}

pub fn card_value(card: &CardEntry, kind: &str, number: Number) -> Result<Option<String>, CommandError> {
    Ok(match kind {
        "cc-number" => Some(number(&card.id)?),
        "cc-name" => Some(card.name.clone()).filter(|name| !name.is_empty()),
        "cc-exp" => Some(format!("{}-{:02}", card.exp_year, card.exp_month)),
        "cc-exp-month" => Some(format!("{:02}", card.exp_month)),
        "cc-exp-year" => Some(card.exp_year.to_string()),
        _ => None,
    })
}

fn address_label(name: &str, profile: &Profile) -> String {
    let parts: Vec<String> = ["name", "address-line1", "email"].iter().filter_map(|kind| address_value(profile, kind)).take(2).collect();
    if parts.is_empty() { name.to_owned() } else { format!("{name}: {}", parts.join(", ")) }
}

fn card_label(card: &CardEntry) -> String {
    let name = if card.name.is_empty() { String::new() } else { format!("{}, ", card.name) };
    format!("Card ending in {}, {name}{}", card.last4, expiry_text(card))
}

fn offers(settings: &PageSettings, form: Form) -> Vec<Value> {
    match form {
        Form::Address => settings
            .profiles
            .iter()
            .filter_map(|(name, profile)| {
                let kinds: Vec<&str> = ADDRESS_KINDS.iter().copied().filter(|kind| address_value(profile, kind).is_some()).collect();
                (!kinds.is_empty()).then(|| json!({ "id": name, "label": address_label(name, profile), "kinds": kinds }))
            })
            .collect(),
        Form::Card => {
            let mut cards: Vec<&CardEntry> = settings.cards.iter().collect();
            cards.sort_by_key(|card| std::cmp::Reverse(card.last_used_ms.unwrap_or(0)));
            cards
                .into_iter()
                .map(|card| {
                    let kinds: Vec<&str> = CARD_KINDS.iter().copied().filter(|kind| *kind != "cc-name" || !card.name.is_empty()).collect();
                    json!({ "id": card.id, "label": card_label(card), "kinds": kinds })
                })
                .collect()
        }
    }
}

fn values(
    settings: &PageSettings,
    form: Form,
    id: &str,
    fields: &[(String, &'static str)],
    number: Number,
) -> Result<Values, CommandError> {
    let mut found = Vec::new();
    for (target, kind) in fields {
        let value = match form {
            Form::Address => settings.profiles.get(id).and_then(|profile| address_value(profile, kind)),
            Form::Card => match settings.card(id) {
                Some(card) => card_value(card, kind, number)?,
                None => None,
            },
        };
        if let Some(value) = value {
            found.push((target.clone(), *kind, value));
        }
    }
    Ok(found)
}

#[derive(Serialize)]
pub struct Job<'a> {
    pub origin: &'a str,
    pub document: Option<&'a str>,
    pub private: bool,
    pub timeout: u64,
    pub fields: Values,
}

pub fn job_body(job: &Job) -> String {
    let body = format!("return await {}({}(), {});", FILL.trim_end(), RULES.trim_end(), js_literal(job));
    orbweave_engine::call_body(&Request::Eval(EvalArgs { body, args: Value::Null }))
}

pub fn on_record(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId, page: &str, origin: &str, record: &Value) {
    let Some(form) = record.get("form").and_then(Value::as_str).and_then(Form::parse) else {
        return;
    };
    if !form.enabled(&browser.settings.page) || !form.allowed_on(page) {
        return;
    }
    match parse(form, record) {
        Some(Ask::List) => {
            let entries = offers(&browser.settings.page, form);
            if !entries.is_empty() {
                let answer = json!({ "form": form.name(), "entries": entries });
                offer(browser, app, webview, origin, record, &answer);
            }
        }
        Some(Ask::Fill { id, fields, document }) => fill(browser, tab, form, &id, &fields, origin, &document),
        None => {}
    }
}

fn fill(browser: &mut Browser, tab: &str, form: Form, id: &str, fields: &[(String, &'static str)], origin: &str, document: &str) {
    let (settings, from, wanted) = (browser.settings.page.clone(), id.to_owned(), fields.to_vec());
    let (tab, id, origin, document) = (tab.to_owned(), id.to_owned(), origin.to_owned(), document.to_owned());
    vault_queue::read(
        browser,
        move || values(&settings, form, &from, &wanted, &card_number),
        move |browser, app, fields| match fields {
            _ if !still_asking(browser, &tab, &origin) || !form.enabled(&browser.settings.page) => {}
            _ if !form.still_saved(browser, &id) => {}
            Ok(fields) if fields.is_empty() => {}
            Ok(fields) => put(browser, app, &tab, form, id, fields, &origin, &document),
            Err(error) => crate::commands::browse::window::toast(browser, app, &error.message),
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn put(browser: &mut Browser, app: &mut App, tab: &str, form: Form, id: String, fields: Values, origin: &str, document: &str) {
    if let Some((_, _, number)) = fields.iter().find(|(_, kind, _)| *kind == "cc-number") {
        remember_number(browser, tab, &id, number);
    }
    let job = Job { origin, document: Some(document), private: false, timeout: FILL_TIMEOUT, fields };
    engine::call_eval(
        browser,
        app,
        tab,
        World::Agent,
        job_body(&job),
        Box::new(move |browser, app, result| match (result, form) {
            (Ok(_), Form::Card) => touch_card(browser, &id),
            (Ok(_), Form::Address) => {}
            (Err(_), _) => {
                crate::commands::browse::window::toast(browser, app, &format!("The saved {} could not be filled", form.name()));
            }
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    const NUMBER: &str = "4242424242424242";

    fn profile(fields: &[(&str, &str)]) -> Profile {
        fields.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    fn settings() -> PageSettings {
        let card = |id: &str, name: &str, used: Option<i64>| CardEntry {
            id: id.into(),
            name: name.into(),
            last4: "4242".into(),
            exp_month: 8,
            exp_year: 2031,
            last_used_ms: used,
        };
        let home = profile(&[
            ("given-name", "Ada"),
            ("family-name", "Lovelace"),
            ("street-address", "12 Example Street\nFlat 3"),
            ("country", "GB"),
            ("Shoe size", "38"),
            ("tel", " "),
        ]);
        PageSettings {
            profiles: BTreeMap::from([("home".into(), home), ("odd".into(), profile(&[("Shoe size", "38")]))]),
            cards: vec![card("k1", "", None), card("k2", "Ada Lovelace", Some(5))],
            ..PageSettings::default()
        }
    }

    fn number(id: &str) -> Result<String, CommandError> {
        if id == "k1" { Ok(NUMBER.into()) } else { Err(CommandError::new(ErrorCode::NeedsHuman, "nothing stored")) }
    }

    #[test]
    fn missing_parts_are_worked_out_from_the_others() {
        let home = settings().profiles["home"].clone();
        let value = |kind: &str| address_value(&home, kind);
        assert_eq!(value("name").as_deref(), Some("Ada Lovelace"));
        assert_eq!(value("address-line1").as_deref(), Some("12 Example Street"));
        assert_eq!(value("address-line2").as_deref(), Some("Flat 3"));
        assert_eq!((value("address-line3"), value("tel"), value("email")), (None, None, None));
        let short =
            profile(&[("name", "Ada King Lovelace"), ("address-line1", "1 A St"), ("address-line2", "Unit 2"), ("country-name", "India")]);
        assert_eq!(address_value(&short, "given-name").as_deref(), Some("Ada King"));
        assert_eq!(address_value(&short, "family-name").as_deref(), Some("Lovelace"));
        assert_eq!(address_value(&short, "street-address").as_deref(), Some("1 A St\nUnit 2"));
        assert_eq!(address_value(&short, "country").as_deref(), Some("India"));
        let mononym = profile(&[("name", "Ada")]);
        assert_eq!((address_value(&mononym, "given-name").as_deref(), address_value(&mononym, "family-name")), (Some("Ada"), None));
    }

    #[test]
    fn address_offers_name_the_kinds_they_hold() {
        let offers = offers(&settings(), Form::Address);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0]["id"], "home");
        assert_eq!(offers[0]["label"], "home: Ada Lovelace, 12 Example Street");
        let kinds = ["name", "given-name", "family-name", "street-address", "address-line1", "address-line2", "country"];
        assert_eq!(offers[0]["kinds"], json!(kinds));
    }

    #[test]
    fn card_offers_hold_the_last_four_digits_and_put_the_last_used_first() {
        let offers = offers(&settings(), Form::Card);
        assert_eq!(offers[0]["label"], "Card ending in 4242, Ada Lovelace, 08/2031");
        assert_eq!(offers[1]["label"], "Card ending in 4242, 08/2031");
        assert_eq!(offers[1]["kinds"], json!(["cc-number", "cc-exp", "cc-exp-month", "cc-exp-year"]));
        assert!(!json!(offers).to_string().contains(NUMBER));
    }

    #[test]
    fn cards_need_a_secure_page_and_each_form_has_its_own_switch() {
        for page in ["https://shop.test/pay", "http://127.0.0.1:4000/", "http://localhost/"] {
            assert!(Form::Card.allowed_on(page), "{page}");
        }
        for page in ["http://shop.test/pay", "http://127.shop.test/", "about:blank", ""] {
            assert!(!Form::Card.allowed_on(page), "{page}");
        }
        assert!(Form::Address.allowed_on("http://shop.test/"));
        let off = PageSettings { autofill_cards: false, ..PageSettings::default() };
        assert!(!Form::Card.enabled(&off) && Form::Address.enabled(&off));
    }

    #[test]
    fn records_need_known_kinds_and_plain_refs() {
        let fill = |form: Form, fields: Value| parse(form, &json!({ "ask": "fill", "id": "home", "document": "1.5", "fields": fields }));
        assert_eq!(parse(Form::Card, &json!({ "ask": "list" })), Some(Ask::List));
        assert_eq!(
            fill(Form::Address, json!([["e1", "email"]])),
            Some(Ask::Fill { id: "home".into(), fields: vec![("e1".into(), "email")], document: "1.5".into() })
        );
        assert_eq!(fill(Form::Address, json!([["css:input", "email"]])), None);
        assert_eq!(fill(Form::Address, json!([["e1", "cc-number"]])), None);
        assert_eq!(fill(Form::Card, json!([["e1", "cc-csc"]])), None);
        assert_eq!(fill(Form::Card, json!({ "e1": "cc-number" })), None);
        assert_eq!(parse(Form::Card, &json!({ "ask": "reveal" })), None);
    }

    #[test]
    fn only_asked_fields_get_a_value() {
        let settings = settings();
        let asked = [("e1".to_owned(), "cc-number"), ("e2".to_owned(), "cc-exp"), ("e3".to_owned(), "cc-name")];
        let found = values(&settings, Form::Card, "k1", &asked, &number).unwrap();
        assert_eq!(found, [("e1".into(), "cc-number", NUMBER.into()), ("e2".into(), "cc-exp", "2031-08".into())]);
        assert!(values(&settings, Form::Card, "k2", &asked, &number).is_err());
        assert_eq!(values(&settings, Form::Card, "k2", &asked[1..], &number).unwrap().len(), 2);
        assert!(values(&settings, Form::Card, "k9", &asked, &number).unwrap().is_empty());
        assert!(values(&settings, Form::Address, "nowhere", &[("e1".into(), "name")], &number).unwrap().is_empty());
    }

    #[test]
    fn scripts_quote_their_values_and_never_submit() {
        let job = Job {
            origin: "https://shop.test",
            document: Some("1.5"),
            private: false,
            timeout: 9,
            fields: vec![("e2".into(), "name", "a\"b\u{2028}".into())],
        };
        let body = job_body(&job);
        assert!(body.contains("a\\") && !body.contains('\u{2028}'));
        for script in [RULES, FILL] {
            assert!(script.starts_with('(') && script.trim_end().ends_with("})"));
            assert!(!script.contains("//") && !script.contains("/*") && !script.contains('\u{2014}'));
            assert!(!script.contains(".submit(") && !script.contains("requestSubmit"));
        }
    }
}
