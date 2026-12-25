use std::path::Path;

use orbweave_registry::docs;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Registry, Shape, Surfaces};
use serde_json::{Value, json};

use super::policy::access;
use super::safety::access_name;
use super::skills::{SKILL_NAME, VERSION};
use super::{agent_of, strings, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};
use crate::server::profiles::{CORE, PACK_NAMES, PACKS};

pub fn engine() -> &'static str {
    if cfg!(target_os = "macos") {
        "WKWebView"
    } else if cfg!(target_os = "windows") {
        "WebView2"
    } else {
        "WebKitGTK"
    }
}

pub fn capabilities() -> Command {
    let spec = CommandSpec {
        id: "capabilities",
        title: "Capabilities",
        summary: "Describe this browser: version, engine, command groups, MCP packs, endpoints and error codes",
        when_to_use: "Use once at the start of a session to learn what this orbweave build supports",
        group: "meta",
        cli: &["capabilities"],
        positionals: &["area"],
        params: vec![Field::optional(
            "area",
            "A command group such as leases, or one tool such as tab_claim, to list its tools",
            Shape::string(),
        )],
        output: Shape::object(vec![
            Field::required("name", "Product name", Shape::string()),
            Field::required("version", "Browser version", Shape::string()),
            Field::required("platform", "Operating system", Shape::string()),
            Field::required("arch", "CPU architecture", Shape::string()),
            Field::required("engine", "Web engine", Shape::string()),
            Field::required("commands", "Number of registry commands", Shape::integer()),
            Field::required("groups", "Command groups", Shape::array(Shape::string())),
            Field::required("core_tools", "Tools in the core MCP profile", Shape::array(Shape::string())),
            Field::required("packs", "Tool packs tools_enable can turn on", Shape::array(Shape::string())),
            Field::optional("http", "Loopback HTTP base URL", Shape::string()),
            Field::optional("mcp_url", "MCP Streamable HTTP URL", Shape::string()),
            Field::required("error_codes", "Every error code a command can return", Shape::array(Shape::string())),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Show capabilities", args: r#"{}"#, cli: "capabilities" }],
    };
    Command::new(spec, describe).with_text(|value| {
        format!(
            "{} {} on {} {} ({})\n{} commands; packs {}\nhttp {}",
            value["name"].as_str().unwrap_or_default(),
            value["version"].as_str().unwrap_or_default(),
            value["platform"].as_str().unwrap_or_default(),
            value["arch"].as_str().unwrap_or_default(),
            value["engine"].as_str().unwrap_or_default(),
            value["commands"],
            value["packs"].as_array().map(|p| p.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default(),
            value["http"].as_str().unwrap_or("off")
        )
    })
}

pub fn profile_of(tool: &str) -> &'static str {
    if CORE.contains(&tool) {
        return "core";
    }
    PACKS.iter().find(|(_, tools)| tools.contains(&tool)).map_or("full", |(name, _)| name)
}

pub fn area_tools(registry: &Registry, area: &str) -> Option<Vec<Value>> {
    let words: Vec<&str> = area.split_whitespace().collect();
    let specs: Vec<&CommandSpec> = match registry.get(area).or_else(|| registry.by_tool_name(area)).or_else(|| registry.by_cli_path(&words))
    {
        Some(spec) => vec![spec],
        None => {
            registry.group(area)?;
            registry.in_group(area).collect()
        }
    };
    Some(
        specs
            .into_iter()
            .map(|spec| {
                let tool = spec.tool_name();
                json!({
                    "tool": tool,
                    "cli": format!("{} {}", registry.program(), spec.cli.join(" ")),
                    "permission": spec.permission.as_str(),
                    "profile": profile_of(&tool),
                })
            })
            .collect(),
    )
}

fn describe(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let registry = &ctx.browser.catalogue.registry;
    let tools = match text(&args, "area") {
        Some(area) => match area_tools(registry, area) {
            Some(tools) => Some(tools),
            None => {
                return responder
                    .fail(CommandError::not_found(format!("no group or tool {area}")).with_hint("capabilities without an area"));
            }
        },
        None => None,
    };
    let http = ctx.browser.surfaces.server.as_ref().and_then(|server| server.http_url());
    responder.ok(super::compact(json!({
        "name": "orbweave",
        "version": VERSION,
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "engine": engine(),
        "commands": registry.len(),
        "groups": registry.groups().iter().map(|group| group.name).collect::<Vec<_>>(),
        "core_tools": CORE,
        "packs": PACK_NAMES,
        "mcp_url": http.as_ref().map(|url| format!("{url}/mcp")),
        "http": http,
        "error_codes": ErrorCode::ALL.iter().map(|code| code.as_str()).collect::<Vec<_>>(),
        "tools": tools,
    })));
}

fn check(name: &str, status: &str, detail: impl Into<String>) -> Value {
    json!({ "name": name, "status": status, "detail": detail.into() })
}

pub fn installed_skill_version(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().find(|line| line.trim_start().starts_with("version:"))?;
    Some(line.trim_start().trim_start_matches("version:").trim().trim_matches('"').to_owned())
}

fn token_check(browser: &Browser) -> Value {
    let path = browser.boot.run_dir.token_file();
    let Ok(meta) = std::fs::metadata(&path) else {
        return check("token", "fail", "run/token is missing");
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return check("token", "warn", "run/token is readable by other users");
        }
    }
    let _ = meta;
    check("token", "ok", "present, owner only")
}

pub fn doctor() -> Command {
    let spec = CommandSpec {
        id: "doctor",
        title: "Check health",
        summary: "Check the browser's engine, socket, HTTP listener, token, policy and installed skills",
        when_to_use: "Use when calls fail in a way the error hint does not explain, or after installing or upgrading",
        group: "meta",
        cli: &["doctor"],
        positionals: &[],
        params: vec![],
        output: Shape::object(vec![
            Field::required("ok", "No check failed", Shape::Bool),
            Field::required(
                "checks",
                "One row per check",
                Shape::array(Shape::object(vec![
                    Field::required("name", "What was checked", Shape::string()),
                    Field::required("status", "ok, warn or fail", Shape::string()),
                    Field::required("detail", "What was found", Shape::string()),
                ])),
            ),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Check health", args: r#"{}"#, cli: "doctor" }],
    };
    Command::new(spec, diagnose).with_text(|value| {
        value["checks"]
            .as_array()
            .map(|checks| {
                checks
                    .iter()
                    .map(|c| {
                        let status = c["status"].as_str().unwrap_or_default();
                        let detail = c["detail"].as_str().unwrap_or_default();
                        let shown = if status == "ok" { detail.to_owned() } else { format!("{status}: {detail}") };
                        format!("{:<10}  {shown}", c["name"].as_str().unwrap_or_default())
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    })
}

fn diagnose(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let browser = &*ctx.browser;
    let mut checks = vec![
        check("engine", "ok", format!("{} ({} {})", engine(), std::env::consts::OS, std::env::consts::ARCH)),
        check("socket", "ok", browser.boot.run_dir.ipc_endpoint()),
    ];
    match browser.surfaces.server.as_ref().and_then(|server| server.http_url()) {
        Some(url) => checks.push(check("http", "ok", url)),
        None => checks.push(check("http", "warn", "the HTTP listener is off")),
    }
    checks.push(token_check(browser));
    let audit = browser.surfaces.audit.dir().map(|dir| dir.display().to_string()).unwrap_or_default();
    checks.push(check("audit", "ok", audit));
    let space = browser.state.active().id.clone();
    let policy = &browser.settings.agents;
    let level = access(&browser.state, policy, Some(&space));
    let policy_status = if policy.enabled { "ok" } else { "warn" };
    checks.push(check(
        "policy",
        policy_status,
        format!("default access {}, confirm {}", access_name(level), policy.confirm_for(Some(&space)).as_str()),
    ));
    let connected = browser.agents.records().filter(|record| !record.stopped).count();
    let killed = if browser.agents.killed { ", kill switch on" } else { "" };
    checks.push(check("agents", if browser.agents.killed { "warn" } else { "ok" }, format!("{connected} known{killed}")));
    let home = orbweave_sys::paths::home_dir();
    for (name, dir) in [("skill", home.join(".agents").join("skills")), ("claude", home.join(".claude").join("skills"))] {
        let path = dir.join(SKILL_NAME).join("SKILL.md");
        let shown = format!("~/{}", path.strip_prefix(&home).unwrap_or(&path).display());
        match installed_skill_version(&path) {
            None if name == "skill" => checks.push(check(name, "warn", "not installed; run orbweave skills install")),
            None => {}
            Some(version) if version == VERSION => checks.push(check(name, "ok", format!("{shown} {version}"))),
            Some(version) => {
                checks.push(check(name, "warn", format!("{shown} is {version}, the browser is {VERSION}; run orbweave skills install")))
            }
        }
    }
    let ok = checks.iter().all(|check| check["status"] != "fail");
    responder.ok(json!({ "ok": ok, "checks": checks }));
}

pub fn help() -> Command {
    let spec = CommandSpec {
        id: "help",
        title: "Help",
        summary: "Explain a command, tool or group, or give the decision guide for choosing tools",
        when_to_use: "Use when unsure which tool fits a task or how to call one",
        group: "meta",
        cli: &["help"],
        positionals: &["topic"],
        params: vec![Field::optional("topic", "Command id, tool name or group; leave out for the decision guide", Shape::string())],
        output: Shape::object(vec![
            Field::required("topic", "What the text is about", Shape::string()),
            Field::required("text", "Markdown help", Shape::string()),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Explain opening tabs", args: r#"{"topic":"tab open"}"#, cli: "help tab open" }],
    };
    Command::new(spec, explain).with_text(|value| value["text"].as_str().unwrap_or_default().to_owned())
}

pub fn help_text(registry: &Registry, topic: Option<&str>) -> Option<(String, String)> {
    let Some(topic) = topic else {
        return Some(("guide".into(), docs::decision_guide(registry, "##")));
    };
    let words: Vec<&str> = topic.split_whitespace().collect();
    let spec = registry.get(topic).or_else(|| registry.by_tool_name(topic)).or_else(|| registry.by_cli_path(&words));
    if let Some(spec) = spec {
        let mut text = format!("# {} ({})\n\n{}\n\n", spec.title, spec.tool_name(), spec.description());
        text.push_str(&format!("Usage: {}\n", orbweave_registry::cli::help::usage(registry, spec)));
        for field in &spec.params {
            let required = if field.required { "required" } else { "optional" };
            text.push_str(&format!("- {} ({}, {required}): {}\n", field.name, field.shape.label(), field.description));
        }
        for example in spec.examples {
            text.push_str(&format!("Example: {} {}\n", registry.program(), example.cli));
        }
        return Some((spec.id.to_owned(), text));
    }
    let group = registry.group(topic)?;
    let mut text = format!("# {}\n\n{}\n\n", group.title, group.summary);
    for spec in registry.in_group(group.name) {
        text.push_str(&format!("- {}: {}\n", spec.tool_name(), spec.summary));
    }
    Some((group.name.to_owned(), text))
}

fn explain(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    match help_text(&ctx.browser.catalogue.registry, text(&args, "topic")) {
        Some((topic, text)) => responder.ok(json!({ "topic": topic, "text": text })),
        None => responder.fail(CommandError::not_found("no command, tool or group by that name").with_hint("help without a topic")),
    }
}

pub fn tools_enable() -> Command {
    let spec = CommandSpec {
        id: "tools.enable",
        title: "Enable tool packs",
        summary: "Turn on extra MCP tool packs for this connection, such as forms, network or multiagent",
        when_to_use: "Use when the core tools are not enough; the tool list updates and you are notified",
        group: "meta",
        cli: &["tools", "enable"],
        positionals: &[],
        params: vec![Field::required("packs", "Packs to enable; repeat the flag", Shape::array_len(Shape::one_of(PACK_NAMES), 1, None))],
        output: Shape::object(vec![
            Field::required("packs", "Packs now enabled for you", Shape::array(Shape::string())),
            Field::required("tools", "Tools those packs add", Shape::array(Shape::string())),
        ]),
        permission: Permission::Read,
        effects: Effects { read_only: false, idempotent: true, ..Effects::READ },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "Enable the forms pack", args: r#"{"packs":["forms"]}"#, cli: "tools enable --packs forms" }],
    };
    Command::new(spec, enable).with_text(|value| {
        format!(
            "enabled {}",
            value["tools"].as_array().map(|t| t.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default()
        )
    })
}

fn enable(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let packs = strings(&args, "packs");
    let tools: Vec<&str> =
        PACKS.iter().filter(|(name, _)| packs.iter().any(|pack| pack == name)).flat_map(|(_, tools)| tools.iter().copied()).collect();
    let enabled = match (agent_of(ctx.caller), ctx.browser.surfaces.server.as_ref()) {
        (Some(agent), Some(server)) => server.enable_packs(&agent, &packs),
        _ => packs.clone(),
    };
    responder.ok(json!({ "packs": enabled, "tools": tools }));
}

pub fn commands() -> Vec<Command> {
    vec![capabilities(), doctor(), help(), tools_enable()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Catalogue;

    #[test]
    fn help_answers_ids_tools_paths_and_groups() {
        let registry = Catalogue::load().registry;
        assert_eq!(help_text(&registry, Some("tab.claim")).unwrap().0, "tab.claim");
        assert_eq!(help_text(&registry, Some("tab_claim")).unwrap().0, "tab.claim");
        assert_eq!(help_text(&registry, Some("tab claim")).unwrap().0, "tab.claim");
        assert_eq!(help_text(&registry, Some("leases")).unwrap().0, "leases");
        assert!(help_text(&registry, None).unwrap().1.contains("approval_wait"));
        assert!(help_text(&registry, Some("nope")).is_none());
    }

    #[test]
    fn capability_areas_list_tools_with_their_profile() {
        let registry = Catalogue::load().registry;
        let leases = area_tools(&registry, "leases").unwrap();
        assert!(leases.iter().any(|tool| tool["tool"] == "tab_claim" && tool["profile"] == "multiagent" && tool["permission"] == "manage"));
        let one = area_tools(&registry, "ask_human").unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0]["profile"], "core");
        assert_eq!(one[0]["cli"], "orbweave ask human");
        assert!(area_tools(&registry, "nothing-here").is_none());
        assert_eq!(profile_of("doctor"), "full");
    }

    #[test]
    fn installed_skill_versions_come_from_front_matter() {
        let dir = std::env::temp_dir().join(format!("ow-doctor-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        std::fs::write(&path, "---\nname: orbweave\nmetadata:\n  version: \"0.0.1\"\n---\n").unwrap();
        assert_eq!(installed_skill_version(&path).as_deref(), Some("0.0.1"));
        assert_eq!(installed_skill_version(&dir.join("missing.md")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
