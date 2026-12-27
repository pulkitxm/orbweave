use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use orbweave_platform::{UserScript, World};
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::command::{Caller, Responder};
use crate::commands::env::storage::keeps_sign_ins;
use crate::commands::env::util::origin_of;
use crate::commands::env::{AGENT_HANDLER, js};
use crate::error::{CommandError, ErrorCode};

use super::engine::{redact_failure, redact_text};
use super::{TabState, script_applies};

pub const SHORTEST_KEPT: usize = 8;
const HAND: &str = include_str!("js/hand.js");

static KEPT: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

fn percent(value: &str, kept: fn(u8) -> bool) -> String {
    value.bytes().map(|byte| if kept(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
}

pub fn spellings(value: &str) -> Vec<String> {
    let component = percent(value, |byte| byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte));
    let form = percent(value, |byte| byte.is_ascii_alphanumeric() || b"-_.* ".contains(&byte)).replace(' ', "+");
    let address = percent(value, |byte| byte.is_ascii_graphic() && !b"\"<>#'".contains(&byte));
    let quoted = Value::from(value).to_string();
    let markup = value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let attribute = markup.replace('"', "&quot;");
    let mut all = vec![value.to_owned(), component, form, address, quoted[1..quoted.len() - 1].to_owned(), markup, attribute];
    all.sort();
    all.dedup();
    all
}

pub fn keep(spelling: &str, label: &str) {
    if spelling.len() >= SHORTEST_KEPT {
        KEPT.lock().unwrap_or_else(PoisonError::into_inner).insert(spelling.to_owned(), label.to_owned());
    }
}

fn kept() -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> =
        KEPT.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(spelling, label)| (spelling.clone(), label.clone())).collect();
    all.sort_by_key(|(spelling, _)| std::cmp::Reverse(spelling.len()));
    all
}

fn hide_in(value: &mut Value, secrets: &[(String, String)]) {
    match value {
        Value::String(text) => redact_text(text, secrets),
        Value::Array(items) => items.iter_mut().for_each(|item| hide_in(item, secrets)),
        Value::Object(map) => map.values_mut().for_each(|item| hide_in(item, secrets)),
        _ => {}
    }
}

pub fn hide(value: &mut Value) {
    let secrets = kept();
    if !secrets.is_empty() {
        hide_in(value, &secrets);
    }
}

pub fn hiding(caller: &Caller, responder: Responder) -> Responder {
    if !caller.is_agent() {
        return responder;
    }
    Responder::new(move |mut outcome| {
        match &mut outcome {
            Ok(value) => hide(value),
            Err(failure) => redact_failure(failure, &kept()),
        }
        responder.send(outcome);
    })
}

fn same_site(browser: &Browser, tab: &str, wanted: fn(&TabState) -> bool) -> bool {
    let site = origin_of(&browser.tab_url(tab));
    browser
        .page
        .tabs
        .iter()
        .filter(|(_, state)| wanted(state))
        .any(|(other, _)| other == tab || (site.is_some() && origin_of(&browser.tab_url(other)) == site))
}

pub fn run_script(browser: &mut Browser, caller: &Caller, tab: &str) -> Result<(), CommandError> {
    if caller.is_agent() { run_agent_script(browser, tab) } else { Ok(()) }
}

pub fn run_agent_script(browser: &mut Browser, tab: &str) -> Result<(), CommandError> {
    if same_site(browser, tab, |state| state.holds_secret) {
        return Err(CommandError::denied("a page of this site holds a filled secret, so agents cannot run scripts on it")
            .with_hint("submit the form or navigate first"));
    }
    browser.page.tab(tab).scripted = true;
    Ok(())
}

pub fn note_sign_in(browser: &mut Browser, tab: &str) {
    if let Some(space) = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()) {
        browser.env.signed_in.insert(space);
    }
}

pub fn hand_scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    if browser.state.find_tab(tab).is_none_or(|(space, _)| keeps_sign_ins(browser, &space.id)) {
        return Vec::new();
    }
    let source = js::installer(HAND, &json!({ "handler": AGENT_HANDLER }));
    vec![UserScript { source, world: World::Agent, all_frames: true }]
}

pub fn hold_secret(browser: &mut Browser, tab: &str) -> Result<(), CommandError> {
    let prepared = browser.page.scripts.iter().any(|script| script.agent.is_some() && script_applies(script, browser, tab));
    if prepared || same_site(browser, tab, |state| state.scripted) {
        return Err(CommandError::new(ErrorCode::NotActionable, "an agent ran a script on this site, so saved secrets stay out of it")
            .with_hint("reload its tabs, or ask the user to sign in"));
    }
    browser.page.tab(tab).holds_secret = true;
    note_sign_in(browser, tab);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_known_however_a_page_sends_it() {
        let all = spellings("p@ss \"w0rd\"&1");
        for sent in [
            "p@ss \"w0rd\"&1",
            "p%40ss%20%22w0rd%22%261",
            "p%40ss+%22w0rd%22%261",
            "p@ss%20%22w0rd%22&1",
            "p@ss \\\"w0rd\\\"&1",
            "p@ss \"w0rd\"&amp;1",
        ] {
            assert!(all.iter().any(|spelling| spelling == sent), "{sent} is not in {all:?}");
        }
        assert_eq!(spellings("plain1234"), ["plain1234"]);
    }
}
