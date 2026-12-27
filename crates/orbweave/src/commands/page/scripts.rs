use orbweave_engine::js_literal;
use orbweave_platform::{App, World};
use serde_json::Value;

use super::common::Then;
use super::engine;
use crate::browser::Browser;
use crate::command::Caller;
use crate::commands::surfaces::policy;
use crate::error::{CommandError, ErrorCode, Failure};

const SITE: &str = "return JSON.stringify({ ok: true, value: String(self.origin) });";
const MOVED: &str = "the page is now on ";

pub struct Script<'a> {
    pub command: &'static str,
    pub args: &'a Value,
    pub as_page: bool,
}

pub fn guard(site: Option<&str>) -> String {
    let Some(site) = site else {
        return String::new();
    };
    format!(
        "if (String(self.origin) !== {}) return JSON.stringify({{ ok: false, error: {{ code: \"moved\", message: {} + self.origin }} }});\n",
        js_literal(site),
        js_literal(MOVED)
    )
}

pub fn moved(failure: &Failure) -> bool {
    matches!(failure, Failure::Command(error) if error.code == ErrorCode::NotActionable && error.message.starts_with(MOVED))
}

pub fn site_of(url: &str) -> Option<String> {
    let origin = crate::commands::env::util::origin_of(url)?;
    let port = if origin.starts_with("https:") { ":443" } else { ":80" };
    Some(origin.strip_suffix(port).unwrap_or(&origin).to_owned())
}

pub fn allow(browser: &mut Browser, app: &mut App, caller: &Caller, tab: &str, script: Script<'_>, done: Then<Option<String>>) {
    let space = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()).unwrap_or_default();
    match policy::scripts_ask(browser, caller, &space, script.as_page) {
        Err(error) => return done(browser, app, Err(Failure::Command(error))),
        Ok(false) => return done(browser, app, Ok(None)),
        Ok(true) => {}
    }
    let (caller, command, args, tab_id) = (caller.clone(), script.command, script.args.clone(), tab.to_owned());
    let asked = move |browser: &mut Browser, app: &mut App, found: Result<Value, Failure>| {
        let allowed = found.and_then(|site| {
            let site = site.as_str().unwrap_or("null").to_owned();
            allow_on(browser, &caller, command, &args, Some(&tab_id), (&site, &space)).map_err(Failure::Command)?;
            Ok(Some(site))
        });
        done(browser, app, allowed);
    };
    engine::call_eval(browser, app, tab, World::Agent, SITE.into(), Box::new(asked));
}

pub fn allow_on(
    browser: &mut Browser,
    caller: &Caller,
    command: &'static str,
    args: &Value,
    tab: Option<&str>,
    place: (&str, &str),
) -> Result<(), CommandError> {
    match caller {
        Caller::Agent(agent) => policy::ask_for_script(browser, &agent.id, command, args, tab, place),
        Caller::Human(_) => Ok(()),
    }
}

pub fn still_allowed(browser: &Browser, caller: &Caller, allowed_on: (Option<&str>, &str), space: &str) -> bool {
    let (site, allowed_space) = allowed_on;
    (site.is_some() && allowed_space == space) || policy::scripts_ask(browser, caller, space, false) == Ok(false)
}

pub fn runs(command: &str, args: &Value) -> bool {
    let has = |args: &Value, key: &str| args.get(key).is_some_and(|value| !value.is_null());
    match command {
        "evaluate" => true,
        "wait.for" | "wait.any" => {
            has(args, "js") || args["conditions"].as_array().is_some_and(|list| list.iter().any(|item| has(item, "js")))
        }
        "watch.create" => has(args, "js"),
        "route" => has(args, "response"),
        "paste" => has(args, "html"),
        _ => false,
    }
}

pub fn question(site: &str) -> String {
    let place = if site == "null" { "a page without a site of its own" } else { site };
    format!("run scripts on {place}, where they can read everything the site keeps in this Space, such as your sign-in")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_site_is_written_as_the_page_writes_it() {
        assert_eq!(site_of("https://Example.com:443/a?b").as_deref(), Some("https://example.com"));
        assert_eq!(site_of("http://example.com:80").as_deref(), Some("http://example.com"));
        assert_eq!(site_of("http://example.com:443/").as_deref(), Some("http://example.com:443"));
        assert_eq!(site_of("about:blank"), None);
    }

    #[test]
    fn a_guard_names_the_site_as_text() {
        assert_eq!(guard(None), "");
        assert!(guard(Some("a\"b")).starts_with("if (String(self.origin) !== \"a\\\"b\") return "));
    }

    #[test]
    fn only_calls_that_carry_a_script_are_asked_for_by_site() {
        assert!(runs("evaluate", &json!({ "js": "1" })));
        assert!(runs("wait.for", &json!({ "js": "1" })) && !runs("wait.for", &json!({ "text": "Saved", "js": null })));
        assert!(runs("wait.any", &json!({ "conditions": [{ "text": "a" }, { "js": "1" }] })));
        assert!(runs("watch.create", &json!({ "js": "1" })) && !runs("watch.create", &json!({ "text": "a" })));
        assert!(runs("route", &json!({ "response": { "body": "" } })) && !runs("route", &json!({ "abort": true })));
        assert!(runs("paste", &json!({ "html": "<b>a</b>" })) && !runs("paste", &json!({ "text": "<b>a</b>" })));
        assert!(!runs("click", &json!({ "js": "1" })));
    }
}
