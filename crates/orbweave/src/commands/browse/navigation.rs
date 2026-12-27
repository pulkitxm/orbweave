use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use orbweave_platform::App;
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{describe, spec, tab_field, target_tab, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::commands::env::dangerous;
use crate::commands::page::stopped;
use crate::error::{CommandError, ErrorCode};

pub const NAV_TIMEOUT: Duration = Duration::from_secs(30);
pub const ACTIONS: &[&str] = &["back", "forward", "reload", "hard_reload"];

pub fn commands() -> Vec<Command> {
    vec![history_nav(), print(), save()]
}

pub struct Shared(Rc<RefCell<Option<Responder>>>);

impl Shared {
    pub fn new(responder: Responder) -> Self {
        Shared(Rc::new(RefCell::new(Some(responder))))
    }

    pub fn handle(&self) -> Shared {
        Shared(Rc::clone(&self.0))
    }

    pub fn take(&self) -> Option<Responder> {
        self.0.borrow_mut().take()
    }
}

pub fn wait_for_load(browser: &mut Browser, app: &mut App, tab: &str, responder: Responder, timeout: Duration) {
    let shared = Shared::new(responder);
    let on_timer = shared.handle();
    let id = tab.to_owned();
    browser.timers.after(
        timeout,
        Box::new(move |browser, _app| {
            if let Some(responder) = on_timer.take() {
                let mut value = describe(browser, &id);
                value["loaded"] = json!(false);
                responder.ok(value);
            }
        }),
    );
    let id = tab.to_owned();
    browser.when_loaded(
        app,
        tab,
        Box::new(move |browser, _app, result| {
            let Some(responder) = shared.take() else {
                return;
            };
            match result {
                Ok(_) => {
                    let mut value = describe(browser, &id);
                    value["loaded"] = json!(true);
                    responder.ok(value);
                }
                Err(error) => responder.fail(dangerous::refusal(browser, &id).unwrap_or_else(|| {
                    CommandError::new(ErrorCode::NavigationFailed, format!("{id} did not load: {error}"))
                        .with_hint(format!("snapshot --tab {id}"))
                })),
            }
        }),
    );
}

fn history_nav() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["action"],
        params: vec![
            Field::required("action", "back, forward, reload or hard_reload", Shape::one_of(ACTIONS)),
            tab_field(),
            Field::optional("wait", "Wait for the page to finish loading", Shape::Bool).with_default(json!(true)),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("url", "URL after the navigation", Shape::string()),
            Field::required("title", "Document title", Shape::string()),
            Field::optional("loaded", "The page finished loading before the reply", Shape::Bool),
        ]),
        examples: &[
            ex!("Go back in the current tab", r#"{"action":"back"}"#, "history nav back"),
            ex!("Reload without the cache", r#"{"action":"hard_reload","tab":"t7"}"#, "history nav hard_reload --tab t7"),
        ],
        ..spec(
            "history.nav",
            &["history", "nav"],
            "library",
            "Back, forward or reload",
            "Go back or forward in a tab's history, or reload it, optionally bypassing the cache",
            "Use to retry a page or step through the pages a tab visited",
            Permission::Navigate,
        )
    };
    Command::new(spec, run_history_nav).with_text(super::util::tab_text)
}

fn run_history_nav(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Navigate) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let action = text(&args, "action").unwrap_or("reload");
    let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(true);
    if matches!(action, "reload" | "hard_reload") && stopped::reload(ctx.browser, ctx.app, &tab) {
        return if wait {
            wait_for_load(ctx.browser, ctx.app, &tab, responder, NAV_TIMEOUT)
        } else {
            responder.ok(describe(ctx.browser, &tab))
        };
    }
    let Some(webview) = ctx.browser.tabs.webview(&tab) else {
        if matches!(action, "reload" | "hard_reload") && super::lifecycle::wake_hidden(ctx.browser, ctx.app, &tab) {
            super::tabs::show_or_host(ctx, &tab);
            return if wait {
                wait_for_load(ctx.browser, ctx.app, &tab, responder, NAV_TIMEOUT)
            } else {
                responder.ok(describe(ctx.browser, &tab))
            };
        }
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
    };
    if dangerous::warned(ctx.browser, &tab) && action == "back" {
        dangerous::go_back(ctx.browser, ctx.app, &tab);
        return responder.ok(describe(ctx.browser, &tab));
    }
    let retried = matches!(action, "reload" | "hard_reload") && dangerous::try_again(ctx.browser, ctx.app, &tab);
    match action {
        _ if retried => {}
        "back" if !ctx.app.can_go_back(webview) => {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, "there is no page to go back to").with_hint("navigate"));
        }
        "forward" if !ctx.app.can_go_forward(webview) => {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, "there is no page to go forward to").with_hint("navigate"));
        }
        "back" => ctx.app.go_back(webview),
        "forward" => ctx.app.go_forward(webview),
        "hard_reload" => ctx.app.hard_reload(webview),
        _ => ctx.app.reload(webview),
    }
    if let Some(live) = ctx.browser.tabs.live_mut(&tab).filter(|_| !retried) {
        live.begin_load();
    }
    ctx.browser.changed();
    if wait {
        wait_for_load(ctx.browser, ctx.app, &tab, responder, NAV_TIMEOUT);
    } else {
        responder.ok(describe(ctx.browser, &tab));
    }
}

fn print() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: super::util::ok_shape(),
        examples: &[ex!("Print the current tab", "{}", "tab print")],
        ..spec(
            "tab.print",
            &["tab", "print"],
            "tab",
            "Print",
            "Open the system print dialog for a tab",
            "Use when the user wants a paper copy or the system's Save as PDF options",
            Permission::Sensitive,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match super::util::content_tab(ctx, &args, Permission::Sensitive) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        let Some(webview) = ctx.browser.tabs.webview(&tab) else {
            return responder
                .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
        };
        let window = super::util::main_window(ctx.browser, ctx.caller);
        ctx.app.print(
            webview,
            window,
            Box::new(move |_app, result| match result {
                Ok(()) => responder.ok(super::util::ok()),
                Err(error) => responder.fail(CommandError::unsupported(error).with_hint("tab_save")),
            }),
        );
    })
    .with_text(super::util::ok_text)
}

pub fn pdf_name(title: &str, url: &str) -> String {
    let base: String = if title.trim().is_empty() { url.split("://").nth(1).unwrap_or(url).to_owned() } else { title.trim().to_owned() };
    let clean: String =
        base.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') { c } else { '-' }).take(80).collect();
    let clean = clean.trim_matches(|c: char| c == '-' || c == ' ' || c == '.');
    format!("{}.pdf", if clean.is_empty() { "page" } else { clean })
}

pub fn downloads_dir(browser: &Browser) -> PathBuf {
    match browser.settings.general.downloads_dir.as_deref().filter(|dir| !dir.trim().is_empty()) {
        Some(dir) => expand_home(dir),
        None => orbweave_sys::paths::home_dir().join("Downloads"),
    }
}

pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => orbweave_sys::paths::home_dir().join(rest),
        None => PathBuf::from(path),
    }
}

pub fn unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let extension = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let parent = path.parent().map(PathBuf::from).unwrap_or_default();
    (1..).map(|n| parent.join(format!("{stem} ({n}){extension}"))).find(|candidate| !candidate.exists()).unwrap_or(path)
}

fn save() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![
            tab_field(),
            Field::optional("output", "PDF file to write; defaults to the downloads folder", Shape::formatted("path")),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::optional("path", "File that was written; missing when the person cancelled the save dialog", Shape::string()),
            Field::optional("bytes", "Size of the PDF in bytes", Shape::integer()),
        ]),
        examples: &[ex!("Save a tab as a PDF", r#"{"tab":"t7","output":"page.pdf"}"#, "tab save t7 --output page.pdf")],
        ..spec(
            "tab.save",
            &["tab", "save"],
            "tab",
            "Save page as PDF",
            "Save the page in a tab as a PDF file",
            "Use to keep a copy of a page such as a receipt or an article",
            Permission::Sensitive,
        )
    };
    Command::new(spec, run_save).with_text(|value| match value.get("path").and_then(Value::as_str) {
        Some(path) => format!("saved {path} ({} bytes)", value.get("bytes").unwrap_or(&Value::Null)),
        None => "not saved".to_owned(),
    })
}

fn run_save(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match super::util::content_tab(ctx, &args, Permission::Sensitive) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(webview) = ctx.browser.tabs.webview(&tab) else {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
    };
    let path = match text(&args, "output") {
        Some(output) => {
            let path = expand_home(output);
            let path = if path.is_relative() { std::env::current_dir().map(|dir| dir.join(&path)).unwrap_or(path) } else { path };
            if let Err(error) = crate::commands::env::util::guard_file(ctx.browser, ctx.caller, &path) {
                return responder.fail(error);
            }
            if ctx.caller.is_agent() { unique_path(path) } else { path }
        }
        None => unique_path(downloads_dir(ctx.browser).join(pdf_name(&ctx.browser.tab_title(&tab), &ctx.browser.tab_url(&tab)))),
    };
    let window = (text(&args, "output").is_none() && super::downloads::started_in_window(ctx.caller))
        .then(|| super::downloads::asking_window(ctx.browser, &tab))
        .flatten();
    ctx.app.print_pdf(
        webview,
        Box::new(move |app, result| {
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(error) => return responder.fail(CommandError::unsupported(format!("cannot render the PDF: {error}"))),
            };
            let Some(window) = window else {
                return write_pdf(app, &tab, &path, &bytes, responder);
            };
            let suggested = path.clone();
            super::downloads::ask(
                app,
                window,
                &suggested,
                Box::new(move |app, answer| match answer {
                    Ok(Some(chosen)) => write_pdf(app, &tab, &chosen, &bytes, responder),
                    Ok(None) => responder.ok(json!({ "tab": tab })),
                    Err(_) => write_pdf(app, &tab, &path, &bytes, responder),
                }),
            );
        }),
    );
}

fn write_pdf(app: &mut App, tab: &str, path: &Path, bytes: &[u8], responder: Responder) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::write(path, bytes) {
        Ok(()) => {
            crate::browser::with(app, |browser, app| super::window::toast(browser, app, "Page saved as PDF"));
            responder.ok(json!({ "tab": tab, "path": path.display().to_string(), "bytes": bytes.len() }));
        }
        Err(error) => responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cannot write {}: {error}", path.display()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_names_come_from_the_title_or_host() {
        assert_eq!(pdf_name("Receipt: #42 / June", "https://x.test/"), "Receipt- -42 - June.pdf");
        assert_eq!(pdf_name("", "https://shop.test/order"), "shop.test-order.pdf");
        assert_eq!(pdf_name("///", "x"), "page.pdf");
        let long = "\u{65e5}".repeat(100);
        assert_eq!(pdf_name(&long, "x"), format!("{}.pdf", "\u{65e5}".repeat(80)));
    }

    #[test]
    fn unique_paths_add_a_number() {
        let dir = std::env::temp_dir().join(format!("ow-unique-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("a.pdf");
        assert_eq!(unique_path(first.clone()), first);
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(unique_path(first.clone()), dir.join("a (1).pdf"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
