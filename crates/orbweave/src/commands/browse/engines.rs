use orbweave_core::Settings;
use orbweave_core::settings_browse::{Boost, SearchEngine};
use orbweave_platform::{App, UserScript, World};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{flag, spec, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub fn commands() -> Vec<Command> {
    vec![engines_list(), engine_add(), engine_set(), engine_remove(), boosts_list(), boost_add(), boost_on(), boost_off()]
}

pub fn valid_keyword(keyword: &str) -> bool {
    !keyword.is_empty() && keyword.len() <= 24 && keyword.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn valid_template(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && url.contains("%s")
}

pub fn search_url(template: &str, query: &str) -> String {
    let mut encoded = String::new();
    for byte in query.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => encoded.push(byte as char),
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    template.replace("%s", &encoded)
}

fn engine_json(engine: &SearchEngine, default: &str) -> Value {
    json!({
        "keyword": engine.keyword,
        "name": engine.name,
        "url": engine.url,
        "suggestUrl": engine.suggest_url,
        "space": engine.space,
        "default": engine.keyword == default,
    })
}

fn engine_shape() -> Shape {
    Shape::object(vec![
        Field::required("keyword", "Keyword typed before a query", Shape::string()),
        Field::required("name", "Engine name", Shape::string()),
        Field::required("url", "Search URL with %s for the query", Shape::string()),
        Field::optional("suggestUrl", "Suggestion URL, when remote suggestions are on", Shape::string()),
        Field::optional("space", "The only Space it applies to", Shape::string()),
        Field::required("default", "It is the default engine", Shape::Bool),
    ])
}

fn engine_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    let star = if value.get("default").and_then(Value::as_bool) == Some(true) { " (default)" } else { "" };
    format!("{} {}{} {}", field("keyword"), field("name"), star, field("url"))
}

fn engines_list() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("space", "Only engines that apply in this Space", Shape::string())],
        output: Shape::object(vec![Field::required("engines", "Search engines", Shape::array(engine_shape()))]),
        examples: &[ex!("List search engines", "{}", "engines list")],
        ..spec(
            "engines.list",
            &["engines", "list"],
            "engines",
            "List search engines",
            "List the search engines and their keywords",
            "Use to see which keyword searches which site",
            Permission::Read,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let settings = &ctx.browser.settings;
        let default = settings.default_engine().keyword.clone();
        let engines: Vec<Value> = match text(&args, "space") {
            Some(space) => settings.engines_for_space(space).map(|engine| engine_json(engine, &default)).collect(),
            None => settings.search_engines.iter().map(|engine| engine_json(engine, &default)).collect(),
        };
        responder.ok(json!({ "engines": engines }));
    })
    .with_text(|value| {
        value
            .get("engines")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(engine_text).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    })
}

fn engine_add() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["keyword", "name", "url"],
        params: vec![
            Field::required("keyword", "Short unique keyword such as cr", Shape::text(1, 24)),
            Field::required("name", "Engine name", Shape::text(1, 80)),
            Field::required("url", "Search URL with %s where the query goes", Shape::string()),
            Field::optional("space", "Limit the engine to this Space", Shape::string()),
            Field::optional("suggestUrl", "Suggestion URL with %s, turns on remote suggestions", Shape::string()),
        ],
        output: engine_shape(),
        examples: &[
            ex!(
                "Add an engine",
                r#"{"keyword":"cr","name":"crates.io","url":"https://crates.io/search?q=%s"}"#,
                "engine add cr crates.io https://crates.io/search?q=%s"
            ),
            ex!(
                "Add an engine for one Space",
                r#"{"keyword":"docs","name":"Acme docs","url":"https://docs.example.com/search?q=%s","space":"work"}"#,
                "engine add docs \"Acme docs\" https://docs.example.com/search?q=%s --space work"
            ),
        ],
        ..spec(
            "engine.add",
            &["engine", "add"],
            "engines",
            "Add search engine",
            "Add a search engine reachable by a keyword in the command bar",
            "Use when the user wants to search a site directly from the command bar",
            Permission::Admin,
        )
    };
    Command::new(spec, run_engine_add).with_text(engine_text)
}

fn checked_space(ctx: &Ctx<'_>, args: &Value) -> Result<Option<String>, CommandError> {
    match text(args, "space") {
        None => Ok(None),
        Some(name) => ctx.browser.resolve_space(Some(name)).map(Some),
    }
}

fn run_engine_add(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let keyword = text(&args, "keyword").unwrap_or_default().to_owned();
    let url = text(&args, "url").unwrap_or_default().to_owned();
    if !valid_keyword(&keyword) {
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, format!("{keyword:?} is not a usable keyword"))
                .with_hint("use letters, digits, - or _"),
        );
    }
    if ctx.browser.settings.engine(&keyword).is_some() {
        return responder
            .fail(CommandError::new(ErrorCode::Ambiguous, format!("the keyword {keyword} is taken")).with_hint("engines_list"));
    }
    if !valid_template(&url) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "the URL must start with http(s):// and contain %s"));
    }
    let suggest_url = text(&args, "suggestUrl").map(str::to_owned);
    if suggest_url.as_deref().is_some_and(|suggest| !valid_template(suggest)) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "the suggestion URL must start with http(s):// and contain %s"));
    }
    let space = match checked_space(ctx, &args) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let engine = SearchEngine { keyword, name: text(&args, "name").unwrap_or_default().to_owned(), url, suggest_url, space };
    let value = engine_json(&engine, &ctx.browser.settings.general.default_search);
    ctx.browser.settings.search_engines.push(engine);
    ctx.browser.changed();
    responder.ok(value);
}

fn engine_set() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["keyword"],
        params: vec![
            Field::required("keyword", "Keyword of the engine to change", Shape::string()),
            Field::optional("newKeyword", "New keyword", Shape::text(1, 24)),
            Field::optional("name", "New name", Shape::text(1, 80)),
            Field::optional("url", "New search URL with %s", Shape::string()),
            Field::optional("suggestUrl", "Suggestion URL with %s; an empty value turns suggestions off", Shape::string()),
            Field::optional("space", "Limit the engine to this Space; an empty value lifts the limit", Shape::string()),
            Field::optional("default", "Make it the default engine", Shape::Bool),
        ],
        output: engine_shape(),
        examples: &[
            ex!("Change a keyword", r#"{"keyword":"cr","newKeyword":"crate"}"#, "engine set cr --new-keyword crate"),
            ex!("Make an engine the default", r#"{"keyword":"k","default":true}"#, "engine set k --default"),
        ],
        ..spec(
            "engine.set",
            &["engine", "set"],
            "engines",
            "Change search engine",
            "Change an engine's keyword, name, URL, suggestions, Space, or make it the default",
            "Use to fix or rename an engine, or to choose the default engine",
            Permission::Admin,
        )
    };
    Command::new(spec, run_engine_set).with_text(engine_text)
}

fn run_engine_set(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let keyword = text(&args, "keyword").unwrap_or_default().to_owned();
    let Some(index) = ctx.browser.settings.search_engines.iter().position(|engine| engine.keyword == keyword) else {
        return responder.fail(CommandError::not_found(format!("no engine with keyword {keyword}")).with_hint("engines_list"));
    };
    if let Some(next) = text(&args, "newKeyword") {
        if !valid_keyword(next) {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{next:?} is not a usable keyword")));
        }
        if next != keyword && ctx.browser.settings.engine(next).is_some() {
            return responder
                .fail(CommandError::new(ErrorCode::Ambiguous, format!("the keyword {next} is taken")).with_hint("engines_list"));
        }
    }
    for key in ["url", "suggestUrl"] {
        if let Some(url) = text(&args, key)
            && !valid_template(url)
        {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{key} must start with http(s):// and contain %s")));
        }
    }
    let space = match args.get("space").and_then(Value::as_str) {
        Some("") => Some(None),
        Some(name) => match ctx.browser.resolve_space(Some(name)) {
            Ok(space) => Some(Some(space)),
            Err(error) => return responder.fail(error),
        },
        None => None,
    };
    let settings: &mut Settings = &mut ctx.browser.settings;
    let engine = &mut settings.search_engines[index];
    if let Some(next) = text(&args, "newKeyword") {
        if settings.general.default_search == engine.keyword {
            settings.general.default_search = next.to_owned();
        }
        engine.keyword = next.to_owned();
    }
    if let Some(name) = text(&args, "name") {
        engine.name = name.to_owned();
    }
    if let Some(url) = text(&args, "url") {
        engine.url = url.to_owned();
    }
    match args.get("suggestUrl").and_then(Value::as_str) {
        Some("") => engine.suggest_url = None,
        Some(url) => engine.suggest_url = Some(url.to_owned()),
        None => {}
    }
    if let Some(space) = space {
        engine.space = space;
    }
    if flag(&args, "default") == Some(true) {
        settings.general.default_search = engine.keyword.clone();
    }
    let value = engine_json(engine, &settings.general.default_search);
    ctx.browser.changed();
    responder.ok(value);
}

fn engine_remove() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["keyword"],
        params: vec![Field::required("keyword", "Keyword of the engine to remove", Shape::string())],
        output: engine_shape(),
        examples: &[ex!("Remove an engine", r#"{"keyword":"pp"}"#, "engine remove pp")],
        ..spec(
            "engine.remove",
            &["engine", "remove"],
            "engines",
            "Remove search engine",
            "Remove a search engine and its keyword",
            "Use when the user no longer wants an engine",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let keyword = text(&args, "keyword").unwrap_or_default().to_owned();
        let settings = &mut ctx.browser.settings;
        let Some(index) = settings.search_engines.iter().position(|engine| engine.keyword == keyword) else {
            return responder.fail(CommandError::not_found(format!("no engine with keyword {keyword}")).with_hint("engines_list"));
        };
        if settings.search_engines.len() == 1 {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, "the last search engine cannot be removed"));
        }
        let removed = settings.search_engines.remove(index);
        if settings.general.default_search == removed.keyword {
            settings.general.default_search = settings.search_engines[0].keyword.clone();
        }
        let value = engine_json(&removed, "");
        ctx.browser.changed();
        responder.ok(value);
    })
    .with_text(engine_text)
}

fn boost_json(boost: &Boost) -> Value {
    json!({ "boost": boost.id, "name": boost.name, "domain": boost.domain, "enabled": boost.enabled, "css": boost.css, "js": boost.js })
}

fn boost_shape() -> Shape {
    Shape::object(vec![
        Field::required("boost", "Boost id", Shape::string()),
        Field::required("name", "Boost name", Shape::string()),
        Field::required("domain", "Site it applies to, subdomains included", Shape::string()),
        Field::required("enabled", "The Boost is on", Shape::Bool),
        Field::required("css", "CSS injected at document start", Shape::string()),
        Field::required("js", "JavaScript run in the page", Shape::string()),
    ])
}

fn boost_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    let state = if value.get("enabled").and_then(Value::as_bool) == Some(true) { "on" } else { "off" };
    format!("{} {:?} {} {state}", field("boost"), field("name"), field("domain"))
}

fn boosts_list() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: Shape::object(vec![Field::required("boosts", "Boosts", Shape::array(boost_shape()))]),
        examples: &[ex!("List Boosts", "{}", "boosts list")],
        ..spec(
            "boosts.list",
            &["boosts", "list"],
            "engines",
            "List Boosts",
            "List the per-site CSS and JavaScript tweaks",
            "Use to see which sites are changed by a Boost",
            Permission::Read,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let boosts: Vec<Value> = ctx.browser.settings.boosts.iter().map(boost_json).collect();
        responder.ok(json!({ "boosts": boosts }));
    })
    .with_text(|value| {
        value
            .get("boosts")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(boost_text).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    })
}

pub fn source_or_file(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let looks_like_path = !trimmed.contains('\n') && !trimmed.contains('{') && (trimmed.ends_with(".css") || trimmed.ends_with(".js"));
    if looks_like_path {
        let path = super::navigation::expand_home(trimmed);
        return std::fs::read_to_string(&path).map_err(|error| format!("cannot read {}: {error}", path.display()));
    }
    Ok(raw.to_owned())
}

pub fn domain_of(raw: &str) -> String {
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    rest.split(['/', '?', '#', ':']).next().unwrap_or_default().trim_start_matches("www.").to_ascii_lowercase()
}

fn boost_add() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["name"],
        params: vec![
            Field::required("name", "Boost name", Shape::text(1, 80)),
            Field::required("domain", "Site to change, such as news.example.com", Shape::string()),
            Field::optional("css", "CSS text, or the path of a .css file", Shape::string()),
            Field::optional("js", "JavaScript text, or the path of a .js file", Shape::string()),
        ],
        output: boost_shape(),
        examples: &[ex!(
            "Hide a sidebar on a news site",
            r#"{"name":"Quiet news","domain":"news.example.com","css":"aside { display: none }"}"#,
            "boost add \"Quiet news\" --domain news.example.com --css \"aside { display: none }\""
        )],
        ..spec(
            "boost.add",
            &["boost", "add"],
            "engines",
            "Add Boost",
            "Add CSS or JavaScript that runs on every visit to a site",
            "Use to hide clutter or tweak a site the user visits often",
            Permission::Admin,
        )
    };
    Command::new(spec, run_boost_add).with_text(boost_text)
}

fn run_boost_add(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let name = text(&args, "name").unwrap_or_default().to_owned();
    let domain = domain_of(text(&args, "domain").unwrap_or_default());
    if domain.is_empty() {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "a Boost needs a domain"));
    }
    if ctx.browser.settings.boosts.iter().any(|boost| boost.name.eq_ignore_ascii_case(&name)) {
        return responder.fail(CommandError::new(ErrorCode::Ambiguous, format!("a Boost named {name:?} exists")).with_hint("boosts_list"));
    }
    let read = |key: &str| text(&args, key).map(source_or_file).transpose().map(Option::unwrap_or_default);
    let (css, js) = match (read("css"), read("js")) {
        (Ok(css), Ok(js)) => (css, js),
        (Err(error), _) | (_, Err(error)) => return responder.fail(CommandError::new(ErrorCode::NotFound, error)),
    };
    if css.trim().is_empty() && js.trim().is_empty() {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "a Boost needs CSS or JavaScript"));
    }
    let id = (1..).map(|n| format!("x{n}")).find(|id| !ctx.browser.settings.boosts.iter().any(|boost| &boost.id == id)).unwrap_or_default();
    let boost = Boost { id, name, domain, css, js, enabled: true };
    let value = boost_json(&boost);
    apply_live(ctx.browser, ctx.app, &boost);
    ctx.browser.settings.boosts.push(boost);
    refresh_scripts(ctx.browser, ctx.app);
    ctx.browser.changed();
    responder.ok(value);
}

fn toggle_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    examples: &'static [orbweave_registry::Example],
) -> orbweave_registry::CommandSpec {
    orbweave_registry::CommandSpec {
        positionals: &["boost"],
        params: vec![Field::required("boost", "Boost id or name", Shape::string())],
        output: boost_shape(),
        examples,
        ..spec(id, cli, "engines", title, summary, "Use to switch a Boost without deleting it", Permission::Admin)
    }
}

fn boost_on() -> Command {
    Command::new(
        toggle_spec(
            "boost.on",
            &["boost", "on"],
            "Turn Boost on",
            "Turn a Boost back on",
            &[ex!("Turn a Boost on", r#"{"boost":"Quiet news"}"#, "boost on \"Quiet news\"")],
        ),
        |ctx, args, responder| switch(ctx, &args, responder, true),
    )
    .with_text(boost_text)
}

fn boost_off() -> Command {
    Command::new(
        toggle_spec(
            "boost.off",
            &["boost", "off"],
            "Turn Boost off",
            "Stop applying a Boost",
            &[ex!("Turn a Boost off", r#"{"boost":"Quiet news"}"#, "boost off \"Quiet news\"")],
        ),
        |ctx, args, responder| switch(ctx, &args, responder, false),
    )
    .with_text(boost_text)
}

fn switch(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, enabled: bool) {
    let key = text(args, "boost").unwrap_or_default().to_owned();
    let Some(boost) = ctx.browser.settings.boosts.iter_mut().find(|boost| boost.id == key || boost.name.eq_ignore_ascii_case(&key)) else {
        return responder.fail(CommandError::not_found(format!("no Boost {key:?}")).with_hint("boosts_list"));
    };
    boost.enabled = enabled;
    let boost = boost.clone();
    if enabled {
        apply_live(ctx.browser, ctx.app, &boost);
    } else {
        remove_live(ctx.browser, ctx.app, &boost);
    }
    refresh_scripts(ctx.browser, ctx.app);
    ctx.browser.changed();
    responder.ok(boost_json(&boost));
}

fn literal(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

pub fn host_guard(domain: &str) -> String {
    format!(
        "const __host = location.hostname.replace(/^www\\./, '').toLowerCase(); const __domain = {}; if (__host === __domain || __host.endsWith('.' + __domain))",
        literal(domain)
    )
}

pub fn css_script(boost: &Boost) -> String {
    format!(
        "(() => {{ {} {{ const id = {}; const add = () => {{ const root = document.head || document.documentElement; if (!root) return false; if (!document.getElementById(id)) {{ const style = document.createElement('style'); style.id = id; style.textContent = {}; root.appendChild(style); }} return true; }}; if (!add()) new MutationObserver((_, watcher) => {{ if (add()) watcher.disconnect(); }}).observe(document, {{ childList: true }}); }} }})();",
        host_guard(&boost.domain),
        literal(&format!("orbweave-boost-{}", boost.id)),
        literal(&boost.css)
    )
}

pub fn js_script(boost: &Boost) -> String {
    format!("(() => {{ {} {{ try {{ {} }} catch (error) {{ console.error(error); }} }} }})();", host_guard(&boost.domain), boost.js)
}

pub fn boost_scripts(settings: &Settings) -> Vec<UserScript> {
    let mut scripts = Vec::new();
    for boost in settings.boosts.iter().filter(|boost| boost.enabled) {
        if !boost.css.trim().is_empty() {
            scripts.push(UserScript { source: css_script(boost), world: World::Page, all_frames: false });
        }
        if !boost.js.trim().is_empty() {
            scripts.push(UserScript { source: js_script(boost), world: World::Page, all_frames: false });
        }
    }
    scripts
}

fn matching_webviews(browser: &Browser, boost: &Boost) -> Vec<orbweave_platform::WebViewId> {
    browser
        .state
        .all_tabs()
        .iter()
        .filter(|(_, tab)| {
            let host = super::zoom::site_key(&tab.url).unwrap_or_default();
            host == boost.domain || host.ends_with(&format!(".{}", boost.domain))
        })
        .filter_map(|(_, tab)| browser.tabs.webview(&tab.id))
        .collect()
}

fn apply_live(browser: &Browser, app: &mut App, boost: &Boost) {
    for webview in matching_webviews(browser, boost) {
        if !boost.css.trim().is_empty() {
            app.eval(webview, World::Page, &css_script(boost), Box::new(|_, _| {}));
        }
    }
}

fn refresh_scripts(browser: &mut Browser, app: &mut App) {
    let live: Vec<String> =
        browser.state.all_tabs().iter().map(|(_, tab)| tab.id.clone()).filter(|tab| browser.tabs.webview(tab).is_some()).collect();
    for tab in live {
        crate::commands::env::push_config(browser, app, &tab);
    }
}

pub fn boosts_replaced(browser: &mut Browser, app: &mut App, old: &[Boost]) {
    let new = browser.settings.boosts.clone();
    for boost in old.iter().filter(|boost| boost.enabled && !new.contains(boost)) {
        remove_live(browser, app, boost);
    }
    for boost in new.iter().filter(|boost| boost.enabled && !old.contains(boost)) {
        apply_live(browser, app, boost);
    }
    refresh_scripts(browser, app);
}

fn remove_live(browser: &Browser, app: &mut App, boost: &Boost) {
    let js = format!(
        "const node = document.getElementById({}); if (node) node.remove(); return true;",
        literal(&format!("orbweave-boost-{}", boost.id))
    );
    for webview in matching_webviews(browser, boost) {
        app.eval(webview, World::Page, &js, Box::new(|_, _| {}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_and_templates_are_checked() {
        assert!(valid_keyword("cr"));
        assert!(!valid_keyword("two words"));
        assert!(!valid_keyword(""));
        assert!(valid_template("https://crates.io/search?q=%s"));
        assert!(!valid_template("https://crates.io/search"));
        assert!(!valid_template("javascript:%s"));
    }

    #[test]
    fn queries_are_url_encoded() {
        assert_eq!(search_url("https://x.test/?q=%s", "rust & wasm"), "https://x.test/?q=rust+%26+wasm");
    }

    #[test]
    fn domains_are_normalised() {
        assert_eq!(domain_of("https://www.News.example.com/path"), "news.example.com");
        assert_eq!(domain_of("example.com"), "example.com");
    }

    #[test]
    fn boost_scripts_guard_on_the_host() {
        let boost =
            Boost { id: "x1".into(), name: "n".into(), domain: "example.com".into(), css: "a{}".into(), js: String::new(), enabled: true };
        let script = css_script(&boost);
        assert!(script.contains("\"example.com\""));
        assert!(script.contains("orbweave-boost-x1"));
        let mut settings = Settings::default();
        settings.boosts.push(boost);
        assert_eq!(boost_scripts(&settings).len(), 1);
    }

    #[test]
    fn inline_css_is_not_mistaken_for_a_path() {
        assert_eq!(source_or_file("aside { display: none }").unwrap(), "aside { display: none }");
        assert!(source_or_file("missing-file.css").is_err());
    }
}
