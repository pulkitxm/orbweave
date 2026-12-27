use std::collections::BTreeMap;

use orbweave_platform::{App, World};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{int, spec, tab_field, target_tab};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const SNIPPET_LIMIT: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    pub text: String,
    pub current: usize,
    pub total: usize,
}

#[derive(Debug, Default)]
pub struct Finds {
    by_key: BTreeMap<(String, String), Search>,
}

const CLEAR_MATCH: &str = "const s = window.getSelection(); if (!s || s.isCollapsed) return true; s.removeAllRanges(); \
     const at = document.activeElement; \
     if (at && typeof at.selectionStart === 'number') at.setSelectionRange(at.selectionStart, at.selectionEnd, at.selectionDirection); \
     return true;";

impl Finds {
    fn key(caller: &Caller, tab: &str) -> (String, String) {
        (caller.agent_id().unwrap_or_default().to_owned(), tab.to_owned())
    }

    pub fn get_mut(&mut self, caller: &Caller, tab: &str) -> Option<&mut Search> {
        self.by_key.get_mut(&Self::key(caller, tab))
    }

    pub fn insert(&mut self, caller: &Caller, tab: &str, search: Search) {
        self.by_key.insert(Self::key(caller, tab), search);
    }

    pub fn remove(&mut self, caller: &Caller, tab: &str) -> Option<Search> {
        self.by_key.remove(&Self::key(caller, tab))
    }

    pub fn forget_tab(&mut self, tab: &str) {
        self.by_key.retain(|(_, id), _| id != tab);
    }

    pub fn shown(&self) -> impl Iterator<Item = (&str, &Search)> {
        self.by_key.iter().filter(|((owner, _), _)| owner.is_empty()).map(|((_, tab), search)| (tab.as_str(), search))
    }
}

pub fn count_again(browser: &mut Browser, app: &mut App, tab: &str) {
    let text = browser.browse.find.shown().find(|(shown, _)| *shown == tab).map(|(_, search)| search.text.clone());
    let (Some(text), Some(webview)) = (text, browser.tabs.webview(tab)) else {
        return;
    };
    app.end_find(webview);
    let tab = tab.to_owned();
    let script = count_script(&text, 0);
    let counted = move |app: &mut App, result: Result<String, String>| {
        crate::browser::with(app, move |browser, _app| {
            let person = Caller::Human(crate::command::Surface::Menu);
            if let Some(search) = browser.browse.find.get_mut(&person, &tab).filter(|search| search.text == text) {
                let (_, total) = read_count(result);
                *search = Search { text, current: 0, total };
                browser.windows.mark_dirty();
            }
        });
    };
    app.eval(webview, World::Agent, &script, Box::new(counted));
}

fn read_count(result: Result<String, String>) -> (Vec<Value>, usize) {
    let parsed = result.ok().and_then(|raw| serde_json::from_str::<Value>(&raw).ok()).unwrap_or_else(|| json!({ "count": 0 }));
    let total = parsed.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
    (parsed.get("snippets").and_then(Value::as_array).cloned().unwrap_or_default(), total)
}

pub fn json(browser: &Browser) -> Value {
    let entries: serde_json::Map<String, Value> = browser
        .browse
        .find
        .shown()
        .map(|(tab, search)| (tab.to_owned(), json!({ "text": search.text, "current": search.current, "total": search.total })))
        .collect();
    Value::Object(entries)
}

pub fn label(current: usize, total: usize) -> String {
    if total == 0 { "No matches".to_owned() } else { format!("{current} of {total}") }
}

pub fn advance(current: usize, total: usize, backwards: bool) -> usize {
    match (total, current) {
        (0, _) => 0,
        (_, 0) => {
            if backwards {
                total
            } else {
                1
            }
        }
        _ if backwards => {
            if current <= 1 {
                total
            } else {
                current - 1
            }
        }
        _ => current % total + 1,
    }
}

pub fn count_script(text: &str, snippets: usize) -> String {
    let literal = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "const query = {literal}.toLowerCase(); const out = {{ count: 0, snippets: [] }}; if (!query) return out; \
         const root = document.body || document.documentElement; if (!root) return out; \
         const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT); let node; \
         while ((node = walker.nextNode())) {{ const parent = node.parentElement; \
         if (parent && parent.closest('script,style,noscript,template')) continue; \
         const data = node.data; const lower = data.toLowerCase(); let at = lower.indexOf(query); \
         while (at >= 0) {{ out.count += 1; if (out.snippets.length < {snippets}) {{ \
         out.snippets.push(data.slice(Math.max(0, at - 40), at + query.length + 40).replace(/\\s+/g, ' ').trim()); }} \
         at = lower.indexOf(query, at + query.length); }} }} return out;"
    )
}

pub fn commands() -> Vec<Command> {
    vec![find_in_page(), find_next(), find_previous(), find_close()]
}

fn result_shape() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id", Shape::string()),
        Field::required("text", "Text searched for", Shape::string()),
        Field::required("matches", "How many times the text appears", Shape::integer()),
        Field::required("current", "Which match is highlighted, from 1; 0 when there are none", Shape::integer()),
        Field::optional("snippets", "Text around the first matches", Shape::array(Shape::string())),
    ])
}

fn result_text(value: &Value) -> String {
    let count = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut lines = vec![label(count("current"), count("matches"))];
    if let Some(snippets) = value.get("snippets").and_then(Value::as_array) {
        lines.extend(snippets.iter().filter_map(Value::as_str).map(|snippet| format!("  {snippet}")));
    }
    lines.join("\n")
}

fn find_in_page() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["text"],
        params: vec![
            Field::required("text", "Text to look for, ignoring case", Shape::string()),
            tab_field(),
            Field::optional("snippets", "Most snippets of context to return", Shape::int_range(0, SNIPPET_LIMIT as i64))
                .with_default(json!(5)),
        ],
        output: result_shape(),
        examples: &[ex!("Find text on the page", r#"{"text":"refund policy"}"#, "find in page \"refund policy\"")],
        ..spec(
            "find.in.page",
            &["find", "in", "page"],
            "view",
            "Find in page",
            "Count and highlight the places where some text appears on the page",
            "Use to check whether a page mentions something and to jump to it; people see the find bar",
            Permission::Read,
        )
    };
    Command::new(spec, run_find).with_text(result_text)
}

fn run_find(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match super::util::content_tab(ctx, &args, Permission::Read) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let text = args.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
    let snippets = int(&args, "snippets").unwrap_or(5).clamp(0, SNIPPET_LIMIT as i64) as usize;
    let Some(webview) = ctx.browser.tabs.webview(&tab) else {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
    };
    let caller = ctx.caller.clone();
    ctx.app.eval(
        webview,
        World::Agent,
        &count_script(&text, snippets),
        Box::new(move |app, result| {
            let (found, total) = read_count(result);
            let current = usize::from(total > 0);
            crate::browser::with(app, move |browser, app| {
                browser.browse.find.insert(&caller, &tab, Search { text: text.clone(), current, total });
                browser.windows.mark_dirty();
                match browser.tabs.webview(&tab) {
                    Some(webview) if total > 0 => app.find(webview, &text, false, Box::new(|_, _| {})),
                    Some(webview) => app.end_find(webview),
                    None => {}
                }
                responder.ok(json!({ "tab": tab, "text": text, "matches": total, "current": current, "snippets": found }));
            });
        }),
    );
}

fn step_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    examples: &'static [orbweave_registry::Example],
) -> orbweave_registry::CommandSpec {
    orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: result_shape(),
        examples,
        ..spec(id, cli, "view", title, summary, "Use after find_in_page to move between matches", Permission::Read)
    }
}

fn find_next() -> Command {
    Command::new(
        step_spec(
            "find.next",
            &["find", "next"],
            "Find next",
            "Highlight the next match of the current search",
            &[ex!("Highlight the next match", "{}", "find next")],
        ),
        |ctx, args, responder| step(ctx, &args, responder, false),
    )
    .with_text(result_text)
}

fn find_previous() -> Command {
    Command::new(
        step_spec(
            "find.previous",
            &["find", "previous"],
            "Find previous",
            "Highlight the previous match of the current search",
            &[ex!("Highlight the previous match", "{}", "find previous")],
        ),
        |ctx, args, responder| step(ctx, &args, responder, true),
    )
    .with_text(result_text)
}

fn step(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, backwards: bool) {
    let tab = match super::util::content_tab(ctx, args, Permission::Read) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(search) = ctx.browser.browse.find.get_mut(ctx.caller, &tab) else {
        return responder.fail(CommandError::not_found(format!("no search is open in {tab}")).with_hint("find_in_page"));
    };
    search.current = advance(search.current, search.total, backwards);
    let search = search.clone();
    if search.total > 0
        && let Some(webview) = ctx.browser.tabs.webview(&tab)
    {
        ctx.app.find(webview, &search.text, backwards, Box::new(|_, _| {}));
    }
    ctx.browser.windows.mark_dirty();
    responder.ok(json!({ "tab": tab, "text": search.text, "matches": search.total, "current": search.current }));
}

fn find_close() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("closed", "A search was open and is now closed", Shape::Bool),
        ]),
        examples: &[ex!("Close the find bar", "{}", "find close")],
        ..spec(
            "find.close",
            &["find", "close"],
            "view",
            "Close find",
            "Close the find bar and clear the highlight",
            "Use when done searching the page",
            Permission::Read,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match target_tab(ctx, &args, Permission::Read) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        let closed = ctx.browser.browse.find.remove(ctx.caller, &tab).is_some();
        if let Some(webview) = ctx.browser.tabs.webview(&tab) {
            ctx.app.end_find(webview);
            ctx.app.eval(webview, World::Agent, CLEAR_MATCH, Box::new(|_, _| {}));
        }
        ctx.browser.windows.mark_dirty();
        responder.ok(json!({ "tab": tab, "closed": closed }));
    })
    .with_text(|value| {
        if value.get("closed").and_then(Value::as_bool) == Some(true) { "closed".to_owned() } else { "no search was open".to_owned() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_the_design() {
        assert_eq!(label(3, 12), "3 of 12");
        assert_eq!(label(0, 0), "No matches");
    }

    #[test]
    fn advancing_wraps_around() {
        assert_eq!(advance(1, 3, false), 2);
        assert_eq!(advance(3, 3, false), 1);
        assert_eq!(advance(1, 3, true), 3);
        assert_eq!(advance(2, 3, true), 1);
        assert_eq!(advance(0, 3, false), 1);
        assert_eq!(advance(0, 3, true), 3);
        assert_eq!(advance(2, 0, false), 0);
    }

    #[test]
    fn agent_searches_are_kept_apart_from_the_find_bar() {
        let agent = Caller::Agent(crate::command::Agent { id: "helper".into(), client: "cli".into(), connection: 1 });
        let human = Caller::Human(crate::command::Surface::Menu);
        let mut finds = Finds::default();
        finds.insert(&agent, "t1", Search { text: "a".into(), current: 1, total: 2 });
        assert!(finds.get_mut(&human, "t1").is_none());
        assert_eq!(finds.shown().count(), 0);
        finds.insert(&human, "t1", Search { text: "b".into(), current: 1, total: 1 });
        assert_eq!(finds.shown().map(|(tab, _)| tab).collect::<Vec<_>>(), vec!["t1"]);
        assert_eq!(finds.get_mut(&agent, "t1").map(|search| search.text.clone()).as_deref(), Some("a"));
        finds.forget_tab("t1");
        assert!(finds.remove(&agent, "t1").is_none());
    }

    #[test]
    fn the_count_script_embeds_the_query_as_a_string_literal() {
        let script = count_script("a\"b", 3);
        assert!(script.contains("\"a\\\"b\".toLowerCase()"));
        assert!(script.contains("out.snippets.length < 3"));
    }
}
