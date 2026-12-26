use std::collections::HashMap;
use std::time::Duration;

use orbweave_platform::{App, TRANSLATES, Translated, TranslationFailure, TranslationJob, World};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{spec, tab_field, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

const SCRIPT: &str = include_str!("js/translate.js");
const STATES: &[&str] = &["toggle", "on", "off"];
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
const TEST_ENV: &str = "ORBWEAVE_TEST_TRANSLATION";

#[derive(Default)]
pub struct Translations {
    next: u64,
    tabs: HashMap<String, Run>,
}

struct Run {
    id: u64,
    from: String,
    to: String,
    total: usize,
    done: usize,
    visible: usize,
    writing: usize,
    jobs: usize,
    responder: Option<Responder>,
}

struct Batch {
    units: Vec<usize>,
    leads: bool,
}

impl Run {
    fn busy(&self) -> bool {
        self.jobs + self.writing > 0
    }

    fn left(&self) -> usize {
        self.total.saturating_sub(self.done)
    }

    fn value(&self, tab: &str) -> Value {
        json!({ "tab": tab, "translated": true, "from": self.from, "to": self.to, "done": self.done, "left": self.left() })
    }

    fn answer(&mut self, tab: &str) {
        let value = self.value(tab);
        if let Some(responder) = self.responder.take() {
            responder.ok(value);
        }
    }
}

pub fn commands() -> Vec<Command> {
    vec![tab_translate()]
}

pub fn supported() -> bool {
    TRANSLATES || test_languages().is_some()
}

pub fn translated(browser: &Browser, tab: &str) -> bool {
    browser.browse.translations.tabs.contains_key(tab)
}

pub fn forget(browser: &mut Browser, tab: &str) {
    if let Some(mut run) = browser.browse.translations.tabs.remove(tab)
        && let Some(responder) = run.responder.take()
    {
        responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} moved to another page")).with_hint("tab_translate"));
    }
}

fn tab_translate() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![
            tab_field(),
            Field::optional("state", "toggle, on or off", Shape::one_of(STATES)).with_default(json!("toggle")),
            Field::optional("to", "Language code such as en or pt-BR; defaults to your setting, then the system language", Shape::string()),
            Field::optional("from", "Language code of the page; found from its text by default", Shape::string()),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("translated", "Whether the page shows a translation", Shape::Bool),
            Field::optional("from", "Language of the page", Shape::string()),
            Field::optional("to", "Language of the translation", Shape::string()),
            Field::optional("done", "Texts translated so far", Shape::integer()),
            Field::optional("left", "Texts still being translated", Shape::integer()),
        ]),
        examples: &[
            ex!("Translate the page, or go back to the original", "{}", "tab translate"),
            ex!("Translate a tab to German", r#"{"tab":"t4","state":"on","to":"de"}"#, "tab translate t4 --state on --to de"),
        ],
        ..spec(
            "tab.translate",
            &["tab", "translate"],
            "view",
            "Translate page",
            "Translate the page's text on this computer, or show the original again; returns when the visible part is done",
            "Use when a page is in a language the reader does not know; run it again with state on for text that appeared later",
            Permission::Interact,
        )
    };
    Command::new(spec, run).with_text(|value| {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        let count = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
        if value.get("translated").and_then(Value::as_bool) == Some(true) {
            format!(
                "{} translated {} to {}: {} texts done, {} left",
                field("tab"),
                field("from"),
                field("to"),
                count("done"),
                count("left")
            )
        } else {
            format!("{} shows the original", field("tab"))
        }
    })
}

fn script(ask: &Value) -> String {
    format!("const ASK = {ask};\n{SCRIPT}")
}

fn in_page(app: &mut App, browser: &Browser, tab: &str, ask: &Value, then: impl FnOnce(&mut Browser, &mut App, Value) + 'static) {
    let Some(webview) = browser.tabs.webview(tab) else { return };
    app.eval(
        webview,
        World::Agent,
        &script(ask),
        Box::new(move |app, result| {
            let value = result.ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_else(|| json!({ "gone": true }));
            crate::browser::with(app, move |browser, app| then(browser, app, value));
        }),
    );
}

fn language(args: &Value, key: &str) -> Result<Option<String>, CommandError> {
    let Some(code) = text(args, key).map(str::trim).filter(|code| !code.is_empty()) else { return Ok(None) };
    let valid =
        code.len() <= 35 && code.split(['-', '_']).all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    if valid {
        Ok(Some(code.replace('_', "-")))
    } else {
        Err(CommandError::new(ErrorCode::NotActionable, format!("{code:?} is not a language code")).with_hint("a code such as en or pt-BR"))
    }
}

fn run(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let checked = super::util::content_tab(ctx, &args, Permission::Interact)
        .and_then(|tab| Ok((tab, language(&args, "from")?, language(&args, "to")?)));
    let (tab, from, to) = match checked {
        Ok(checked) => checked,
        Err(error) => return responder.fail(error),
    };
    if ctx.browser.tabs.webview(&tab).is_none() {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
    }
    let shown = translated(ctx.browser, &tab);
    let state = text(&args, "state").unwrap_or("toggle");
    if state == "off" || (state == "toggle" && shown) {
        ctx.browser.browse.translations.tabs.remove(&tab);
        let id = tab.clone();
        return in_page(ctx.app, ctx.browser, &tab, &json!({ "mode": "off" }), move |_, _, _| {
            responder.ok(json!({ "tab": id, "translated": false }));
        });
    }
    if !supported() {
        return responder.fail(CommandError::unsupported("this system has no translator orbweave can use"));
    }
    let setting = Some(ctx.browser.settings.general.translate_to.trim().to_owned()).filter(|code| !code.is_empty());
    let earlier = ctx.browser.browse.translations.tabs.get(&tab);
    let reset = earlier.is_none_or(|run| to.as_ref().is_some_and(|to| *to != run.to));
    if let Some(run) = earlier.filter(|run| !reset && run.busy()) {
        return responder.ok(run.value(&tab));
    }
    let kept = earlier.filter(|_| !reset).map(|run| (run.from.clone(), run.to.clone(), run.done));
    let to = to.or_else(|| kept.as_ref().map(|(_, to, _)| to.clone())).or(setting);
    let from = from.or_else(|| kept.as_ref().map(|(from, _, _)| from.clone()));
    let id = tab.clone();
    in_page(ctx.app, ctx.browser, &tab, &json!({ "mode": "on", "reset": reset }), move |browser, app, found| {
        begin(browser, app, id, found, Languages { from, to, done: kept.map_or(0, |(_, _, done)| done) }, responder);
    });
}

struct Languages {
    from: Option<String>,
    to: Option<String>,
    done: usize,
}

fn texts(found: &Value) -> Vec<String> {
    found["texts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn units(found: &Value) -> Vec<usize> {
    found["units"].as_array().into_iter().flatten().filter_map(|unit| usize::try_from(unit.as_u64()?).ok()).collect()
}

fn count(found: &Value, key: &str) -> usize {
    found[key].as_u64().and_then(|count| usize::try_from(count).ok()).unwrap_or(0)
}

fn begin(browser: &mut Browser, app: &mut App, tab: String, found: Value, languages: Languages, responder: Responder) {
    let texts = texts(&found);
    if texts.is_empty() {
        if let Some(run) = browser.browse.translations.tabs.get(&tab) {
            return responder.ok(run.value(&tab));
        }
        in_page(app, browser, &tab, &json!({ "mode": "off" }), |_, _, _| {});
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, format!("{tab} has no text to translate"))
                .with_hint(format!("snapshot --tab {tab}")),
        );
    }
    let live = browser.tabs.live_ids();
    let translations = &mut browser.browse.translations;
    translations.tabs.retain(|tab, _| live.contains(tab));
    translations.next += 1;
    let id = translations.next;
    let run = Run {
        id,
        from: languages.from.clone().unwrap_or_default(),
        to: languages.to.clone().unwrap_or_default(),
        total: languages.done + count(&found, "total"),
        done: languages.done,
        visible: languages.done + count(&found, "visible").max(1),
        writing: 0,
        jobs: 1,
        responder: Some(responder),
    };
    translations.tabs.insert(tab.clone(), run);
    let late = tab.clone();
    browser.timers.after(
        ANSWER_WITHIN,
        Box::new(move |browser, _app| {
            if let Some(run) = current(browser, &late, id) {
                run.answer(&late);
            }
        }),
    );
    let page = found["page"].as_str().filter(|page| !page.is_empty()).map(str::to_owned);
    let sample = found["sample"].as_str().unwrap_or_default().to_owned();
    let batch = Batch { units: units(&found), leads: true };
    listen(browser, tab, id, batch, TranslationJob { from: languages.from, to: languages.to, page, sample, texts });
}

fn listen(browser: &Browser, tab: String, id: u64, batch: Batch, job: TranslationJob) {
    let proxy = browser.proxy();
    let wanted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let batch = std::sync::Arc::new(batch);
    let listener = move |answer: Translated| {
        let (tab, still, batch) = (tab.clone(), std::sync::Arc::clone(&wanted), std::sync::Arc::clone(&batch));
        proxy.send(Box::new(move |app| {
            crate::browser::with(app, move |browser, app| {
                still.store(heard(browser, app, &tab, id, &batch, answer), std::sync::atomic::Ordering::Relaxed);
            });
        }));
        wanted.load(std::sync::atomic::Ordering::Relaxed)
    };
    match test_languages() {
        Some(languages) => pretend(&languages, job, listener),
        None => orbweave_platform::translate(&job, listener),
    }
}

fn current<'a>(browser: &'a mut Browser, tab: &str, id: u64) -> Option<&'a mut Run> {
    browser.browse.translations.tabs.get_mut(tab).filter(|run| run.id == id)
}

fn heard(browser: &mut Browser, app: &mut App, tab: &str, id: u64, batch: &Batch, answer: Translated) -> bool {
    let Some(run) = current(browser, tab, id) else { return false };
    match answer {
        Translated::Started { from, to } => {
            (run.from, run.to) = (from, to);
        }
        Translated::Text { index, text } => {
            let Some(unit) = batch.units.get(index).copied() else { return true };
            run.writing += 1;
            let ask = json!({ "mode": "write", "index": unit, "text": text, "lang": run.to });
            let owner = tab.to_owned();
            in_page(app, browser, tab, &ask, move |browser, app, result| written(browser, app, &owner, id, unit, &result));
        }
        Translated::Ended(Ok(())) if batch.leads => more(browser, app, tab, id, &json!({ "mode": "next" }), true),
        Translated::Ended(Ok(())) => {
            run.jobs -= 1;
            settle(browser, tab, id);
        }
        Translated::Ended(Err(failure)) => fail(browser, app, tab, &failure),
    }
    true
}

fn more(browser: &mut Browser, app: &mut App, tab: &str, id: u64, ask: &Value, leads: bool) {
    let owner = tab.to_owned();
    in_page(app, browser, tab, ask, move |browser, _app, found| {
        let texts = texts(&found);
        let Some(run) = current(browser, &owner, id) else { return };
        if found["gone"] == json!(true) {
            return forget(browser, &owner);
        }
        if !leads {
            run.total = run.total + texts.len() - 1;
            run.visible += count(&found, "visible").saturating_sub(1);
        }
        if texts.is_empty() {
            run.jobs -= 1;
            return settle(browser, &owner, id);
        }
        let job = TranslationJob { from: Some(run.from.clone()), to: Some(run.to.clone()), texts, ..TranslationJob::default() };
        listen(browser, owner, id, Batch { units: units(&found), leads }, job);
    });
}

fn written(browser: &mut Browser, app: &mut App, tab: &str, id: u64, unit: usize, result: &Value) {
    let Some(run) = current(browser, tab, id) else { return };
    if result["gone"] == json!(true) {
        return forget(browser, tab);
    }
    run.writing -= 1;
    if result["written"] == json!(true) {
        run.done += 1;
        if run.done >= run.visible {
            run.answer(tab);
        }
        return settle(browser, tab, id);
    }
    run.jobs += 1;
    more(browser, app, tab, id, &json!({ "mode": "split", "index": unit }), false);
}

fn settle(browser: &mut Browser, tab: &str, id: u64) {
    if let Some(run) = current(browser, tab, id).filter(|run| !run.busy()) {
        run.total = run.done;
        run.answer(tab);
        let value = run.value(tab);
        browser.events.emit("translated", value);
    }
}

fn fail(browser: &mut Browser, app: &mut App, tab: &str, failure: &TranslationFailure) {
    let message = match failure {
        TranslationFailure::UnknownLanguage => "the language of the page is not clear; name it with from".to_owned(),
        TranslationFailure::SameLanguage(language) => format!("the page is already in {language}"),
        TranslationFailure::NotInstalled { from, to } => {
            format!("{from} to {to} is not on this Mac yet; add it in System Settings, General, Language & Region, Translation Languages")
        }
        TranslationFailure::Unsupported { from, to } => format!("this system cannot translate {from} to {to}"),
        TranslationFailure::Other(reason) => format!("the translation stopped: {reason}"),
    };
    let Some(mut run) = browser.browse.translations.tabs.remove(tab) else { return };
    if run.done > 0 {
        (run.jobs, run.writing) = (0, 0);
        run.total = run.done;
        run.answer(tab);
        browser.browse.translations.tabs.insert(tab.to_owned(), run);
        return;
    }
    if let Some(responder) = run.responder.take() {
        responder.fail(CommandError::new(ErrorCode::NotActionable, message).with_hint("ask_human"));
    }
    in_page(app, browser, tab, &json!({ "mode": "off" }), |_, _, _| {});
}

fn test_languages() -> Option<String> {
    std::env::var(TEST_ENV).ok().filter(|_| cfg!(debug_assertions))
}

fn pretend(languages: &str, job: TranslationJob, mut listener: impl FnMut(Translated) -> bool + Send + 'static) {
    let (from, to) = languages.split_once(' ').unwrap_or((languages, "en"));
    let (from, to) = (job.from.unwrap_or_else(|| from.to_owned()), job.to.unwrap_or_else(|| to.to_owned()));
    std::thread::spawn(move || {
        if from == to {
            listener(Translated::Ended(Err(TranslationFailure::SameLanguage(to))));
            return;
        }
        listener(Translated::Started { from, to });
        for (index, text) in job.texts.iter().enumerate() {
            let mut shouted = String::new();
            let mut tag = false;
            for letter in text.chars() {
                tag |= letter == '<';
                if tag {
                    shouted.push(letter)
                } else {
                    shouted.extend(letter.to_uppercase())
                }
                tag &= letter != '>';
            }
            let text = match text {
                text if text.contains("jumbled") => shouted.replace("<b", "<c"),
                text if text.contains("frayed") => shouted.replace("</b1>", "</b1").replace("</b2>", ""),
                _ => shouted,
            };
            if !listener(Translated::Text { index, text }) {
                break;
            }
        }
        listener(Translated::Ended(Ok(())));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_are_checked() {
        let read = |code: &str| language(&json!({ "to": code }), "to");
        assert_eq!(read("pt_BR").expect("a code"), Some("pt-BR".to_owned()));
        assert_eq!(read(" ").expect("nothing"), None);
        assert!(read("en; drop").is_err());
        assert!(read("en--US").is_err());
    }

    #[test]
    fn the_script_starts_with_what_is_asked() {
        assert!(script(&json!({ "mode": "off" })).starts_with("const ASK = {\"mode\":\"off\"};\n"));
    }
}
