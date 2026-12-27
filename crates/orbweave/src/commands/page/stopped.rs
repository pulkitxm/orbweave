use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use orbweave_platform::{App, Parent, WebViewId, World};
use serde_json::{Value, json};

use super::{dialog_blocks, engine};
use crate::browser::Browser;
use crate::browser::tabs::LiveTab;
use crate::browser::windows::present;
use crate::commands::browse::lifecycle;
use crate::commands::env::dangerous;
use crate::error::{CommandError, ErrorCode};

pub const STOPPED_PAGE: &str = "stopped.html";

const LOOK_AFTER: Duration = Duration::from_secs(2);
const TURN: Duration = Duration::from_secs(1);
const TIME_TO_ANSWER: Duration = Duration::from_secs(8);
const TIME_TO_LOAD: Duration = Duration::from_secs(30);
const ASLEEP: Duration = Duration::from_millis(50);
const STARVED: Duration = Duration::from_millis(250);

pub struct Stopped {
    hung: Option<LiveTab>,
}

pub fn stopped(browser: &Browser, tab: &str) -> bool {
    entry(browser, tab).is_some()
}

fn entry<'a>(browser: &'a Browser, tab: &str) -> Option<&'a Stopped> {
    browser.page.tabs.get(tab)?.stopped.as_ref()
}

pub fn page(browser: &Browser, tab: &str) -> Option<String> {
    entry(browser, tab).map(|stopped| format!("{STOPPED_PAGE}#{}", if stopped.hung.is_some() { "hung" } else { "crashed" }))
}

pub fn refusal(browser: &Browser, tab: &str) -> Option<CommandError> {
    entry(browser, tab).map(|stopped| error(tab, stopped.hung.is_some()))
}

fn error(tab: &str, hung: bool) -> CommandError {
    let what = if hung { "does not respond" } else { "crashed" };
    CommandError::new(ErrorCode::NavigationFailed, format!("the page in {tab} {what}")).with_hint(format!("history_nav reload --tab {tab}"))
}

pub fn ended(browser: &mut Browser, app: &mut App, webview: WebViewId) {
    if let Some(window) = browser.windows.by_chrome_mut(webview) {
        let was_ready = std::mem::take(&mut window.ready);
        if !std::mem::replace(&mut window.revived, true) || was_ready {
            app.reload(webview);
        }
        return;
    }
    if let Some(tab) = held_by(browser, webview) {
        free_held(browser, app, &tab);
        browser.release_webview(app, &tab);
        return show_again(browser, app, &tab);
    }
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return dangerous::held_ended(browser, webview);
    };
    if stopped(browser, &tab) {
        return browser.release_webview(app, &tab);
    }
    if dangerous::found_dead(browser, app, &tab, webview) {
        return;
    }
    lifecycle::keep_session(browser, app, &tab);
    let waiters = browser.tabs.live_mut(&tab).map(LiveTab::take_waiters).unwrap_or_default();
    let state = browser.page.tab(&tab);
    state.stopped = Some(Stopped { hung: None });
    if let Some(dialog) = state.dialog.take() {
        (dialog.reply)(None);
    }
    browser.release_webview(app, &tab);
    show_again(browser, app, &tab);
    report(browser, app, &tab, waiters);
}

type Waiters = Vec<crate::browser::tabs::LoadWaiter>;

fn report(browser: &mut Browser, app: &mut App, tab: &str, waiters: Waiters) {
    let Some(error) = refusal(browser, tab) else {
        return;
    };
    let hung = entry(browser, tab).is_some_and(|stopped| stopped.hung.is_some());
    let url = browser.tab_url(tab);
    let owner = browser.state.find_tab(tab).and_then(|(_, entry)| entry.owner.clone());
    browser.page.tab(tab).last_navigation = Some(json!({ "url": url, "state": "failed", "error": error.message }));
    let event = if hung { "page_hung" } else { "page_crashed" };
    browser.events.emit(event, json!({ "tab": tab, "url": url, "owner": owner }));
    engine::fail_calls(browser, app, tab, &error);
    for waiter in waiters {
        waiter(browser, app, Err(error.message.clone()));
    }
    browser.changed();
}

fn show_again(browser: &mut Browser, app: &mut App, tab: &str) {
    if let Some(window) = browser.windows.showing(tab).map(|window| window.id) {
        present(browser, app, window);
    }
}

fn held_by(browser: &Browser, webview: WebViewId) -> Option<String> {
    let held = |stopped: &Stopped| stopped.hung.as_ref().is_some_and(|held| held.webview == webview);
    browser.page.tabs.iter().find(|(_, state)| state.stopped.as_ref().is_some_and(held)).map(|(tab, _)| tab.clone())
}

pub fn free_held(browser: &mut Browser, app: &mut App, tab: &str) {
    let stopped = browser.page.tabs.get_mut(tab).and_then(|state| state.stopped.as_mut());
    if let Some(held) = stopped.and_then(|stopped| stopped.hung.take()) {
        app.end_page_process(held.webview, true);
        app.destroy_webview(held.webview);
    }
}

pub fn dismiss(browser: &mut Browser, app: &mut App, tab: &str) -> bool {
    free_held(browser, app, tab);
    browser.page.tabs.get_mut(tab).and_then(|state| state.stopped.take()).is_some()
}

pub fn reload(browser: &mut Browser, app: &mut App, tab: &str) -> bool {
    if !dismiss(browser, app, tab) {
        return false;
    }
    browser.release_webview(app, tab);
    if browser.windows.showing(tab).is_some() {
        show_again(browser, app, tab);
    } else {
        lifecycle::wake_hidden(browser, app, tab);
    }
    true
}

pub fn on_choice(browser: &mut Browser, app: &mut App, webview: WebViewId, message: &Value) {
    let tab = browser.tabs.tab_of(webview).map(str::to_owned);
    if let Some(tab) = tab.filter(|_| message.get("choice").and_then(Value::as_str) == Some("reload")) {
        reload(browser, app, &tab);
    }
}

pub fn watch(browser: &mut Browser, tab: &str) {
    if browser.tabs.webview(tab).is_none() || std::mem::replace(&mut browser.page.tab(tab).watched, true) {
        return;
    }
    let tab = tab.to_owned();
    browser.timers.after(
        LOOK_AFTER,
        Box::new(move |browser, app| {
            let Some(state) = browser.page.tabs.get_mut(&tab) else {
                return;
            };
            state.watched = false;
            let waiting = browser.page.calls.values().any(|call| call.tab == tab);
            if waiting || browser.tabs.live(&tab).is_some_and(LiveTab::has_waiters) {
                check(browser, app, &tab);
            }
        }),
    );
}

pub fn unresponsive(browser: &mut Browser, app: &mut App, webview: WebViewId) {
    if let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) {
        check(browser, app, &tab);
    }
}

fn check(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(webview) = browser.tabs.webview(tab).filter(|_| browser.built_in_page(tab).is_none()) else {
        return;
    };
    if std::mem::replace(&mut browser.page.tab(tab).watched, true) {
        return;
    }
    let answered = Rc::new(Cell::new(false));
    ask(app, tab, webview, Some(answered.clone()));
    let loading = browser.tabs.live(tab).is_some_and(|live| live.loading);
    let left = if loading { TIME_TO_LOAD } else { TIME_TO_ANSWER };
    let ran = ran(app, webview);
    wait(browser, tab.to_owned(), webview, answered, Patience { left, ran });
}

struct Patience {
    left: Duration,
    ran: Option<Duration>,
}

fn ran(app: &App, webview: WebViewId) -> Option<Duration> {
    app.page_usage(webview).map(|usage| Duration::from_millis(usage.cpu_ms))
}

fn had_to_answer(before: Option<Duration>, now: Option<Duration>) -> Duration {
    match before.zip(now).map(|(before, now)| now.saturating_sub(before)) {
        Some(ran) if ran > ASLEEP => ran.clamp(STARVED, TURN),
        _ => TURN,
    }
}

fn wait(browser: &mut Browser, tab: String, webview: WebViewId, answered: Rc<Cell<bool>>, patience: Patience) {
    browser.timers.after(
        TURN,
        Box::new(move |browser, app| {
            if answered.get() {
                return;
            }
            let same = browser.tabs.webview(&tab) == Some(webview);
            let ran = ran(app, webview);
            let left = patience.left.saturating_sub(had_to_answer(patience.ran, ran));
            if same && !left.is_zero() {
                return wait(browser, tab, webview, answered, Patience { left, ran });
            }
            let Some(state) = browser.page.tabs.get_mut(&tab) else {
                return;
            };
            state.watched = false;
            if same {
                match dialog_blocks(browser, &tab) {
                    Some(_) => watch(browser, &tab),
                    None => hung(browser, app, &tab),
                }
            }
        }),
    );
}

fn ask(app: &mut App, tab: &str, webview: WebViewId, answered: Option<Rc<Cell<bool>>>) {
    let tab = tab.to_owned();
    let reply = move |app: &mut App, result: Result<String, String>| {
        if let Some(answered) = answered {
            answered.set(true);
        }
        crate::browser::with(app, move |browser, app| {
            if held_by(browser, webview).is_some() {
                match result {
                    Ok(_) => returned(browser, app, &tab),
                    Err(_) => ask_later(browser, tab, webview),
                }
            } else if browser.page.tabs.get_mut(&tab).is_some_and(|state| std::mem::take(&mut state.watched)) {
                watch(browser, &tab);
            }
        });
    };
    app.eval(webview, World::Agent, "return true;", Box::new(reply));
}

fn ask_later(browser: &mut Browser, tab: String, webview: WebViewId) {
    browser.timers.after(
        LOOK_AFTER,
        Box::new(move |browser, app| {
            if held_by(browser, webview).is_some() {
                ask(app, &tab, webview, None);
            }
        }),
    );
}

fn hung(browser: &mut Browser, app: &mut App, tab: &str) {
    lifecycle::keep_session(browser, app, tab);
    let window = browser.windows.showing(tab).map(|window| window.id);
    let host = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()).map(|space| browser.hosts.for_space(app, &space));
    let Some(mut held) = browser.tabs.detach(tab) else {
        return;
    };
    let waiters = held.take_waiters();
    if let (Some(_), Some(host)) = (window, host) {
        app.set_visible(held.webview, false);
        app.reparent(held.webview, Parent::Host(host));
        held.parent = Parent::Host(host);
    }
    held.end_load();
    browser.page.tab(tab).stopped = Some(Stopped { hung: Some(held) });
    show_again(browser, app, tab);
    report(browser, app, tab, waiters);
}

fn returned(browser: &mut Browser, app: &mut App, tab: &str) {
    let stopped = browser.page.tabs.get_mut(tab).and_then(|state| state.stopped.take());
    let Some(held) = stopped.and_then(|stopped| stopped.hung) else {
        return;
    };
    browser.release_webview(app, tab);
    browser.tabs.attach(tab, held);
    lifecycle::woke(browser, tab);
    show_again(browser, app, tab);
    browser.changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(count: u64) -> Duration {
        Duration::from_millis(count)
    }

    #[test]
    fn a_page_answers_for_the_time_it_ran_and_for_the_time_it_slept() {
        assert_eq!(had_to_answer(Some(ms(4000)), Some(ms(4400))), ms(400), "it shared the processor");
        assert_eq!(had_to_answer(Some(ms(4000)), Some(ms(4100))), STARVED, "it got next to nothing");
        assert_eq!(had_to_answer(Some(ms(4000)), Some(ms(4000))), TURN, "it slept");
        assert_eq!(had_to_answer(Some(ms(4000)), Some(ms(4010))), TURN, "it slept but for a moment");
        assert_eq!(had_to_answer(Some(ms(4000)), Some(ms(7000))), TURN, "it ran on several processors");
        assert_eq!(had_to_answer(None, Some(ms(4000))), TURN, "nothing is known");
        assert_eq!(had_to_answer(Some(ms(4000)), None), TURN, "its process is gone");
    }
}
