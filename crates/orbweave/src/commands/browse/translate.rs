use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use orbweave_platform::{App, TRANSLATES, Translated, TranslationFailure, TranslationJob, World};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{spec, tab_field, text};
use super::zoom::site_key;
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::commands::env::forget::share_data;
use crate::error::{CommandError, ErrorCode};

const SCRIPT: &str = include_str!("js/translate.js");
const STATES: &[&str] = &["toggle", "on", "off"];
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
const MEMORY_BYTES: usize = 8 * 1024 * 1024;
const ENTRY_BYTES: usize = 96;
const TEST_ENV: &str = "ORBWEAVE_TEST_TRANSLATION";

type Texts = Vec<(u64, String)>;

#[derive(Default)]
struct Shelf {
    size: usize,
    spaces: HashMap<String, HashMap<String, HashMap<String, String>>>,
}

impl Shelf {
    fn take(&mut self, space: &str, pair: &str, text: &str) -> Option<String> {
        let found = self.spaces.get_mut(space)?.get_mut(pair)?.remove(text)?;
        self.size -= weight(text, &found);
        Some(found)
    }

    fn clear(&mut self, space: &str) {
        let gone = self.spaces.remove(space).unwrap_or_default();
        self.size -= gone.values().flatten().map(|(text, translation)| weight(text, translation)).sum::<usize>();
    }
}

fn weight(text: &str, translation: &str) -> usize {
    text.len() + translation.len() + ENTRY_BYTES
}

struct Memory {
    limit: usize,
    fresh: Shelf,
    stale: Shelf,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory::holding(MEMORY_BYTES)
    }
}

impl Memory {
    fn holding(limit: usize) -> Memory {
        Memory { limit, fresh: Shelf::default(), stale: Shelf::default() }
    }

    fn put(&mut self, space: &str, pair: &str, text: String, translation: String) {
        let weight = weight(&text, &translation);
        if weight > self.limit / 2 {
            return;
        }
        self.fresh.take(space, pair, &text);
        self.stale.take(space, pair, &text);
        if self.fresh.size + weight > self.limit / 2 {
            self.stale = std::mem::take(&mut self.fresh);
        }
        self.fresh.size += weight;
        let pairs = self.fresh.spaces.entry(space.to_owned()).or_default();
        pairs.entry(pair.to_owned()).or_default().insert(text, translation);
    }

    fn get(&mut self, space: &str, pair: &str, text: &str) -> Option<String> {
        if let Some(found) = self.fresh.spaces.get(space).and_then(|pairs| pairs.get(pair)).and_then(|texts| texts.get(text)) {
            return Some(found.clone());
        }
        let found = self.stale.take(space, pair, text)?;
        self.put(space, pair, text.to_owned(), found.clone());
        Some(found)
    }

    fn clear(&mut self, space: &str) {
        self.fresh.clear(space);
        self.stale.clear(space);
    }
}

#[derive(Default)]
pub struct Translations {
    next: u64,
    tabs: HashMap<String, Run>,
    memory: Memory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Languages {
    from: String,
    to: String,
}

impl Languages {
    fn pair(&self) -> String {
        format!("{} {}", self.from, self.to)
    }
}

#[derive(Default)]
struct Run {
    id: u64,
    site: Option<String>,
    from: Option<String>,
    to: Option<String>,
    earlier: Option<String>,
    languages: Option<Languages>,
    page: Option<String>,
    sample: String,
    unchecked: Texts,
    held: Texts,
    total: usize,
    done: usize,
    told: usize,
    shown: bool,
    working: bool,
    again: bool,
    following: bool,
    resting: bool,
    responders: Vec<Responder>,
}

impl Run {
    fn left(&self) -> usize {
        self.total.saturating_sub(self.done)
    }

    fn value(&self, tab: &str) -> Value {
        let (from, to) = match &self.languages {
            Some(languages) => (languages.from.as_str(), languages.to.as_str()),
            None => (self.from.as_deref().unwrap_or_default(), self.to.as_deref().unwrap_or_default()),
        };
        json!({ "tab": tab, "translated": true, "from": from, "to": to, "done": self.done, "left": self.left() })
    }

    fn answer(&mut self, tab: &str) {
        let value = self.value(tab);
        for responder in self.responders.drain(..) {
            responder.ok(value.clone());
        }
    }

    fn answer_once_shown(&mut self, tab: &str) {
        if self.shown && self.languages.is_some() && (self.done > 0 || !self.working) {
            self.answer(tab);
        }
    }

    fn refuse(&mut self, error: &CommandError) {
        for responder in self.responders.drain(..) {
            responder.fail(error.clone());
        }
    }

    fn count(&mut self, found: &Value) {
        let count = |key: &str| found[key].as_u64().and_then(|count| usize::try_from(count).ok()).unwrap_or(0);
        (self.total, self.done, self.shown) = (count("total"), count("done"), found["shown"] == json!(true));
    }

    fn request(&self, to: &str) -> String {
        format!("? {} {to}", self.from.as_deref().unwrap_or_default())
    }

    fn opening(&self) -> String {
        format!("{}\n{}", self.page.as_deref().unwrap_or_default(), self.sample)
    }
}

pub fn commands() -> Vec<Command> {
    vec![tab_translate()]
}

pub fn supported() -> bool {
    TRANSLATES || test_languages().is_some()
}

pub fn translated(browser: &Browser, tab: &str) -> bool {
    browser.browse.translations.tabs.get(tab).is_some_and(|run| !run.resting)
}

pub fn clear(browser: &mut Browser, space: &str) {
    browser.browse.translations.memory.clear(space);
}

pub fn forget(browser: &mut Browser, tab: &str) {
    let site = site_key(&browser.tab_url(tab));
    let Some(mut run) = browser.browse.translations.tabs.remove(tab) else { return };
    run.refuse(&moved(tab));
    if !site.as_deref().zip(run.site.as_deref()).is_some_and(|(here, there)| share_data(here, there)) {
        return;
    }
    let (earlier, to) = match run.languages {
        Some(languages) => (Some(languages.from), Some(languages.to)),
        None => (run.earlier, run.to),
    };
    let next = Run { site, from: run.from, to, earlier, following: true, ..Run::default() };
    let id = begin(browser, tab, next);
    let tab = tab.to_owned();
    browser.timers.after(Duration::ZERO, Box::new(move |browser, app| look(browser, app, &tab, id, &json!({ "mode": "on" }))));
}

fn moved(tab: &str) -> CommandError {
    CommandError::new(ErrorCode::NotActionable, format!("{tab} moved to another page")).with_hint("tab_translate")
}

pub fn more_text(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(run) = browser.browse.translations.tabs.get_mut(tab).filter(|run| !run.resting) else { return };
    if run.working {
        run.again = true;
        return;
    }
    let id = run.id;
    step(browser, app, tab, id, &Texts::new());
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
            "Use when a page is in a language the reader does not know; later text and other pages of the same site follow until state off",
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
        if let Some(mut run) = ctx.browser.browse.translations.tabs.remove(&tab) {
            run.refuse(&CommandError::new(ErrorCode::NotActionable, format!("the translation of {tab} was turned off")));
        }
        let id = tab.clone();
        return in_page(ctx.app, ctx.browser, &tab, &json!({ "mode": "off" }), move |_, _, _| {
            responder.ok(json!({ "tab": id, "translated": false }));
        });
    }
    if !supported() {
        return responder.fail(CommandError::unsupported("this system has no translator orbweave can use"));
    }
    let site = site_key(&ctx.browser.tab_url(&tab));
    let setting = Some(ctx.browser.settings.general.translate_to.trim().to_owned()).filter(|code| !code.is_empty());
    let same = |asked: &Option<String>, first: &Option<String>, now: Option<&String>| {
        asked.as_ref().is_none_or(|code| Some(code) == now || Some(code) == first.as_ref())
    };
    let kept = ctx.browser.browse.translations.tabs.get_mut(&tab).filter(|run| {
        let languages = run.languages.as_ref();
        !run.resting && same(&from, &run.from, languages.map(|pair| &pair.from)) && same(&to, &run.to, languages.map(|pair| &pair.to))
    });
    let (id, ask) = match kept {
        Some(run) => {
            run.responders.push(responder);
            (run.id, json!({ "mode": "on", "retry": !run.working }))
        }
        None => {
            if let Some(mut run) = ctx.browser.browse.translations.tabs.remove(&tab) {
                run.refuse(&CommandError::new(ErrorCode::NotActionable, format!("{tab} is being translated to another language")));
            }
            let run = Run { site, from, to: to.or(setting), responders: vec![responder], ..Run::default() };
            (begin(ctx.browser, &tab, run), json!({ "mode": "on", "reset": true }))
        }
    };
    let late = tab.clone();
    ctx.browser.timers.after(
        ANSWER_WITHIN,
        Box::new(move |browser, _app| {
            if let Some(run) = current(browser, &late, id) {
                run.answer(&late);
            }
        }),
    );
    look(ctx.browser, ctx.app, &tab, id, &ask);
}

fn begin(browser: &mut Browser, tab: &str, run: Run) -> u64 {
    let state = &browser.state;
    let translations = &mut browser.browse.translations;
    translations.tabs.retain(|tab, _| state.find_tab(tab).is_some());
    translations.next += 1;
    let id = translations.next;
    translations.tabs.insert(tab.to_owned(), Run { id, ..run });
    id
}

fn look(browser: &mut Browser, app: &mut App, tab: &str, id: u64, ask: &Value) {
    let owner = tab.to_owned();
    in_page(app, browser, tab, ask, move |browser, app, found| {
        let Some(run) = current(browser, &owner, id) else { return };
        run.count(&found);
        if run.total == 0 && !run.following {
            run.refuse(
                &CommandError::new(ErrorCode::NotActionable, format!("{owner} has no text to translate"))
                    .with_hint(format!("snapshot --tab {owner}")),
            );
            browser.browse.translations.tabs.remove(&owner);
            return in_page(app, browser, &owner, &json!({ "mode": "off" }), |_, _, _| {});
        }
        if found["gone"] == json!(true) {
            return lose(run, &owner);
        }
        if run.languages.is_none() {
            run.page = found["page"].as_str().filter(|page| !page.is_empty()).map(str::to_owned);
            run.sample = found["sample"].as_str().unwrap_or_default().to_owned();
            recognise(browser, &owner);
        }
        more_text(browser, app, &owner);
        if let Some(run) = current(browser, &owner, id) {
            run.answer_once_shown(&owner);
        }
    });
}

fn lose(run: &mut Run, tab: &str) {
    run.working = false;
    run.refuse(&moved(tab));
}

fn space_of(browser: &Browser, tab: &str) -> Option<String> {
    browser.state.find_tab(tab).map(|(space, _)| space.id.clone())
}

fn recognise(browser: &mut Browser, tab: &str) {
    let Some(space) = space_of(browser, tab) else { return };
    let Translations { tabs, memory, .. } = &mut browser.browse.translations;
    let Some(run) = tabs.get_mut(tab).filter(|run| !run.sample.is_empty()) else { return };
    let known = memory.get(&space, &run.request(run.to.as_deref().unwrap_or_default()), &run.opening());
    run.languages = known.as_deref().and_then(|pair| pair.split_once(' ')).map(|(from, to)| Languages { from: from.into(), to: to.into() });
}

fn recall(browser: &mut Browser, tab: &str, languages: &Languages, texts: Texts) -> (Texts, Texts) {
    let Some(space) = space_of(browser, tab) else { return (Texts::new(), texts) };
    let (memory, pair) = (&mut browser.browse.translations.memory, languages.pair());
    let (mut known, mut unknown) = (Texts::new(), Texts::new());
    for (id, text) in texts {
        match memory.get(&space, &pair, &text) {
            Some(translation) => known.push((id, translation)),
            None => unknown.push((id, text)),
        }
    }
    (known, unknown)
}

fn texts(found: &Value, key: &str) -> Texts {
    let item = |entry: &Value| Some((entry[0].as_u64()?, entry[1].as_str()?.to_owned()));
    found[key].as_array().into_iter().flatten().filter_map(item).collect()
}

fn step(browser: &mut Browser, app: &mut App, tab: &str, id: u64, known: &Texts) {
    let Some(run) = current(browser, tab, id) else { return };
    run.working = true;
    let back: Vec<u64> = std::mem::take(&mut run.held).into_iter().map(|(id, _)| id).collect();
    let ask = json!({ "mode": "next", "texts": known, "back": back, "lang": run.languages.as_ref().map(|languages| &languages.to) });
    let owner = tab.to_owned();
    in_page(app, browser, tab, &ask, move |browser, app, found| {
        let Some(run) = current(browser, &owner, id) else { return };
        if found["gone"] == json!(true) {
            return lose(run, &owner);
        }
        run.count(&found);
        run.answer_once_shown(&owner);
        let (wanted, checked) = (texts(&found, "texts"), texts(&found, "check"));
        if wanted.is_empty() {
            return settle(browser, app, &owner, id);
        }
        let Some(languages) = run.languages.clone() else {
            run.unchecked = checked;
            let job = TranslationJob {
                from: run.from.clone(),
                to: run.to.clone(),
                page: run.page.clone(),
                sample: run.sample.clone(),
                ..TranslationJob::default()
            };
            let guess = run.earlier.clone().zip(run.to.clone()).map(|(from, to)| Languages { from, to });
            let wanted = hold(browser, &owner, guess.as_ref(), wanted);
            return listen(browser, owner, id, wanted, job);
        };
        let (mut known, unknown) = recall(browser, &owner, &languages, wanted);
        known.extend(recall(browser, &owner, &languages, checked).0);
        if unknown.is_empty() {
            return step(browser, app, &owner, id, &known);
        }
        write(browser, app, &owner, id, &known);
        let job = TranslationJob { from: Some(languages.from), to: Some(languages.to), ..TranslationJob::default() };
        listen(browser, owner, id, unknown, job);
    });
}

fn hold(browser: &mut Browser, tab: &str, guess: Option<&Languages>, wanted: Texts) -> Texts {
    let Some(guess) = guess else { return wanted };
    let known: Vec<u64> = recall(browser, tab, guess, wanted.clone()).0.into_iter().map(|(id, _)| id).collect();
    let (mut held, mut sent): (Texts, Texts) = wanted.into_iter().partition(|(id, _)| known.contains(id));
    if sent.is_empty() {
        sent.extend(held.pop());
    }
    if let Some(run) = browser.browse.translations.tabs.get_mut(tab) {
        run.held = held;
    }
    sent
}

fn listen(browser: &Browser, tab: String, id: u64, texts: Texts, job: TranslationJob) {
    let proxy = browser.proxy();
    let wanted = Arc::new(AtomicBool::new(true));
    let job = TranslationJob { texts: texts.iter().map(|(_, text)| text.clone()).collect(), ..job };
    let texts = Arc::new(texts);
    let listener = move |answer: Translated| {
        let (tab, still, texts) = (tab.clone(), Arc::clone(&wanted), Arc::clone(&texts));
        proxy.send(Box::new(move |app| {
            crate::browser::with(app, move |browser, app| {
                still.store(heard(browser, app, &tab, id, &texts, answer), Ordering::Relaxed);
            });
        }));
        wanted.load(Ordering::Relaxed)
    };
    match test_languages() {
        Some(languages) => pretend(&languages, job, listener),
        None => orbweave_platform::translate(&job, listener),
    }
}

fn current<'a>(browser: &'a mut Browser, tab: &str, id: u64) -> Option<&'a mut Run> {
    browser.browse.translations.tabs.get_mut(tab).filter(|run| run.id == id)
}

fn heard(browser: &mut Browser, app: &mut App, tab: &str, id: u64, texts: &Texts, answer: Translated) -> bool {
    let Some(space) = space_of(browser, tab) else { return false };
    let Some(run) = current(browser, tab, id) else { return false };
    match answer {
        Translated::Started { from, to } => {
            if run.languages.is_none() {
                let languages = Languages { from, to };
                run.languages = Some(languages.clone());
                let (unchecked, held) = (std::mem::take(&mut run.unchecked), std::mem::take(&mut run.held));
                let asked = [run.request(run.to.as_deref().unwrap_or_default()), run.request(&languages.to)];
                let opening = run.opening();
                for request in asked {
                    browser.browse.translations.memory.put(&space, &request, opening.clone(), languages.pair());
                }
                let (mut known, missing) = recall(browser, tab, &languages, held);
                known.extend(recall(browser, tab, &languages, unchecked).0);
                write(browser, app, tab, id, &known);
                if let Some(run) = current(browser, tab, id) {
                    run.held = missing;
                }
            }
        }
        Translated::Text { index, text } => {
            let (Some((unit, source)), Some(languages)) = (texts.get(index), &run.languages) else { return true };
            let pair = languages.pair();
            browser.browse.translations.memory.put(&space, &pair, source.clone(), text.clone());
            write(browser, app, tab, id, &vec![(*unit, text)]);
        }
        Translated::Ended(Ok(())) => step(browser, app, tab, id, &Texts::new()),
        Translated::Ended(Err(TranslationFailure::UnknownLanguage)) if run.earlier.is_some() => {
            let job = TranslationJob { from: run.earlier.take(), to: run.to.clone(), ..TranslationJob::default() };
            listen(browser, tab.to_owned(), id, texts.clone(), job);
        }
        Translated::Ended(Err(failure)) => fail(browser, app, tab, &failure),
    }
    true
}

fn write(browser: &mut Browser, app: &mut App, tab: &str, id: u64, known: &Texts) {
    let Some(run) = current(browser, tab, id).filter(|_| !known.is_empty()) else { return };
    let ask = json!({ "mode": "write", "texts": known, "lang": run.languages.as_ref().map(|languages| &languages.to) });
    let owner = tab.to_owned();
    in_page(app, browser, tab, &ask, move |browser, _app, found| {
        let Some(run) = current(browser, &owner, id) else { return };
        if found["gone"] == json!(true) {
            return lose(run, &owner);
        }
        run.count(&found);
        run.answer_once_shown(&owner);
    });
}

fn settle(browser: &mut Browser, app: &mut App, tab: &str, id: u64) {
    let Some(run) = current(browser, tab, id) else { return };
    run.working = false;
    if std::mem::take(&mut run.again) {
        return step(browser, app, tab, id, &Texts::new());
    }
    run.answer(tab);
    if run.done != run.told {
        run.told = run.done;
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
    let Some(run) = browser.browse.translations.tabs.get_mut(tab) else { return };
    (run.working, run.again) = (false, false);
    if run.done > 0 {
        run.answer(tab);
        return in_page(app, browser, tab, &json!({ "mode": "rest" }), |_, _, _| {});
    }
    run.refuse(&CommandError::new(ErrorCode::NotActionable, message).with_hint("ask_human"));
    run.resting = true;
    if !run.following {
        browser.browse.translations.tabs.remove(tab);
    }
    in_page(app, browser, tab, &json!({ "mode": "off" }), |_, _, _| {});
}

fn test_languages() -> Option<String> {
    std::env::var(TEST_ENV).ok().filter(|_| cfg!(debug_assertions))
}

fn pretend(setup: &str, job: TranslationJob, mut listener: impl FnMut(Translated) -> bool + Send + 'static) {
    static COUNTED: AtomicUsize = AtomicUsize::new(0);
    let mut words = setup.split_whitespace();
    let (from, to) = (words.next().unwrap_or("de"), words.next().unwrap_or("en"));
    let each = Duration::from_millis(words.next().and_then(|each| each.parse().ok()).unwrap_or(0));
    let from = job.from.unwrap_or_else(|| if job.sample.contains("english") { "en" } else { from }.to_owned());
    let to = job.to.unwrap_or_else(|| to.to_owned());
    std::thread::spawn(move || {
        if from == to {
            listener(Translated::Ended(Err(TranslationFailure::SameLanguage(to))));
            return;
        }
        listener(Translated::Started { from, to });
        for (index, text) in job.texts.iter().enumerate() {
            std::thread::sleep(each);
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
                text if text.contains("counted") => format!("{shouted} {}", COUNTED.fetch_add(1, Ordering::Relaxed) + 1),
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

    #[test]
    fn the_memory_keeps_what_was_used_lately_and_stays_under_its_limit() {
        let mut memory = Memory::holding(4000);
        memory.put("s1", "de en", "spinne".into(), "spider".into());
        for turn in 0..200 {
            memory.put("s1", "de en", format!("zeile {turn}"), format!("line {turn}"));
            assert_eq!(memory.get("s1", "de en", "spinne").as_deref(), Some("spider"), "turn {turn}");
            assert!(memory.fresh.size + memory.stale.size <= 4000);
        }
        assert_eq!(memory.get("s1", "de en", "zeile 0"), None);
        assert_eq!(memory.get("s1", "de en", "zeile 199").as_deref(), Some("line 199"));
        memory.put("s1", "de en", "x".repeat(3000), "y".into());
        assert_eq!(memory.get("s1", "de en", &"x".repeat(3000)), None, "one text never fills the memory");
    }

    #[test]
    fn the_memory_is_split_by_space_and_language() {
        let mut memory = Memory::default();
        memory.put("s1", "de en", "netz".into(), "web".into());
        memory.put("s2", "de en", "netz".into(), "net".into());
        assert_eq!(memory.get("s1", "de fr", "netz"), None);
        memory.clear("s1");
        assert_eq!(memory.get("s1", "de en", "netz"), None);
        assert_eq!(memory.get("s2", "de en", "netz").as_deref(), Some("net"));
        memory.clear("s2");
        assert_eq!((memory.fresh.size, memory.stale.size), (0, 0));
    }

    #[test]
    fn a_text_kept_twice_is_counted_once() {
        let mut memory = Memory::default();
        memory.put("s1", "de en", "netz".into(), "web".into());
        memory.put("s1", "de en", "netz".into(), "net".into());
        assert_eq!(memory.fresh.size, weight("netz", "net"));
        assert_eq!(memory.get("s1", "de en", "netz").as_deref(), Some("net"));
    }
}
