use orbweave_core::{CardEntry, PageSettings, new_id, secure_page};
use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{ACT, ACTION_TIMEOUT, Access, Live, Then, action_params, display_ref, envelope_shape, text, with_live};
use super::envelope::{Action, envelope_text, finish};
use super::form_autofill::{Form, Job, card_value, job_body};
use super::vault::{remember_secret, vault_spec};
use super::vault_store::{Saved, delete_secret, not_saved, person_only, site_origin, store_secret, stored_secret};
use super::{engine, secrecy, vault_queue};
use crate::browser::Browser;
use crate::command::Command;
use crate::error::{CommandError, ErrorCode, Failure};

pub const NUMBER: &str = "card_number";
const PARTS: &[(&str, &str)] =
    &[("number", "cc-number"), ("name", "cc-name"), ("expiry", "cc-exp"), ("expiry_month", "cc-exp-month"), ("expiry_year", "cc-exp-year")];
const PART_NAMES: &[&str] = &["number", "name", "expiry", "expiry_month", "expiry_year"];
const NAME_DIGITS: usize = 8;

pub fn commands() -> Vec<Command> {
    vec![list(), save(), remove(), reveal(), fill()]
}

fn unusable(message: &str) -> CommandError {
    CommandError::new(ErrorCode::NotActionable, message)
}

pub fn still_kept(browser: &Browser, id: &str) -> bool {
    browser.settings.page.card(id).is_some() && !browser.page.vault_queue.leaving(id)
}

fn missing(id: &str) -> CommandError {
    CommandError::not_found(format!("no saved card {id}")).with_hint("cards_list")
}

pub fn parse_number(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if !(12..=19).contains(&digits.len()) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(at, byte)| {
            let digit = u32::from(byte - b'0') * if at % 2 == 1 { 2 } else { 1 };
            digit / 10 + digit % 10
        })
        .sum();
    (sum.is_multiple_of(10)).then_some(digits)
}

pub fn parse_expiry(raw: &str) -> Option<(u8, u16)> {
    let (month, year) = raw.trim().split_once('/')?;
    let (month, year) = (month.trim(), year.trim());
    if !month.bytes().chain(year.bytes()).all(|byte| byte.is_ascii_digit()) || !matches!(year.len(), 2 | 4) {
        return None;
    }
    let month: u8 = month.parse().ok().filter(|month| (1..=12).contains(month))?;
    let year: u16 = year.parse().ok()?;
    Some((month, if year < 100 { 2000 + year } else { year }))
}

fn spellings(number: &str) -> Vec<String> {
    let sizes: &[usize] = if number.len() == 15 { &[4, 6, 5] } else { &[4, 4, 4, 4, 4] };
    let mut rest = number;
    let mut groups = Vec::new();
    for size in sizes {
        let (group, tail) = rest.split_at((*size).min(rest.len()));
        rest = tail;
        if !group.is_empty() {
            groups.push(group);
        }
    }
    ["", " ", "-", "+", "%20", "\u{a0}"].iter().map(|mark| groups.join(mark)).collect()
}

pub fn remember_number(browser: &mut Browser, tab: &str, id: &str, number: &str) {
    for spelling in spellings(number) {
        remember_secret(browser, tab, &spelling, format!("[card:{id}/number]"));
    }
}

pub fn card_number(id: &str) -> Result<String, CommandError> {
    stored_secret(id, NUMBER)?.ok_or_else(|| {
        CommandError::new(ErrorCode::NeedsHuman, format!("the number of card {id} is not in the keychain"))
            .with_hint("ask the user to save the card again")
    })
}

#[derive(Default)]
struct Given<'a> {
    id: Option<&'a str>,
    number: Option<&'a str>,
    name: Option<&'a str>,
    expiry: Option<&'a str>,
}

fn known_card(settings: &PageSettings, number: &str) -> Result<Option<String>, CommandError> {
    for card in settings.cards.iter().filter(|card| number.ends_with(&card.last4)) {
        if stored_secret(&card.id, NUMBER)?.as_deref() == Some(number) {
            return Ok(Some(card.id.clone()));
        }
    }
    Ok(None)
}

fn save_card(settings: &mut PageSettings, given: &Given) -> Result<(CardEntry, Saved), CommandError> {
    let number = match given.number {
        Some(raw) => Some(parse_number(raw).ok_or_else(|| unusable("that is not a valid card number"))?),
        None => None,
    };
    let expiry = match given.expiry {
        Some(raw) => Some(parse_expiry(raw).ok_or_else(|| unusable("the expiry date reads MM/YYYY"))?),
        None => None,
    };
    let name = given.name.map(str::trim);
    if name.is_some_and(|name| name.chars().filter(char::is_ascii_digit).count() >= NAME_DIGITS) {
        return Err(unusable("the name on a card cannot hold a number"));
    }
    let known = match (given.id, &number) {
        (Some(id), _) => Some(settings.card(id).ok_or_else(|| missing(id))?.id.clone()),
        (None, Some(number)) => known_card(settings, number).map_err(not_saved("card number"))?,
        (None, None) => return Err(unusable("a card needs a number")),
    };
    let before = known.as_deref().and_then(|id| settings.card(id)).cloned();
    let mut card = match (&before, expiry) {
        (Some(card), _) => card.clone(),
        (None, Some(_)) => CardEntry { id: new_id("card"), ..CardEntry::default() },
        (None, None) => return Err(unusable("a card needs an expiry date")),
    };
    if let Some(name) = name {
        card.name = name.to_owned();
    }
    if let Some((month, year)) = expiry {
        (card.exp_month, card.exp_year) = (month, year);
    }
    let mut stored = false;
    if let Some(number) = &number {
        stored = before.is_none() || stored_secret(&card.id, NUMBER).map_err(not_saved("card number"))?.as_deref() != Some(number);
        if stored {
            store_secret(&card.id, NUMBER, number).map_err(not_saved("card number"))?;
        }
        card.last4 = number[number.len() - 4..].to_owned();
    }
    let Some(slot) = settings.cards.iter_mut().find(|entry| entry.id == card.id) else {
        settings.cards.push(card.clone());
        return Ok((card, Saved::Added));
    };
    let saved = if stored || *slot != card { Saved::Updated } else { Saved::Unchanged };
    *slot = card.clone();
    Ok((card, saved))
}

fn remove_card(settings: &mut PageSettings, id: &str) -> Result<CardEntry, CommandError> {
    let position = settings.cards.iter().position(|card| card.id == id).ok_or_else(|| missing(id))?;
    delete_secret(id, NUMBER)?;
    Ok(settings.cards.remove(position))
}

pub fn expiry_text(card: &CardEntry) -> String {
    format!("{:02}/{}", card.exp_month, card.exp_year)
}

fn card_value_of(card: &CardEntry) -> Value {
    json!({ "id": card.id, "name": card.name, "last4": card.last4, "expiry": expiry_text(card) })
}

fn card_fields() -> Vec<Field> {
    vec![
        Field::required("id", "Card id", Shape::string()),
        Field::required("name", "Name on the card", Shape::string()),
        Field::required("last4", "Last four digits", Shape::string()),
        Field::required("expiry", "Expiry date as MM/YYYY", Shape::string()),
    ]
}

fn card_line(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} ending in {} {} {}", field("id"), field("last4"), field("expiry"), field("name")).trim_end().to_owned()
}

fn id_field() -> Field {
    Field::required("id", "Card id from cards_list", Shape::string())
}

fn list() -> Command {
    let spec = CommandSpec {
        output: Shape::object(vec![Field::required("cards", "Cards without their numbers", Shape::array(Shape::object(card_fields())))]),
        examples: &[Example { summary: "List saved cards", args: r#"{}"#, cli: "cards list" }],
        ..vault_spec(
            "cards.list",
            &["cards", "list"],
            "List cards",
            "List saved payment cards: id, name, last four digits and expiry, never the number",
            "Use to pick a card id for card_fill",
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let cards: Vec<Value> = ctx.browser.settings.page.cards.iter().map(card_value_of).collect();
        responder.ok(json!({ "cards": cards }));
    })
    .with_text(|value| {
        let lines: Vec<String> = value.get("cards").and_then(Value::as_array).into_iter().flatten().map(card_line).collect();
        if lines.is_empty() { "no saved cards".into() } else { lines.join("\n") }
    })
}

fn save() -> Command {
    let mut output = card_fields();
    output.push(Field::required("status", "added, updated or unchanged", Shape::string()));
    let spec = CommandSpec {
        params: vec![
            Field::optional("id", "Card to change; leave out to add one", Shape::string()),
            Field::optional("cardNumber", "Card number, kept in the system keychain", Shape::string()),
            Field::optional("name", "Name on the card", Shape::string()),
            Field::optional("expiry", "Expiry date as MM/YYYY", Shape::string()),
        ],
        output: Shape::object(output),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Change the expiry date of a card",
            args: r#"{"id":"card_1","expiry":"08/2031"}"#,
            cli: "card save --id card_1 --expiry 08/2031",
        }],
        ..vault_spec(
            "card.save",
            &["card", "save"],
            "Save card",
            "Add or change a payment card; the number goes to the system keychain and the security code is never kept",
            "Only for people; agents use card_fill with a saved card",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        vault_queue::change(
            ctx.browser,
            move |settings| {
                let given = |key: &str| text(&args, key);
                save_card(settings, &Given { id: given("id"), number: given("cardNumber"), name: given("name"), expiry: given("expiry") })
            },
            |_browser, _app, saved| {
                responder.result(saved.map(|(card, saved)| {
                    let mut value = card_value_of(&card);
                    value["status"] = json!(saved.as_str());
                    value
                }));
            },
        );
    })
    .with_text(|value| format!("{} {}", value.get("status").and_then(Value::as_str).unwrap_or_default(), card_line(value)))
}

fn remove() -> Command {
    let spec = CommandSpec {
        positionals: &["id"],
        params: vec![id_field()],
        output: Shape::object(card_fields()),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example { summary: "Remove a card", args: r#"{"id":"card_1"}"#, cli: "card remove card_1" }],
        ..vault_spec(
            "card.remove",
            &["card", "remove"],
            "Remove card",
            "Delete a saved payment card and its number from the system keychain",
            "Use when the user no longer wants a card kept",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        vault_queue::remove(ctx.browser, text(&args, "id").unwrap_or_default().to_owned(), remove_card, |_browser, _app, removed| {
            responder.result(removed.map(|card| card_value_of(&card)))
        });
    })
    .with_text(|value| format!("removed {}", card_line(value)))
}

fn reveal() -> Command {
    let spec = CommandSpec {
        positionals: &["id"],
        params: vec![id_field()],
        output: Shape::object(vec![Field::required("number", "The saved card number", Shape::string())]),
        permission: Permission::Admin,
        effects: Effects::READ,
        examples: &[Example { summary: "Show a saved card number", args: r#"{"id":"card_1"}"#, cli: "card reveal card_1" }],
        ..vault_spec(
            "card.reveal",
            &["card", "reveal"],
            "Show card number",
            "Show a saved card number to the person at the keyboard; agents are always refused",
            "Only for people; agents use card_fill, which never returns the number",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        if let Err(error) = person_only(ctx.caller, "see a saved card number") {
            return responder.fail(error);
        }
        let id = text(&args, "id").unwrap_or_default().to_owned();
        if ctx.browser.settings.page.card(&id).is_none() {
            return responder.fail(missing(&id));
        }
        vault_queue::read(
            ctx.browser,
            move || card_number(&id),
            |_browser, _app, number| responder.result(number.map(|number| json!({ "number": number }))),
        );
    })
    .with_text(|value| value.get("number").and_then(Value::as_str).unwrap_or_default().to_owned())
}

pub fn touch_card(browser: &mut Browser, id: &str) {
    if let Some(card) = browser.settings.page.cards.iter_mut().find(|card| card.id == id) {
        card.last_used_ms = Some(orbweave_sys::now_ms());
        browser.changed();
    }
}

fn frame_allowed(page: &str, top: &str, frame: Option<&str>) -> Result<String, CommandError> {
    let origin = site_origin(page).filter(|_| secure_page(page));
    let Some(origin) = origin.filter(|origin| origin == top) else {
        return Err(CommandError::denied("cards are filled only on https pages").with_hint("ask the user to pay"));
    };
    if frame != Some(top) {
        return Err(CommandError::denied("the field sits in a frame from another site").with_hint("ask the user to pay"));
    }
    Ok(origin)
}

fn fill_part(browser: &mut Browser, app: &mut App, live: Live, target: &str, card: CardEntry, kind: &'static str, done: Then<Value>) {
    let tab = live.tab.clone();
    engine::call(
        browser,
        app,
        &live.tab.clone(),
        "origin",
        json!({ "target": target }),
        Box::new(move |browser, app, found| {
            let found = match found {
                Ok(found) => found,
                Err(failure) => return done(browser, app, Err(failure)),
            };
            let get = |key: &str| found.get(key).and_then(Value::as_str);
            let origin = match frame_allowed(&browser.tab_url(&tab), get("top").unwrap_or_default(), get("origin")) {
                Ok(origin) => origin,
                Err(error) => return done(browser, app, Err(Failure::Command(error))),
            };
            let field = get("ref").unwrap_or_default().to_owned();
            let (from, id) = (card.clone(), card.id.clone());
            vault_queue::read_for_page(
                browser,
                &live,
                move || card_value(&from, kind, &card_number).map(Option::unwrap_or_default),
                move |browser| if still_kept(browser, &id) { Ok(()) } else { Err(missing(&id)) },
                Box::new(move |browser, app, value| match value {
                    Ok(value) => put_part(browser, app, tab, field, origin, card, (kind, value), done),
                    Err(failure) => done(browser, app, Err(failure)),
                }),
            );
        }),
    );
}

#[allow(clippy::too_many_arguments)]
fn put_part(
    browser: &mut Browser,
    app: &mut App,
    tab: String,
    field: String,
    origin: String,
    card: CardEntry,
    (kind, value): (&'static str, String),
    done: Then<Value>,
) {
    if kind == "cc-number" {
        if let Err(error) = secrecy::hold_secret(browser, &tab) {
            return done(browser, app, Err(Failure::Command(error)));
        }
        remember_number(browser, &tab, &card.id, &value);
    }
    let job = Job {
        origin: &origin,
        document: None,
        private: kind == "cc-number",
        timeout: ACTION_TIMEOUT,
        fields: vec![(field.clone(), kind, value)],
    };
    engine::call_eval(
        browser,
        app,
        &tab,
        orbweave_platform::World::Agent,
        job_body(&job),
        Box::new(move |browser, app, result| {
            let result = match result {
                Ok(_) => {
                    touch_card(browser, &card.id);
                    Ok(json!({ "ref": display_ref(&field), "card": card.id, "field": kind, "filled": true }))
                }
                Err(_) => Err(Failure::Command(unusable("the card could not be filled into that field").with_hint("form_describe"))),
            };
            done(browser, app, result);
        }),
    );
}

fn fill() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![
            Field::required("target", "Field to fill", Shape::string()),
            Field::required("id", "Card id from cards_list", Shape::string()),
            Field::optional("field", "Which part of the card to fill", Shape::one_of(PART_NAMES)).with_default(json!("number")),
        ]),
        output: envelope_shape(Vec::new()),
        permission: Permission::Sensitive,
        effects: ACT,
        examples: &[Example {
            summary: "Fill a card number",
            args: r#"{"target":"label:Card number","id":"card_1"}"#,
            cli: "card fill \"label:Card number\" --id card_1",
        }],
        ..vault_spec(
            "card.fill",
            &["card", "fill"],
            "Card fill",
            "Fill one field from a saved payment card; the number never comes back",
            "Use on a payment form once the user agreed to pay; the user types the security code",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let target = text(&args, "target").unwrap_or_default().to_owned();
        let id = text(&args, "id").unwrap_or_default();
        let part = text(&args, "field").unwrap_or("number");
        let kind = PARTS.iter().find(|(name, _)| *name == part).map_or("cc-number", |(_, kind)| kind);
        let Some(card) = ctx.browser.settings.page.card(id).cloned() else {
            return responder.fail(missing(id));
        };
        with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
            if !Form::Card.allowed_on(&browser.tab_url(&live.tab)) {
                return responder.fail(CommandError::denied("cards are filled only on https pages").with_hint("ask the user to pay"));
            }
            let action = match Action::new(browser, live.clone(), "card_fill", target.clone(), &args) {
                Ok(action) => action,
                Err(failure) => return responder.send(Err(failure)),
            };
            fill_part(
                browser,
                app,
                live,
                &target,
                card,
                kind,
                Box::new(move |browser, app, result| finish(browser, app, action, result, responder)),
            );
        });
    })
    .with_text(envelope_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBER_TYPED: &str = "4242 4242 4242 4242";

    fn settings() -> PageSettings {
        let card =
            CardEntry { id: "k1".into(), name: "Ada".into(), last4: "4242".into(), exp_month: 8, exp_year: 2031, last_used_ms: None };
        PageSettings { cards: vec![card], ..PageSettings::default() }
    }

    #[test]
    fn numbers_are_cleaned_and_checked() {
        assert_eq!(parse_number(NUMBER_TYPED).as_deref(), Some("4242424242424242"));
        assert_eq!(parse_number("4242-4242-4242-4242").as_deref(), Some("4242424242424242"));
        for wrong in ["", "4242", "4242 4242 4242 4241", "4242x4242x4242x4242", "42424242424242424242424242"] {
            assert_eq!(parse_number(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn expiry_dates_need_a_month_and_a_year() {
        assert_eq!(parse_expiry("08/2031"), Some((8, 2031)));
        assert_eq!(parse_expiry(" 8 / 31 "), Some((8, 2031)));
        for wrong in ["", "13/2031", "0/31", "08/203", "08-2031", "+8/2031", "/"] {
            assert_eq!(parse_expiry(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_number_is_masked_however_a_page_spells_it() {
        let written = spellings("4242424242424242");
        for spelling in ["4242424242424242", NUMBER_TYPED, "4242-4242-4242-4242", "4242+4242+4242+4242", "4242%204242%204242%204242"] {
            assert!(written.iter().any(|known| known == spelling), "{spelling}");
        }
        assert!(spellings("424242424242424").contains(&"4242 424242 42424".to_owned()));
        assert!(spellings("424242424242").contains(&"4242 4242 4242".to_owned()));
    }

    #[test]
    fn errors_never_repeat_what_was_typed() {
        let mut settings = settings();
        let typed = "4242 4242 4242 4241";
        let given = [
            Given { number: Some(typed), expiry: Some("08/2031"), ..Given::default() },
            Given { id: Some("k1"), name: Some(typed), ..Given::default() },
            Given { id: Some("k1"), expiry: Some(typed), ..Given::default() },
            Given { name: Some("Ada"), expiry: Some("08/2031"), ..Given::default() },
        ];
        for given in &given {
            let error = save_card(&mut settings, given).err().map(|error| format!("{error:?}")).expect("refused");
            assert!(!error.contains("4242"), "{error}");
        }
        assert_eq!(settings, self::settings());
    }

    #[test]
    fn a_card_is_edited_without_its_number() {
        let mut settings = settings();
        let edit = Given { id: Some("k1"), name: Some(" Ada Lovelace "), expiry: Some("09/32"), number: None };
        let (card, saved) = save_card(&mut settings, &edit).unwrap();
        assert_eq!((card.name.as_str(), expiry_text(&card).as_str(), saved), ("Ada Lovelace", "09/2032", Saved::Updated));
        assert_eq!(save_card(&mut settings, &edit).unwrap().1, Saved::Unchanged);
        assert_eq!(settings.cards, [card]);
        assert!(save_card(&mut settings, &Given { id: Some("k9"), ..Given::default() }).is_err());
        assert!(remove_card(&mut settings, "k9").is_err());
    }

    #[test]
    fn cards_go_only_to_secure_pages_and_their_own_frames() {
        let shop = "https://shop.test";
        assert!(frame_allowed("https://shop.test/pay", shop, Some(shop)).is_ok());
        assert!(frame_allowed("http://127.0.0.1:4000/pay", "http://127.0.0.1:4000", Some("http://127.0.0.1:4000")).is_ok());
        assert!(frame_allowed("http://shop.test/pay", "http://shop.test", Some("http://shop.test")).is_err());
        assert!(frame_allowed("https://shop.test/pay", shop, Some("https://frame.test")).is_err());
        assert!(frame_allowed("https://shop.test/pay", shop, None).is_err());
        assert!(frame_allowed("https://shop.test/pay", "https://other.test", Some("https://other.test")).is_err());
    }

    #[test]
    fn every_part_has_a_name() {
        assert_eq!(PARTS.iter().map(|(name, _)| *name).collect::<Vec<_>>(), PART_NAMES);
    }
}
