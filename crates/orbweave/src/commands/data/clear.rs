use orbweave_core::site_key;
use orbweave_platform::App;
use orbweave_platform::slices::data::SiteData;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::site::space_flag;
use super::{Spec, field, flag, invalid, list, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::commands::browse::util::{ok, ok_shape, ok_text, since_ms};
use crate::commands::browse::{history, translate, window};
use crate::commands::env::bounce;
use crate::error::{CommandError, ErrorCode, Failure};

const SITE_TYPES: &[&str] = &["cookies", "storage", "cache", "permissions"];
const SPACE_TYPES: &[&str] = &["history", "archive", "cookies", "storage", "cache", "permissions"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chosen {
    pub data: Vec<SiteData>,
    pub permissions: bool,
    pub history: bool,
    pub archive: bool,
}

impl Chosen {
    pub fn parse(names: &[String], allowed: &[&str]) -> Result<Self, Failure> {
        if names.is_empty() {
            return Ok(Self { data: SiteData::ALL.to_vec(), permissions: true, ..Self::default() });
        }
        if let Some(wrong) = names.iter().find(|name| !allowed.contains(&name.as_str())) {
            return Err(invalid(format!("{wrong:?} is not one of {}", allowed.join(", "))));
        }
        let has = |name: &str| names.iter().any(|other| other == name);
        Ok(Self {
            data: SiteData::ALL.into_iter().filter(|kind| has(kind.as_str())).collect(),
            permissions: has("permissions"),
            history: has("history"),
            archive: has("archive"),
        })
    }

    pub fn names(&self) -> Vec<&'static str> {
        let history = self.history.then_some("history");
        let archive = self.archive.then_some("archive");
        let permissions = self.permissions.then_some("permissions");
        history.into_iter().chain(archive).chain(self.data.iter().map(|kind| kind.as_str())).chain(permissions).collect()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub whole: Vec<SiteData>,
    pub recent: Vec<SiteData>,
    pub older: Vec<&'static str>,
}

pub fn plan(chosen: &Chosen, timed: bool, limited: impl Fn(SiteData) -> bool) -> Plan {
    if !timed {
        return Plan { whole: chosen.data.clone(), recent: Vec::new(), older: Vec::new() };
    }
    let (recent, whole): (Vec<SiteData>, Vec<SiteData>) = chosen.data.iter().partition(|kind| limited(**kind));
    let older = whole.iter().map(|kind| kind.as_str()).chain(chosen.permissions.then_some("permissions")).collect();
    Plan { whole, recent, older }
}

pub fn not_limited_in_time() -> Vec<&'static str> {
    let all = Chosen { data: SiteData::ALL.to_vec(), permissions: true, ..Chosen::default() };
    plan(&all, true, SiteData::limited_in_time).older
}

pub fn commands() -> Vec<Command> {
    vec![data_clear(), show(), site_clear()]
}

fn data_clear() -> Command {
    let spec = Spec {
        id: "data.clear",
        title: "Clear Space data",
        summary: "Clear history, closed tabs, cookies, storage, cache or site permissions of a whole Space, everything or only a time span",
        when_to_use: "Use when the person wants to forget their browsing or be signed out everywhere in a Space; it cannot be undone. Saved passwords, bookmarks, downloads and open tabs stay",
        group: "data",
        cli: &["data", "clear"],
        positionals: &[],
        params: vec![
            space_flag(),
            Field::optional("everySpace", "Clear every Space; only a person can do this", Shape::Bool),
            Field::optional(
                "types",
                "What to clear: history, archive (closed tabs), cookies, storage, cache, permissions; defaults to all but history and archive",
                Shape::array(Shape::string()),
            ),
            Field::optional(
                "since",
                "Only what is newer than this span, such as 1h, 1d or 4w; leave out to clear everything",
                Shape::string(),
            ),
            Field::optional(
                "evenOlder",
                "With since: clear all of a kind that cannot be limited in time instead of refusing. Site permissions never can, storage only on Windows, cookies not on Linux",
                Shape::Bool,
            ),
        ],
        output: Shape::object(vec![
            Field::required("spaces", "Space ids that were cleared", Shape::array(Shape::string())),
            Field::required("types", "Kinds of data cleared", Shape::array(Shape::string())),
            Field::required("older", "Kinds that were cleared whole although since was given", Shape::array(Shape::string())),
            Field::required(
                "sites",
                "Sites whose data was removed; the engine does not name them for a time span",
                Shape::array(Shape::string()),
            ),
            Field::required("visits", "Number of visits removed from history", Shape::int_min(0)),
            Field::required("archived", "Number of closed tabs removed from the archive", Shape::int_min(0)),
            Field::required("permissions", "Number of permission decisions forgotten", Shape::int_min(0)),
        ]),
        permission: Permission::Sensitive,
        effects: Effects { destructive: true, ..Effects::WRITE },
        examples: &[
            Example {
                summary: "Clear cookies and storage of a Space",
                args: r#"{"space":"research","types":["cookies,storage"]}"#,
                cli: "data clear --space research --types cookies,storage",
            },
            Example {
                summary: "Forget the last hour of history and cache",
                args: r#"{"types":["history,cache"],"since":"1h"}"#,
                cli: "data clear --types history,cache --since 1h",
            },
        ],
    };
    Command::new(spec.build(), clear_spaces).with_text(clear_line)
}

fn show() -> Command {
    let spec = Spec {
        id: "data.clear.show",
        title: "Clear browsing data",
        summary: "Choose what to clear, how far back and in which Space",
        when_to_use: "Use when a person wants to clear history, cookies or cache by hand; it takes the keyboard, so agents are refused and use data_clear",
        group: "data",
        cli: &["data", "clear", "show"],
        positionals: &[],
        params: vec![],
        output: ok_shape(),
        permission: Permission::Manage,
        effects: Effects::WRITE,
        examples: &[Example { summary: "Open the dialog", args: "{}", cli: "data clear show" }],
    };
    Command::new(spec.build(), |ctx, _args, responder| {
        if ctx.caller.is_agent() {
            return responder.fail(CommandError::denied("this dialog is for a person").with_hint("data_clear"));
        }
        window::focus_chrome(ctx, json!({ "type": "clear", "whole": not_limited_in_time() }));
        responder.ok(ok());
    })
    .with_text(ok_text)
}

fn site_clear() -> Command {
    let spec = Spec {
        id: "site.data.clear",
        title: "Clear site data",
        summary: "Forget one site's cookies, storage, cache and permissions in a Space",
        when_to_use: "Use to sign out of one site or reset a broken site without touching other sites",
        group: "site",
        cli: &["site", "data", "clear"],
        positionals: &["origin"],
        params: vec![
            Field::required("origin", "Site host or URL such as example.com", Shape::string()),
            space_flag(),
            Field::optional("types", "What to clear: cookies, storage, cache, permissions; defaults to all", Shape::array(Shape::string())),
        ],
        output: Shape::object(vec![
            Field::required("space", "Space id", Shape::string()),
            Field::required("types", "Kinds of data cleared", Shape::array(Shape::string())),
            Field::required("sites", "Sites whose data was removed", Shape::array(Shape::string())),
            Field::required("permissions", "Number of permission decisions forgotten", Shape::int_min(0)),
        ]),
        permission: Permission::Sensitive,
        effects: Effects { destructive: true, ..Effects::WRITE },
        examples: &[
            Example { summary: "Forget a site", args: r#"{"origin":"example.com"}"#, cli: "site data clear example.com" },
            Example {
                summary: "Clear only a site's cookies",
                args: r#"{"origin":"example.com","types":["cookies"]}"#,
                cli: "site data clear example.com --types cookies",
            },
        ],
    };
    Command::new(spec.build(), clear_site).with_text(clear_line)
}

struct Job {
    space: String,
    data: Vec<SiteData>,
    since: Option<i64>,
}

struct Work {
    jobs: Vec<Job>,
    site: Option<String>,
    sites: Vec<String>,
    failed: Vec<String>,
}

type Finished = Box<dyn FnOnce(&mut Browser, &mut App, Vec<String>, Vec<String>)>;

fn work_through(browser: &mut Browser, app: &mut App, mut work: Work, finished: Finished) {
    let Some(job) = work.jobs.pop() else {
        work.sites.sort();
        work.sites.dedup();
        return finished(browser, app, work.sites, work.failed);
    };
    let Some(store) = browser.space_store(&job.space) else {
        work.failed.push("a Space that is gone".to_owned());
        return work_through(browser, app, work, finished);
    };
    let name = browser.state.space(&job.space).map(|space| space.name.clone()).unwrap_or_default();
    let sites: Vec<String> = work.site.iter().cloned().collect();
    if job.since.is_none() {
        bounce::before_data_clears(browser, &job.space, &sites, &job.data);
    }
    translate::clear(browser, &job.space);
    let kinds: Vec<&str> = job.data.iter().map(|kind| kind.as_str()).collect();
    let what = format!("{} in {name}", kinds.join(" and "));
    let space = job.space;
    let next = move |app: &mut App, cleared: Result<Vec<String>, String>| {
        crate::browser::with(app, move |browser, app| {
            match cleared {
                Ok(sites) => {
                    work.sites.extend(sites);
                    bounce::after_data_cleared(browser, app, &space);
                }
                Err(error) => work.failed.push(format!("{what}: {error}")),
            }
            work_through(browser, app, work, finished);
        });
    };
    match job.since {
        None => app.clear_site_data(store, sites, job.data, Box::new(next)),
        Some(since) => {
            app.clear_recent_site_data(store, job.data, since, Box::new(move |app, done| next(app, done.map(|()| Vec::new()))));
        }
    }
}

fn not_cleared(failed: &[String]) -> CommandError {
    let message = format!("everything else was cleared, but not {}", failed.join("; "));
    CommandError::new(ErrorCode::NotActionable, message).with_hint("the same command again")
}

fn clear_spaces(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let chosen = match Chosen::parse(&list(&args, "types"), SPACE_TYPES) {
        Ok(chosen) => chosen,
        Err(failure) => return responder.send(Err(failure)),
    };
    let since = match since_ms(&args, orbweave_sys::now_ms()) {
        Ok(since) => since,
        Err(error) => return responder.fail(error),
    };
    let every = flag(&args, "everySpace") == Some(true);
    if every && ctx.caller.is_agent() {
        return responder.fail(CommandError::denied("only a person can clear every Space at once").with_hint("data_clear with space"));
    }
    if every && text(&args, "space").is_some() {
        return responder.send(Err(invalid("give either space or everySpace, not both")));
    }
    let spaces = if every {
        ctx.browser.state.spaces.iter().map(|space| space.id.clone()).collect()
    } else {
        match ctx.browser.resolve_space(text(&args, "space")) {
            Ok(space) => vec![space],
            Err(error) => return responder.fail(error),
        }
    };
    let plan = plan(&chosen, since.is_some(), SiteData::limited_in_time);
    if !plan.older.is_empty() && flag(&args, "evenOlder") != Some(true) {
        let message = format!("{} cannot be limited in time on this system", plan.older.join(" and "));
        return responder.fail(CommandError::unsupported(message).with_hint("leave out since, or add evenOlder to clear all of them"));
    }
    let jobs = spaces.iter().flat_map(|space| {
        let job = |data: &Vec<SiteData>, since| Job { space: space.clone(), data: data.clone(), since };
        [job(&plan.whole, None), job(&plan.recent, since)]
    });
    let work = Work { jobs: jobs.filter(|job| !job.data.is_empty()).collect(), site: None, sites: Vec::new(), failed: Vec::new() };
    let finished: Finished = Box::new(move |browser, app, sites, mut failed| {
        let mut forgotten = 0;
        if chosen.permissions {
            forgotten = spaces.iter().filter_map(|id| browser.state.space_mut(id).map(|space| space.forget_permissions(None))).sum();
            browser.changed();
        }
        let only = (!every).then(|| spaces.clone());
        let archived = if chosen.archive { history::forget_closed(browser, only.as_deref(), since, &[]) } else { 0 };
        let mut visits = 0;
        if chosen.history {
            match history::forget_visits(browser, app, only, since, &[]) {
                Ok(removed) => visits = removed,
                Err(error) => failed.push(error.message),
            }
        }
        let answer = json!({
            "spaces": spaces,
            "types": chosen.names(),
            "older": plan.older,
            "sites": sites,
            "visits": visits,
            "archived": archived,
            "permissions": forgotten,
        });
        browser.events.emit("data.cleared", answer.clone());
        if failed.is_empty() { responder.ok(answer) } else { responder.fail(not_cleared(&failed)) }
    });
    work_through(ctx.browser, ctx.app, work, finished);
}

fn clear_site(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let site = site_key(text(&args, "origin").unwrap_or_default());
    if site.is_empty() {
        return responder.send(Err(invalid("origin must be a host such as example.com")));
    }
    let chosen = match Chosen::parse(&list(&args, "types"), SITE_TYPES) {
        Ok(chosen) => chosen,
        Err(failure) => return responder.send(Err(failure)),
    };
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let job = (!chosen.data.is_empty()).then(|| Job { space: space.clone(), data: chosen.data.clone(), since: None });
    let work = Work { jobs: job.into_iter().collect(), site: Some(site.clone()), sites: Vec::new(), failed: Vec::new() };
    let finished: Finished = Box::new(move |browser, _app, sites, failed| {
        let mut forgotten = 0;
        if chosen.permissions {
            forgotten = browser.state.space_mut(&space).map_or(0, |entry| entry.forget_permissions(Some(&site)));
            browser.changed();
        }
        let answer = json!({ "space": space, "types": chosen.names(), "sites": sites, "permissions": forgotten });
        browser.events.emit("data.cleared", answer.clone());
        if failed.is_empty() { responder.ok(answer) } else { responder.fail(not_cleared(&failed)) }
    });
    work_through(ctx.browser, ctx.app, work, finished);
}

pub fn clear_line(value: &Value) -> String {
    let words = |key: &str| -> Vec<&str> {
        value.get(key).and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
    };
    let place = if value.get("spaces").is_some() { words("spaces").join(",") } else { field(value, "space").to_owned() };
    let older = if words("older").is_empty() { String::new() } else { format!("; also older {}", words("older").join(",")) };
    format!("ok cleared {} in {place} ({} sites){older}", words("types").join(","), words("sites").len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(names: &[&str]) -> Result<Chosen, Failure> {
        Chosen::parse(&names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>(), SPACE_TYPES)
    }

    #[test]
    fn history_is_cleared_only_when_it_is_named() {
        let everything = parse(&[]).unwrap();
        assert_eq!(everything.names(), ["cookies", "storage", "cache", "permissions"]);
        assert_eq!(parse(&["storage", "history", "cookies", "cookies"]).unwrap().names(), ["history", "cookies", "storage"]);
        assert_eq!(parse(&["cache", "archive"]).unwrap().names(), ["archive", "cache"]);
        let permissions = parse(&["permissions"]).unwrap();
        assert!(permissions.data.is_empty() && permissions.permissions && !permissions.history);
        assert!(parse(&["passwords"]).is_err());
        assert!(Chosen::parse(&["history".to_owned()], SITE_TYPES).is_err());
    }

    #[test]
    fn a_span_of_time_names_every_kind_it_cannot_limit() {
        let chosen = parse(&["history", "cookies", "storage", "cache", "permissions"]).unwrap();
        let all_but_cookies = |kind| kind != SiteData::Cookies;
        assert_eq!(
            plan(&chosen, true, all_but_cookies),
            Plan {
                whole: vec![SiteData::Cookies],
                recent: vec![SiteData::Storage, SiteData::Cache],
                older: vec!["cookies", "permissions"]
            }
        );
        assert_eq!(plan(&chosen, true, |_| true).older, ["permissions"]);
        let whole = plan(&chosen, false, all_but_cookies);
        assert_eq!((whole.whole.len(), whole.recent.len(), whole.older.len()), (3, 0, 0));
        assert!(plan(&parse(&["history", "cache"]).unwrap(), true, all_but_cookies).older.is_empty());
    }

    #[test]
    fn the_dialog_is_told_what_this_system_cannot_limit() {
        let expected: &[&str] = if cfg!(target_os = "linux") {
            &["cookies", "storage", "permissions"]
        } else if cfg!(target_os = "macos") {
            &["storage", "permissions"]
        } else {
            &["permissions"]
        };
        assert_eq!(not_limited_in_time(), expected);
    }

    #[test]
    fn clear_lines_name_the_space_the_kinds_and_what_went_further_back() {
        let site = json!({ "space": "s1", "types": ["cookies", "storage"], "sites": ["a.test"], "permissions": 0 });
        assert_eq!(clear_line(&site), "ok cleared cookies,storage in s1 (1 sites)");
        let spaces = json!({ "spaces": ["s1", "s2"], "types": ["history", "cookies"], "older": ["cookies"], "sites": [] });
        assert_eq!(clear_line(&spaces), "ok cleared history,cookies in s1,s2 (0 sites); also older cookies");
    }
}
