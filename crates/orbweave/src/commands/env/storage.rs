use std::collections::{BTreeSet, VecDeque};

use orbweave_platform::slices::env::CookieKey;
use orbweave_platform::{App, Cookie, Store};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::network::write_private;
use super::util::{self, OpDone, flag, int, strings, text};
use super::{spec, tab_param};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const AREAS: &[&str] = &["local", "session"];

pub fn commands() -> Vec<Command> {
    vec![
        cookies_get(),
        cookies_set(),
        cookies_delete(),
        storage_get(),
        storage_set(),
        storage_state_export(),
        storage_state_import(),
        session_fork(),
        indexeddb_dump(),
    ]
}

fn space_param() -> Field {
    Field::optional("space", "Space whose browser data to use; defaults to the active Space", Shape::string())
}

fn space_and_store(browser: &Browser, args: &Value) -> Result<(String, Store), CommandError> {
    let space = browser.resolve_space(text(args, "space"))?;
    let store = browser.space_store(&space).ok_or_else(|| CommandError::not_found(format!("no Space {space}")).with_hint("spaces_list"))?;
    Ok((space, store))
}

fn domain_of(args: &Value) -> Option<String> {
    text(args, "domain")
        .map(|domain| domain.trim_start_matches('.').to_ascii_lowercase())
        .or_else(|| text(args, "url").and_then(util::host_of))
}

pub fn domain_matches(cookie_domain: &str, wanted: &str) -> bool {
    let cookie = cookie_domain.trim_start_matches('.').to_ascii_lowercase();
    cookie == wanted || wanted.ends_with(&format!(".{cookie}")) || cookie.ends_with(&format!(".{wanted}"))
}

fn select(cookies: Vec<Cookie>, domain: Option<&str>, names: &[String]) -> Vec<Cookie> {
    cookies
        .into_iter()
        .filter(|cookie| domain.is_none_or(|domain| domain_matches(&cookie.domain, domain)))
        .filter(|cookie| names.is_empty() || names.contains(&cookie.name))
        .collect()
}

pub fn cookie_json(cookie: &Cookie, with_value: bool) -> Value {
    let mut out = json!({
        "name": cookie.name,
        "domain": cookie.domain,
        "path": cookie.path,
        "expires": cookie.expires.unwrap_or(-1.0),
        "secure": cookie.secure,
        "httpOnly": cookie.http_only,
        "sameSite": cookie.same_site.clone().unwrap_or_else(|| "Lax".into()),
    });
    if with_value {
        out["value"] = json!(cookie.value);
    }
    out
}

pub fn cookie_from(value: &Value) -> Result<Cookie, String> {
    let name = value.get("name").and_then(Value::as_str).filter(|name| !name.is_empty()).ok_or("a cookie needs a name")?;
    let domain = value
        .get("domain")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| value.get("url").and_then(Value::as_str).and_then(util::host_of))
        .ok_or_else(|| format!("cookie {name} needs a domain or url"))?;
    let expires = value.get("expires").and_then(Value::as_f64).filter(|expires| *expires > 0.0);
    let same_site = value.get("sameSite").and_then(Value::as_str).map(|same| {
        let mut chars = same.chars();
        chars.next().map(|first| first.to_ascii_uppercase().to_string() + &chars.as_str().to_ascii_lowercase()).unwrap_or_default()
    });
    Ok(Cookie {
        name: name.to_owned(),
        value: value.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
        domain,
        path: value.get("path").and_then(Value::as_str).unwrap_or("/").to_owned(),
        expires,
        secure: value.get("secure").and_then(Value::as_bool).unwrap_or(false),
        http_only: value.get("httpOnly").and_then(Value::as_bool).unwrap_or(false),
        same_site,
    })
}

fn cookie_shape() -> Shape {
    Shape::object(vec![
        Field::required("name", "Cookie name", Shape::string()),
        Field::required("domain", "Cookie domain", Shape::string()),
        Field::required("path", "Cookie path", Shape::string()),
        Field::required("expires", "Expiry in Unix seconds, -1 for a session cookie", Shape::number()),
        Field::required("secure", "Sent only over HTTPS", Shape::Bool),
        Field::required("httpOnly", "Hidden from page scripts", Shape::Bool),
        Field::required("sameSite", "Strict, Lax or None", Shape::string()),
        Field::optional("value", "Value, only with the cookie read grant", Shape::string()),
    ])
}

fn cookies_get() -> Command {
    let spec = spec(
        "cookies.get",
        "Get cookies",
        "List a site's cookies with their flags; values need a grant",
        "Use to check whether a login cookie exists or when it expires",
        "storage",
        &["cookies", "get"],
        &[],
        vec![
            Field::optional("url", "Site URL", Shape::formatted("uri")),
            Field::optional("domain", "Site domain such as example.com", Shape::string()),
            Field::optional("names", "Only these cookie names", Shape::array(Shape::string())),
            Field::optional("values", "Include values; allowed in ephemeral Spaces and Spaces granted in settings", Shape::Bool)
                .with_default(json!(false)),
            space_param(),
        ],
        Shape::object(vec![Field::required("cookies", "Matching cookies", Shape::array(cookie_shape()))]),
        Permission::Sensitive,
        Effects::READ,
        &[
            Example { summary: "Cookies of a domain", args: r#"{"domain":"example.com"}"#, cli: "cookies get --domain example.com" },
            Example {
                summary: "One cookie's value in a Space",
                args: r#"{"domain":"example.com","names":["sid"],"values":true,"space":"scratch"}"#,
                cli: "cookies get --domain example.com --names sid --values --space scratch",
            },
        ],
    );
    Command::new(spec, cookies_get_handler).with_text(cookies_text)
}

fn cookies_text(value: &Value) -> String {
    let cookies = value["cookies"].as_array().cloned().unwrap_or_default();
    if cookies.is_empty() {
        return "no cookies".into();
    }
    cookies
        .iter()
        .map(|cookie| {
            let mut flags = Vec::new();
            if cookie["secure"] == true {
                flags.push("secure");
            }
            if cookie["httpOnly"] == true {
                flags.push("httpOnly");
            }
            let expires = cookie["expires"]
                .as_f64()
                .filter(|expires| *expires > 0.0)
                .map(|expires| util::iso_time((expires * 1000.0) as i64))
                .unwrap_or_else(|| "session".into());
            let mut line = format!(
                "{} {}{} {} {}",
                cookie["name"].as_str().unwrap_or_default(),
                cookie["domain"].as_str().unwrap_or_default(),
                cookie["path"].as_str().unwrap_or_default(),
                expires,
                flags.join(",")
            );
            if let Some(value) = cookie["value"].as_str() {
                line.push_str(&format!(" = {value}"));
            }
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn granted_through_forks(space: &str, forks: &std::collections::HashMap<String, String>, granted: impl Fn(&str) -> bool) -> bool {
    let mut current = space.to_owned();
    for _ in 0..16 {
        if !granted(&current) {
            return false;
        }
        match forks.get(&current) {
            Some(source) => current.clone_from(source),
            None => return true,
        }
    }
    false
}

pub fn space_values_allowed(browser: &Browser, space: &str) -> bool {
    granted_through_forks(space, &browser.env.forks, |id| {
        let ephemeral = browser.state.space(id).is_some_and(|space| space.ephemeral);
        browser.settings.env.cookie_values_allowed(id, ephemeral)
    })
}

pub fn keeps_sign_ins(browser: &Browser, space: &str) -> bool {
    !granted_through_forks(space, &browser.env.forks, |id| {
        browser.state.space(id).is_some_and(|space| space.ephemeral) && !browser.env.signed_in.contains(id)
    })
}

fn values_allowed(ctx: &Ctx<'_>, space: &str) -> bool {
    !ctx.caller.is_agent() || space_values_allowed(ctx.browser, space)
}

fn values_denied() -> CommandError {
    CommandError::denied("cookie values in this Space are session credentials and need the cookie read grant")
        .with_hint("ask the person to add the Space to env.cookie_value_spaces; a fork of a Space without the grant has no grant either")
}

fn cookies_get_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (space, store) = match space_and_store(ctx.browser, &args) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    let with_values = flag(&args, "values") == Some(true);
    if with_values && !values_allowed(ctx, &space) {
        return responder.fail(values_denied());
    }
    let domain = domain_of(&args);
    let names = strings(&args, "names");
    ctx.app.cookies(
        store,
        Box::new(move |_app, result| match result {
            Ok(cookies) => {
                let cookies: Vec<Value> =
                    select(cookies, domain.as_deref(), &names).iter().map(|cookie| cookie_json(cookie, with_values)).collect();
                responder.ok(json!({ "cookies": cookies }));
            }
            Err(error) => responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be read: {error}"))),
        }),
    );
}

fn cookies_set() -> Command {
    let spec = spec(
        "cookies.set",
        "Set cookies",
        "Add or replace cookies in a Space",
        "Use to seed a test session or accept a consent cookie without clicking a banner",
        "storage",
        &["cookies", "set"],
        &[],
        vec![
            Field::required(
                "cookies",
                "Cookies to set: name, value, domain or url, and optional path, expires, secure, httpOnly, sameSite",
                Shape::array(Shape::object(vec![
                    Field::required("name", "Cookie name", Shape::string()),
                    Field::optional("value", "Cookie value", Shape::string()),
                    Field::optional("domain", "Cookie domain", Shape::string()),
                    Field::optional("url", "Site URL used for the domain", Shape::string()),
                    Field::optional("path", "Cookie path", Shape::string()),
                    Field::optional("expires", "Expiry in Unix seconds", Shape::number()),
                    Field::optional("secure", "Sent only over HTTPS", Shape::Bool),
                    Field::optional("httpOnly", "Hidden from page scripts", Shape::Bool),
                    Field::optional("sameSite", "Strict, Lax or None", Shape::string()),
                ])),
            ),
            space_param(),
        ],
        Shape::object(vec![
            Field::required("ok", "The cookies were stored", Shape::Bool),
            Field::required("count", "Cookies set", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects { idempotent: true, ..Effects::WRITE },
        &[Example {
            summary: "Accept a consent cookie",
            args: r#"{"cookies":[{"name":"consent","value":"yes","domain":"example.com"}]}"#,
            cli: r#"cookies set --cookies '{"name":"consent","value":"yes","domain":"example.com"}'"#,
        }],
    );
    Command::new(spec, cookies_set_handler).with_text(|value| format!("set {} cookies", value["count"]))
}

fn cookies_set_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (_, store) = match space_and_store(ctx.browser, &args) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    let list = args.get("cookies").and_then(Value::as_array).cloned().unwrap_or_default();
    let cookies: Result<Vec<Cookie>, String> = list.iter().map(cookie_from).collect();
    let cookies = match cookies {
        Ok(cookies) => cookies,
        Err(error) => return responder.fail(CommandError::not_found(error).with_hint("give each cookie a name and a domain or url")),
    };
    let count = cookies.len();
    ctx.app.set_cookies(
        store,
        cookies,
        Box::new(move |_app, result| match result {
            Ok(()) => responder.ok(json!({ "ok": true, "count": count })),
            Err(error) => responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be set: {error}"))),
        }),
    );
}

fn cookies_delete() -> Command {
    let spec = spec(
        "cookies.delete",
        "Delete cookies",
        "Delete a site's cookies, or only the named ones",
        "Use to sign a test session out or reset a site's consent state",
        "storage",
        &["cookies", "delete"],
        &[],
        vec![
            Field::optional("url", "Site URL", Shape::formatted("uri")),
            Field::optional("domain", "Site domain such as example.com", Shape::string()),
            Field::optional("names", "Only these cookie names", Shape::array(Shape::string())),
            space_param(),
        ],
        Shape::object(vec![Field::required("count", "Cookies deleted", Shape::integer())]),
        Permission::Sensitive,
        Effects { destructive: true, ..Effects::WRITE },
        &[
            Example {
                summary: "Delete a domain's cookies",
                args: r#"{"domain":"example.com"}"#,
                cli: "cookies delete --domain example.com",
            },
            Example {
                summary: "Delete one cookie",
                args: r#"{"domain":"example.com","names":["sid"]}"#,
                cli: "cookies delete --domain example.com --names sid",
            },
        ],
    );
    Command::new(spec, cookies_delete_handler).with_text(|value| format!("deleted {} cookies", value["count"]))
}

fn cookies_delete_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (space, store) = match space_and_store(ctx.browser, &args) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    let Some(domain) = domain_of(&args) else {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, "say which site's cookies to delete").with_hint("pass --domain or --url"));
    };
    let names = strings(&args, "names");
    ctx.app.cookies(
        store,
        Box::new(move |app, result| {
            let cookies = match result {
                Ok(cookies) => cookies,
                Err(error) => {
                    return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be read: {error}")));
                }
            };
            let keys: Vec<CookieKey> = select(cookies, Some(&domain), &names)
                .into_iter()
                .map(|cookie| CookieKey { name: cookie.name, domain: cookie.domain, path: cookie.path })
                .collect();
            if keys.is_empty() {
                return responder.ok(json!({ "count": 0 }));
            }
            app.env_delete_cookies(
                store,
                keys,
                Box::new(move |app, result| match result {
                    Ok(count) => {
                        crate::browser::with(app, move |browser, app| super::bounce::after_data_cleared(browser, app, &space));
                        responder.ok(json!({ "count": count }));
                    }
                    Err(error) => {
                        responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be deleted: {error}")))
                    }
                }),
            );
        }),
    );
}

fn origin_param() -> Field {
    Field::optional("origin", "Site origin such as https://example.com; defaults to the current tab's page", Shape::string())
}

fn storage_get() -> Command {
    let spec = spec(
        "storage.get",
        "Get web storage",
        "Read localStorage or sessionStorage of a page, values truncated",
        "Use to inspect app state a page keeps in the browser, such as feature flags or a cart",
        "storage",
        &["storage", "get"],
        &["type"],
        vec![
            Field::required("type", "local or session", Shape::one_of(AREAS)),
            Field::optional("keys", "Only these keys", Shape::array(Shape::string())),
            Field::optional("maxChars", "Cap on each value", Shape::int_range(1, 1_000_000)).with_default(json!(2000)),
            origin_param(),
            space_param(),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("origin", "Origin the values belong to", Shape::string()),
            Field::required("entries", "Keys and values", Shape::map(Shape::string())),
            Field::required("truncated", "Keys whose values were cut", Shape::array(Shape::string())),
            Field::required("total", "Keys in the area", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects::READ,
        &[
            Example { summary: "Read the current page's localStorage", args: r#"{"type":"local"}"#, cli: "storage get local" },
            Example {
                summary: "Read one key of a site",
                args: r#"{"type":"local","keys":["cart"],"origin":"https://example.com"}"#,
                cli: "storage get local --keys cart --origin https://example.com",
            },
        ],
    );
    Command::new(spec, storage_get_handler).with_text(|value| {
        let entries = value["entries"].as_object().cloned().unwrap_or_default();
        if entries.is_empty() {
            return format!("{} has no entries", value["origin"].as_str().unwrap_or_default());
        }
        entries.iter().map(|(key, value)| format!("{key} = {}", value.as_str().unwrap_or_default())).collect::<Vec<_>>().join("\n")
    })
}

fn in_origin(ctx: &mut Ctx<'_>, args: &Value, op: &'static str, payload: Value, done: OpDone) {
    let owner = ctx.caller.agent_id().map(str::to_owned);
    if let Some(origin) = text(args, "origin").map(str::to_owned) {
        let space = match ctx.browser.resolve_space(text(args, "space")) {
            Ok(space) => space,
            Err(error) => return done(ctx.browser, ctx.app, Err(error)),
        };
        let url = if origin.contains("://") { origin } else { format!("https://{origin}") };
        return util::origin_tab(
            ctx.browser,
            ctx.app,
            &space,
            &url,
            owner,
            Box::new(move |browser: &mut Browser, app: &mut App, borrowed| match borrowed {
                Ok(borrowed) => {
                    let webview = borrowed.webview;
                    util::run_op(
                        app,
                        webview,
                        op,
                        &payload,
                        Box::new(move |browser, app, result| {
                            borrowed.release(browser, app);
                            done(browser, app, result);
                        }),
                    );
                }
                Err(error) => done(browser, app, Err(error)),
            }),
        );
    }
    match util::target(ctx, args, Permission::Sensitive) {
        Ok((_, webview)) => util::run_op(ctx.app, webview, op, &payload, done),
        Err(error) => done(ctx.browser, ctx.app, Err(error)),
    }
}

fn storage_get_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let payload = json!({ "type": text(&args, "type").unwrap_or("local"), "keys": strings(&args, "keys"), "maxChars": int(&args, "maxChars").unwrap_or(2000) });
    in_origin(ctx, &args, "storageGet", payload, Box::new(move |_, _, result| responder.result(result)));
}

fn storage_set() -> Command {
    let spec = spec(
        "storage.set",
        "Set web storage",
        "Write or remove localStorage or sessionStorage entries of a page",
        "Use to set app state such as a dismissed banner or a test flag; null removes a key",
        "storage",
        &["storage", "set"],
        &["type"],
        vec![
            Field::required("type", "local or session", Shape::one_of(AREAS)),
            Field::required("entries", "Keys and values; null removes a key", Shape::map(Shape::Any)),
            Field::optional("clear", "Clear the area first", Shape::Bool).with_default(json!(false)),
            origin_param(),
            space_param(),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("origin", "Origin that changed", Shape::string()),
            Field::required("count", "Entries written or removed", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example {
                summary: "Dismiss a banner",
                args: r#"{"type":"local","entries":{"banner":"dismissed"}}"#,
                cli: r#"storage set local --entries '{"banner":"dismissed"}'"#,
            },
            Example {
                summary: "Remove a key",
                args: r#"{"type":"session","entries":{"draft":null}}"#,
                cli: r#"storage set session --entries '{"draft":null}'"#,
            },
        ],
    );
    Command::new(spec, storage_set_handler)
        .with_text(|value| format!("wrote {} entries on {}", value["count"], value["origin"].as_str().unwrap_or_default()))
}

fn storage_set_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let payload = json!({ "type": text(&args, "type").unwrap_or("local"), "entries": args.get("entries").cloned().unwrap_or(json!({})), "clear": flag(&args, "clear") == Some(true) });
    in_origin(ctx, &args, "storageSet", payload, Box::new(move |_, _, result| responder.result(result)));
}

type CollectDone = Box<dyn FnOnce(&mut Browser, &mut App, Vec<Value>)>;

fn collect_local(
    browser: &mut Browser,
    app: &mut App,
    space: String,
    mut origins: VecDeque<String>,
    mut acc: Vec<Value>,
    owner: Option<String>,
    done: CollectDone,
) {
    let Some(origin) = origins.pop_front() else {
        return done(browser, app, acc);
    };
    let next_space = space.clone();
    let url = origin.clone();
    util::origin_tab(
        browser,
        app,
        &space,
        &url,
        owner.clone(),
        Box::new(move |browser: &mut Browser, app: &mut App, borrowed| match borrowed {
            Ok(borrowed) => {
                let webview = borrowed.webview;
                util::run_op(
                    app,
                    webview,
                    "localAll",
                    &json!({}),
                    Box::new(move |browser, app, result| {
                        borrowed.release(browser, app);
                        match result {
                            Ok(value) => acc.push(value),
                            Err(error) => acc.push(json!({ "origin": origin, "localStorage": [], "error": error.message })),
                        }
                        collect_local(browser, app, next_space, origins, acc, owner, done);
                    }),
                );
            }
            Err(error) => {
                acc.push(json!({ "origin": origin, "localStorage": [], "error": error.message }));
                collect_local(browser, app, next_space, origins, acc, owner, done);
            }
        }),
    );
}

type WriteDone = Box<dyn FnOnce(&mut Browser, &mut App, usize)>;

fn write_local(
    browser: &mut Browser,
    app: &mut App,
    space: String,
    mut items: VecDeque<(String, Map<String, Value>)>,
    count: usize,
    owner: Option<String>,
    done: WriteDone,
) {
    let Some((origin, entries)) = items.pop_front() else {
        return done(browser, app, count);
    };
    if entries.is_empty() {
        return write_local(browser, app, space, items, count, owner, done);
    }
    let next_space = space.clone();
    let url = origin.clone();
    util::origin_tab(
        browser,
        app,
        &space,
        &url,
        owner.clone(),
        Box::new(move |browser: &mut Browser, app: &mut App, borrowed| match borrowed {
            Ok(borrowed) => {
                let webview = borrowed.webview;
                util::run_op(
                    app,
                    webview,
                    "storageSet",
                    &json!({ "type": "local", "entries": entries }),
                    Box::new(move |browser, app, result| {
                        borrowed.release(browser, app);
                        let written = if result.is_ok() { 1 } else { 0 };
                        write_local(browser, app, next_space, items, count + written, owner, done);
                    }),
                );
            }
            Err(_) => write_local(browser, app, next_space, items, count, owner, done),
        }),
    );
}

fn open_origins(browser: &Browser, space: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    browser
        .state
        .space(space)
        .map(|space| {
            space
                .tabs()
                .iter()
                .filter(|tab| browser.tabs.webview(&tab.id).is_some())
                .filter_map(|tab| util::origin_of(&tab.url))
                .filter(|origin| seen.insert(origin.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn wanted_origins(browser: &Browser, space: &str, args: &Value) -> Vec<String> {
    let given: Vec<String> = strings(args, "origins")
        .into_iter()
        .filter_map(|origin| util::origin_of(&if origin.contains("://") { origin.clone() } else { format!("https://{origin}") }))
        .collect();
    if given.is_empty() { open_origins(browser, space) } else { given }
}

fn hosts_of(origins: &[String]) -> Vec<String> {
    origins.iter().filter_map(|origin| util::host_of(origin)).collect()
}

fn state_cookies(cookies: Vec<Cookie>, hosts: &[String], filter: bool) -> Vec<Value> {
    cookies
        .iter()
        .filter(|cookie| !filter || hosts.iter().any(|host| domain_matches(&cookie.domain, host)))
        .map(|cookie| cookie_json(cookie, true))
        .collect()
}

fn storage_state_export() -> Command {
    let spec = spec(
        "storage.state.export",
        "Export storage state",
        "Save a Space's cookies and localStorage as Playwright-compatible JSON",
        "Use to move a signed-in session to a remote or headless instance, with the person's approval",
        "storage",
        &["storage", "state", "export"],
        &[],
        vec![
            space_param(),
            Field::optional(
                "origins",
                "Only these origins; defaults to the origins of the Space's open tabs",
                Shape::array(Shape::string()),
            ),
            Field::optional("path", "File to write; relative paths go in the agent folder", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("path", "State file, readable only by you", Shape::string()),
            Field::required("cookies", "Cookies written", Shape::integer()),
            Field::required("origins", "Origins with localStorage written", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example {
                summary: "Export the work Space",
                args: r#"{"space":"work","path":"state.json"}"#,
                cli: "storage state export --space work --path state.json",
            },
            Example {
                summary: "Export one site",
                args: r#"{"origins":["https://example.com"]}"#,
                cli: "storage state export --origins https://example.com",
            },
        ],
    );
    Command::new(spec, export_handler).with_text(|value| {
        format!("wrote {} cookies and {} origins to {}", value["cookies"], value["origins"], value["path"].as_str().unwrap_or_default())
    })
}

fn export_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (space, store) = match space_and_store(ctx.browser, &args) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    if !values_allowed(ctx, &space) {
        return responder.fail(values_denied());
    }
    let explicit = !strings(&args, "origins").is_empty();
    let origins = wanted_origins(ctx.browser, &space, &args);
    let path = match util::output_path(ctx.browser, ctx.caller, text(&args, "path"), &format!("storage-state-{}.json", util::stamp())) {
        Ok(path) => path,
        Err(error) => return responder.fail(error),
    };
    let owner = ctx.caller.agent_id().map(str::to_owned);
    ctx.app.cookies(
        store,
        Box::new(move |app, result| {
            let cookies = match result {
                Ok(cookies) => cookies,
                Err(error) => return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be read: {error}"))),
            };
            let cookies = state_cookies(cookies, &hosts_of(&origins), explicit);
            crate::browser::with(app, move |browser, app| {
                collect_local(
                    browser,
                    app,
                    space,
                    origins.into(),
                    Vec::new(),
                    owner,
                    Box::new(move |_, _, locals| {
                        let locals: Vec<Value> = locals.into_iter().map(|mut local| {
                            if let Some(object) = local.as_object_mut() {
                                object.remove("error");
                            }
                            local
                        }).collect();
                        let state = json!({ "cookies": cookies, "origins": locals });
                        let bytes = serde_json::to_vec_pretty(&state).unwrap_or_default();
                        responder.result(write_private(&path, &bytes).map(|()| {
                            json!({ "path": path.display().to_string(), "cookies": state["cookies"].as_array().map_or(0, Vec::len), "origins": state["origins"].as_array().map_or(0, Vec::len) })
                        }));
                    }),
                );
            });
        }),
    );
}

fn storage_state_import() -> Command {
    let spec = spec(
        "storage.state.import",
        "Import storage state",
        "Load cookies and localStorage from a storage state file into a Space",
        "Use on a remote or headless instance to continue a session exported elsewhere",
        "storage",
        &["storage", "state", "import"],
        &[],
        vec![
            Field::required("path", "Storage state JSON file", Shape::string()),
            Field::optional("space", "Space to load into; defaults to a new ephemeral Space", Shape::string()),
            Field::optional("name", "Name for the new Space", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("space", "Space id that holds the session", Shape::string()),
            Field::required("cookies", "Cookies loaded", Shape::integer()),
            Field::required("origins", "Origins whose localStorage was loaded", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example {
                summary: "Load into a new ephemeral Space",
                args: r#"{"path":"state.json"}"#,
                cli: "storage state import --path state.json",
            },
            Example {
                summary: "Load into an existing Space",
                args: r#"{"path":"state.json","space":"work"}"#,
                cli: "storage state import --path state.json --space work",
            },
        ],
    );
    Command::new(spec, import_handler).with_text(|value| {
        format!("loaded {} cookies and {} origins into {}", value["cookies"], value["origins"], value["space"].as_str().unwrap_or_default())
    })
}

fn new_space(browser: &mut Browser, name: &str) -> String {
    let id = browser.state.add_space(name, "flask");
    if let Some(space) = browser.state.space_mut(&id) {
        space.ephemeral = true;
    }
    browser.changed();
    id
}

fn load_state(browser: &mut Browser, app: &mut App, space: String, state: Value, owner: Option<String>, responder: Responder) {
    let Some(store) = browser.space_store(&space) else {
        return responder.fail(CommandError::not_found(format!("no Space {space}")));
    };
    browser.env.signed_in.insert(space.clone());
    let cookies: Vec<Cookie> =
        state["cookies"].as_array().map(|items| items.iter().filter_map(|item| cookie_from(item).ok()).collect()).unwrap_or_default();
    let count = cookies.len();
    let locals: VecDeque<(String, Map<String, Value>)> = state["origins"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let origin = item["origin"].as_str()?.to_owned();
                    let mut entries = Map::new();
                    for pair in item["localStorage"].as_array()? {
                        entries.insert(pair["name"].as_str()?.to_owned(), pair["value"].clone());
                    }
                    Some((origin, entries))
                })
                .collect()
        })
        .unwrap_or_default();
    app.set_cookies(
        store,
        cookies,
        Box::new(move |app, result| {
            if let Err(error) = result {
                return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be set: {error}")));
            }
            crate::browser::with(app, move |browser, app| {
                let target = space.clone();
                write_local(
                    browser,
                    app,
                    space,
                    locals,
                    0,
                    owner,
                    Box::new(move |_, _, origins| responder.ok(json!({ "space": target, "cookies": count, "origins": origins }))),
                );
            });
        }),
    );
}

fn import_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let raw = text(&args, "path").unwrap_or_default();
    let path = util::inside(&util::caller_folder(ctx.browser, ctx.caller), raw)
        .and_then(|path| util::guard_file(ctx.browser, ctx.caller, &path).map(|()| path));
    let path = match path {
        Ok(path) => path,
        Err(error) => return responder.fail(error),
    };
    let state: Value = match std::fs::read(&path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
    {
        Ok(state) => state,
        Err(error) => {
            return responder.fail(
                CommandError::not_found(format!("cannot read {}: {error}", path.display()))
                    .with_hint("export one with storage_state_export"),
            );
        }
    };
    if !state["cookies"].is_array() && !state["origins"].is_array() {
        return responder.fail(CommandError::not_found(format!("{} is not a storage state file", path.display())));
    }
    let space = match text(&args, "space") {
        Some(space) => match ctx.browser.resolve_space(Some(space)) {
            Ok(space) => space,
            Err(error) => return responder.fail(error),
        },
        None => new_space(ctx.browser, text(&args, "name").unwrap_or("Imported")),
    };
    let owner = ctx.caller.agent_id().map(str::to_owned);
    load_state(ctx.browser, ctx.app, space, state, owner, responder);
}

fn session_fork() -> Command {
    let spec = spec(
        "session.fork",
        "Fork a session",
        "Copy a Space's cookies and localStorage into a new temporary Space",
        "Use to work in parallel with the same logins without touching the person's tabs or storage",
        "storage",
        &["session", "fork"],
        &["space"],
        vec![
            Field::required("space", "Space to copy from", Shape::string()),
            Field::optional("origins", "Only these origins; defaults to the origins of its open tabs", Shape::array(Shape::string())),
            Field::optional("ephemeral", "Make the copy an ephemeral Space that is deleted on quit", Shape::Bool).with_default(json!(true)),
            Field::optional("name", "Name for the new Space", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("space", "New Space id", Shape::string()),
            Field::required("cookies", "Cookies copied", Shape::integer()),
            Field::required("origins", "Origins whose localStorage was copied", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example { summary: "Fork the work Space", args: r#"{"space":"work"}"#, cli: "session fork work" },
            Example {
                summary: "Fork one site's session",
                args: r#"{"space":"work","origins":["https://example.com"],"name":"Scratch"}"#,
                cli: "session fork work --origins https://example.com --name Scratch",
            },
        ],
    );
    Command::new(spec, fork_handler).with_text(|value| {
        format!(
            "forked into {} with {} cookies and {} origins",
            value["space"].as_str().unwrap_or_default(),
            value["cookies"],
            value["origins"]
        )
    })
}

fn fork_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (source, store) = match space_and_store(ctx.browser, &args) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    let explicit = !strings(&args, "origins").is_empty();
    let origins = wanted_origins(ctx.browser, &source, &args);
    let source_name = ctx.browser.state.space(&source).map(|space| space.name.clone()).unwrap_or_default();
    let name = text(&args, "name").map(str::to_owned).unwrap_or_else(|| format!("{source_name} fork"));
    let target = new_space(ctx.browser, &name);
    ctx.browser.env.forks.insert(target.clone(), source.clone());
    if flag(&args, "ephemeral") == Some(false)
        && let Some(space) = ctx.browser.state.space_mut(&target)
    {
        space.ephemeral = false;
    }
    let owner = ctx.caller.agent_id().map(str::to_owned);
    ctx.app.cookies(
        store,
        Box::new(move |app, result| {
            let cookies = match result {
                Ok(cookies) => cookies,
                Err(error) => {
                    return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cookies could not be read: {error}")));
                }
            };
            let cookies = state_cookies(cookies, &hosts_of(&origins), explicit);
            crate::browser::with(app, move |browser, app| {
                let collect_owner = owner.clone();
                collect_local(
                    browser,
                    app,
                    source,
                    origins.into(),
                    Vec::new(),
                    collect_owner,
                    Box::new(move |browser, app, locals| {
                        let state = json!({ "cookies": cookies, "origins": locals });
                        load_state(browser, app, target, state, owner, responder);
                    }),
                );
            });
        }),
    );
}

fn indexeddb_dump() -> Command {
    let spec = spec(
        "indexeddb.dump",
        "Dump IndexedDB",
        "Read rows from one IndexedDB object store of a site",
        "Use to inspect data an offline-capable web app keeps in the browser",
        "storage",
        &["indexeddb", "dump"],
        &["origin"],
        vec![
            Field::required("origin", "Site origin such as https://example.com", Shape::string()),
            Field::required("db", "Database name", Shape::string()),
            Field::required("store", "Object store name", Shape::string()),
            Field::optional("limit", "Rows to return", Shape::int_range(1, 10_000)).with_default(json!(50)),
            space_param(),
        ],
        Shape::object(vec![
            Field::required("origin", "Origin read", Shape::string()),
            Field::required(
                "rows",
                "Rows with key and value",
                Shape::array(Shape::object(vec![
                    Field::required("key", "Row key", Shape::Any),
                    Field::required("value", "Row value", Shape::Any),
                ])),
            ),
            Field::required("count", "Rows in the store", Shape::integer()),
        ]),
        Permission::Sensitive,
        Effects::READ,
        &[Example {
            summary: "Read an app's items",
            args: r#"{"origin":"https://example.com","db":"app","store":"items"}"#,
            cli: "indexeddb dump https://example.com --db app --store items",
        }],
    );
    Command::new(spec, idb_handler).with_text(|value| {
        let rows = value["rows"].as_array().cloned().unwrap_or_default();
        let mut lines = vec![format!("{} of {} rows", rows.len(), value["count"])];
        lines.extend(rows.iter().map(|row| format!("{} = {}", row["key"], row["value"])));
        lines.join("\n")
    })
}

fn idb_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let payload = json!({ "db": text(&args, "db"), "store": text(&args, "store"), "limit": int(&args, "limit").unwrap_or(50) });
    in_origin(ctx, &args, "idbDump", payload, Box::new(move |_, _, result| responder.result(result)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str) -> Cookie {
        Cookie {
            name: name.into(),
            value: "v".into(),
            domain: domain.into(),
            path: "/".into(),
            expires: None,
            secure: true,
            http_only: true,
            same_site: None,
        }
    }

    #[test]
    fn forks_keep_the_grant_of_their_source() {
        let forks = std::collections::HashMap::from([("s9".to_string(), "s1".to_string()), ("s10".to_string(), "s9".to_string())]);
        let ephemeral = |id: &str| id == "s9" || id == "s10" || id == "s5";
        assert!(!granted_through_forks("s9", &forks, ephemeral));
        assert!(!granted_through_forks("s10", &forks, ephemeral));
        assert!(granted_through_forks("s5", &forks, ephemeral));
        let with_grant = |id: &str| ephemeral(id) || id == "s1";
        assert!(granted_through_forks("s10", &forks, with_grant));
        let looped = std::collections::HashMap::from([("a".to_string(), "b".to_string()), ("b".to_string(), "a".to_string())]);
        assert!(!granted_through_forks("a", &looped, |_| true));
    }

    #[test]
    fn domains_match_parents_and_subdomains() {
        assert!(domain_matches(".example.com", "example.com"));
        assert!(domain_matches("example.com", "app.example.com"));
        assert!(domain_matches("app.example.com", "example.com"));
        assert!(!domain_matches("other.com", "example.com"));
        assert!(!domain_matches("notexample.com", "example.com"));
    }

    #[test]
    fn selection_filters_by_domain_and_name() {
        let all = vec![cookie("sid", ".a.test"), cookie("theme", "a.test"), cookie("sid", "b.test")];
        assert_eq!(select(all.clone(), Some("a.test"), &[]).len(), 2);
        assert_eq!(select(all, Some("a.test"), &["sid".into()]).len(), 1);
    }

    #[test]
    fn cookie_json_hides_values_without_the_grant() {
        let json = cookie_json(&cookie("sid", "a.test"), false);
        assert!(json.get("value").is_none());
        assert_eq!(json["expires"], -1.0);
        assert_eq!(cookie_json(&cookie("sid", "a.test"), true)["value"], "v");
    }

    #[test]
    fn cookies_parse_from_playwright_entries() {
        let parsed =
            cookie_from(&json!({ "name": "sid", "value": "1", "url": "https://a.test/x", "sameSite": "lax", "expires": -1 })).unwrap();
        assert_eq!(parsed.domain, "a.test");
        assert_eq!(parsed.same_site.as_deref(), Some("Lax"));
        assert_eq!(parsed.expires, None);
        assert!(cookie_from(&json!({ "name": "sid" })).is_err());
    }
}
