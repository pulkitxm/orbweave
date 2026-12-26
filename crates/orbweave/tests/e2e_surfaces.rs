mod support;
mod surfaces;

use std::time::Duration;

use orbweave::catalogue::{Catalogue, Slice};
use orbweave_net::client::{ClientRequest, HttpClient};
use serde_json::{Value, json};
use surfaces::{Instance, Pages, conforms, free_port, modern_meta, names, send, temp_file};

fn tab_of(value: &Value) -> String {
    value["tab"].as_str().unwrap_or_else(|| panic!("no tab in {value}")).to_owned()
}

fn agent<'a>(listed: &'a Value, id: &str) -> Option<&'a Value> {
    listed["agents"].as_array()?.iter().find(|entry| entry["id"] == id)
}

#[test]
fn the_surfaces_slice_is_part_of_the_catalogue() {
    let catalogue = Catalogue::load();
    assert!(catalogue.owners.values().all(|slice| Slice::ALL.contains(slice)));
    let ours: Vec<&str> = catalogue.owners.iter().filter(|(_, slice)| **slice == Slice::Surfaces).map(|(id, _)| *id).collect();
    assert_eq!(ours.len(), 30, "{ours:?}");
}

#[test]
fn the_cli_round_trips_discovery_status_events_and_audit() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let caps = browser.agent_json("alpha", &["capabilities"]);
    conforms("capabilities", &caps);
    assert_eq!(caps["name"], "orbweave");
    assert!(caps["mcp_url"].as_str().is_some_and(|url| url.starts_with("http://127.0.0.1:") && url.ends_with("/mcp")), "{caps}");
    let url = pages.url("/page/one");
    let opened = browser.agent_json("alpha", &["open", &url]);
    let tab = tab_of(&opened);
    let status = browser.agent("alpha", &["status", "set", "Reading page one", "--progress", "0.5"]);
    assert!(status.ok(), "{}", status.stderr);
    assert_eq!(status.stdout.trim(), "alpha: Reading page one");
    let listed = browser.agent_json("alpha", &["agents", "list"]);
    conforms("agents.list", &listed);
    let alpha = agent(&listed, "alpha").unwrap_or_else(|| panic!("alpha missing: {listed}"));
    assert_eq!(alpha["tabs"], json!([tab]));
    assert_eq!(alpha["status"], "Reading page one");
    let text = browser.agent("alpha", &["agents", "list"]);
    assert!(text.stdout.contains(&format!("alpha active tabs [{tab}] \"Reading page one\"")), "{}", text.stdout);
    let created = browser.eventually("a tab_created event", || {
        let read = browser.agent_json("alpha", &["events", "read", "--types", "tab_created"]);
        read["events"].as_array().is_some_and(|events| events.iter().any(|event| event["data"]["tab"] == tab.as_str())).then_some(read)
    });
    conforms("events.read", &created);
    let loads = browser.agent_json("alpha", &["events", "read", "--types", "load", "--tabs", &tab]);
    assert!(loads["events"].as_array().is_some_and(|events| !events.is_empty()), "{loads}");
    let waited = browser.agent_json("alpha", &["events", "wait", "--types", "tab_closed", "--timeout", "300"]);
    conforms("events.wait", &waited);
    assert_eq!(waited["timed_out"], true);
    let help = browser.agent("alpha", &["help", "tab", "claim"]);
    assert!(help.ok() && help.stdout.contains("tab claim"), "{}", help.stdout);
    let permissions = browser.agent_json("alpha", &["permissions", "get"]);
    conforms("permissions.get", &permissions);
    assert_eq!((permissions["access"].as_str(), permissions["confirm"].as_str()), (Some("full"), Some("sensitive")));
    assert!(!permissions["allowed"].as_array().unwrap().contains(&json!("Admin")));
    let doctor = browser.agent_json("alpha", &["doctor"]);
    conforms("doctor", &doctor);
    assert_eq!(doctor["ok"], true, "{doctor}");
    let audit = browser.agent_json("alpha", &["audit", "read", "--limit", "100"]);
    conforms("audit.read", &audit);
    let tools: Vec<&str> = audit["entries"].as_array().unwrap().iter().filter_map(|entry| entry["tool"].as_str()).collect();
    assert!(tools.contains(&"tab_open") && tools.contains(&"status_set"), "{tools:?}");
    assert!(audit["entries"].as_array().unwrap().iter().all(|entry| entry["agent"] == "alpha"));
    let snooping = browser.agent("beta", &["audit", "read", "--agent", "alpha"]);
    assert_eq!(snooping.status, Some(4), "{}", snooping.stderr);
    let notified = browser.agent_json("alpha", &["notify", "Finished page one"]);
    conforms("notify", &notified);
    let files = std::fs::read_dir(browser.data_dir().join("audit")).expect("audit dir").count();
    assert_eq!(files, 1);
}

#[test]
fn admin_commands_are_never_granted_to_agents() {
    let browser = Instance::launch();
    for args in [
        vec!["agents", "stop", "--all"],
        vec!["agents", "pause"],
        vec!["agents", "token", "rotate"],
        vec!["approval", "respond", "a1", "--decision", "allow_once"],
        vec!["ask", "respond", "q1", "yes"],
        vec!["audit", "show"],
        vec!["skills", "install", "--dry-run"],
    ] {
        let denied = browser.agent("alpha", &args);
        assert_eq!(denied.status, Some(4), "{args:?}: {}", denied.stderr);
        assert_eq!(denied.stderr.trim().lines().count(), 1, "{}", denied.stderr);
        assert!(denied.stderr.starts_with("denied_by_policy: ") && denied.stderr.contains("; try "), "{}", denied.stderr);
    }
}

#[test]
fn mcp_over_stdio_works_in_both_protocol_eras() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let mut legacy = browser.mcp(&[]);
    let init = legacy.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "E2E Client", "version": "1" } }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "orbweave");
    assert!(init["result"]["instructions"].as_str().is_some_and(|text| text.contains("approval_wait")), "{init}");
    legacy.notify("notifications/initialized");
    let listed = legacy.request(2, "tools/list", json!({}));
    let core = names(&listed["result"]["tools"]);
    let registry = Catalogue::load().registry;
    let expected: Vec<&str> =
        orbweave::server::profiles::CORE.iter().copied().filter(|tool| registry.by_tool_name(tool).is_some()).collect();
    assert_eq!(core.len(), expected.len(), "{core:?}");
    for wanted in ["ask_human", "handoff", "events_wait", "tools_enable"] {
        assert!(core.contains(&wanted.to_owned()), "{wanted} missing from {core:?}");
    }
    assert!(!core.contains(&"tab_claim".to_owned()));
    let url = pages.url("/page/mcp");
    let opened = legacy.request(3, "tools/call", json!({ "name": "tab_open", "arguments": { "url": url } }));
    assert_eq!(opened["result"]["isError"], false, "{opened}");
    let tab = tab_of(&opened["result"]["structuredContent"]);
    let enabled = legacy.request(4, "tools/call", json!({ "name": "tools_enable", "arguments": { "packs": ["multiagent"] } }));
    assert_eq!(enabled["result"]["structuredContent"]["packs"], json!(["multiagent"]), "{enabled}");
    legacy.wait_notification("notifications/tools/list_changed");
    let more = names(&legacy.request(5, "tools/list", json!({}))["result"]["tools"]);
    assert!(more.contains(&"tab_claim".to_owned()) && more.contains(&"agents_list".to_owned()), "{more:?}");
    let agents = legacy.request(6, "tools/call", json!({ "name": "agents_list", "arguments": {} }));
    let listed = &agents["result"]["structuredContent"];
    conforms("agents.list", listed);
    let me = listed["agents"].as_array().unwrap().iter().find(|entry| entry["id"].as_str().is_some_and(|id| id.starts_with("e2e-client#")));
    assert_eq!(me.map(|entry| entry["tabs"].clone()), Some(json!([tab])), "{listed}");
    let skill = legacy.request(7, "resources/read", json!({ "uri": "orbweave://skill" }));
    assert!(skill["result"]["contents"][0]["text"].as_str().is_some_and(|text| text.starts_with("---\nname: orbweave\n")), "{skill}");
    let hidden = legacy.request(8, "tools/call", json!({ "name": "agents_stop", "arguments": { "all": true } }));
    assert!(hidden.get("error").is_some() || hidden["result"]["isError"] == true, "{hidden}");
    drop(legacy);

    let mut modern = browser.mcp(&["--profile", "full"]);
    let listed = modern.request(1, "tools/list", json!({ "_meta": modern_meta("modern-e2e") }));
    let full = names(&listed["result"]["tools"]);
    assert!(full.contains(&"tab_claim".to_owned()) && full.contains(&"capabilities".to_owned()), "{full:?}");
    assert!(
        !full.iter().any(|name| ["agents_stop", "approval_respond", "skills_install", "handoff_done"].contains(&name.as_str())),
        "{full:?}"
    );
    let caps = modern.request(2, "tools/call", json!({ "name": "capabilities", "arguments": {}, "_meta": modern_meta("modern-e2e") }));
    assert_eq!(caps["result"]["structuredContent"]["name"], "orbweave", "{caps}");
    let tabs = modern.request(3, "resources/read", json!({ "uri": "orbweave://tabs", "_meta": modern_meta("modern-e2e") }));
    assert!(tabs["result"]["contents"][0]["text"].as_str().is_some(), "{tabs}");
}

#[test]
fn the_http_api_and_mcp_over_http_check_tokens_and_speak_both_eras() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let addr = browser.http();
    let token = browser.token();
    assert_eq!(send(addr, &ClientRequest::get("/healthz")).status, 200);
    assert_eq!(send(addr, &ClientRequest::get("/readyz")).json().unwrap()["ready"], true);
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/commands")).status, 401);
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/commands").bearer("wrong")).status, 401);
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/commands").bearer(&token).header("Origin", "https://evil.test")).status, 403);
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/commands").bearer(&token).header("Host", "evil.test")).status, 421);
    let listed = send(addr, &ClientRequest::get("/api/v1/commands").bearer(&token)).json().unwrap();
    let ids: Vec<&str> = listed["commands"].as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
    assert!(ids.contains(&"tab.open") && !ids.contains(&"agents.stop"), "{ids:?}");

    let stream = HttpClient::connect_timeout(addr, Duration::from_secs(5)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(30))).expect("timeout");
    let events = stream.stream(&ClientRequest::get("/api/v1/events?types=tab_created").bearer(&token)).expect("event stream");
    assert_eq!(events.status, 200);
    let mut events = events.events();

    let url = pages.url("/page/http");
    let opened = send(
        addr,
        &ClientRequest::post("/api/v1/commands/tab_open").bearer(&token).header("X-Orbweave-Agent", "rest").json(&json!({ "url": url })),
    );
    assert_eq!(opened.status, 200, "{}", opened.text());
    let tab = tab_of(&opened.json().unwrap());
    let event = loop {
        let event = events.next_event().expect("read event").expect("an event");
        if event.event.as_deref() == Some("tab_created") {
            break event;
        }
    };
    let data: Value = serde_json::from_str(&event.data).unwrap();
    assert_eq!(data["data"]["tab"], tab.as_str());
    assert!(event.id.as_deref().is_some_and(|id| id.starts_with('c')));
    drop(events);

    let denied = send(addr, &ClientRequest::post("/api/v1/commands/agents_stop").bearer(&token).json(&json!({ "all": true })));
    assert_eq!(denied.status, 403);
    assert_eq!(denied.json().unwrap()["error"]["code"], "denied_by_policy");
    assert_eq!(send(addr, &ClientRequest::post("/api/v1/commands/nope").bearer(&token).json(&json!({}))).status, 404);
    assert_eq!(send(addr, &ClientRequest::post("/api/v1/commands/tab_open").bearer(&token).json(&json!({}))).status, 400);

    let init = send(
        addr,
        &ClientRequest::post("/mcp").bearer(&token).header("Accept", "application/json, text/event-stream").json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "http-e2e", "version": "1" } }
        })),
    );
    assert_eq!(init.status, 200, "{}", init.text());
    assert_eq!(init.json().unwrap()["result"]["serverInfo"]["name"], "orbweave");
    let legacy = send(
        addr,
        &ClientRequest::post("/mcp")
            .bearer(&token)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18")
            .header("X-Orbweave-Agent", "rest")
            .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "tabs_list", "arguments": { "scope": "mine" } } })),
    );
    let legacy = legacy.json().unwrap();
    let mine = legacy["result"]["structuredContent"]["tabs"].as_array().expect("tabs");
    assert!(mine.iter().any(|entry| entry["tab"] == tab.as_str()), "{legacy}");
    let modern = send(
        addr,
        &ClientRequest::post("/mcp?profile=full")
            .bearer(&token)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", "tools/call")
            .header("Mcp-Name", "capabilities")
            .json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "capabilities", "arguments": {}, "_meta": modern_meta("http-modern") } })),
    );
    let modern = modern.json().unwrap();
    assert_eq!(modern["result"]["structuredContent"]["name"], "orbweave", "{modern}");
    assert_eq!(send(addr, &ClientRequest::post("/mcp").json(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }))).status, 401);

    let rotated = browser.human(&["agents", "token", "rotate"]);
    assert!(rotated.ok(), "{} {}", rotated.stdout, rotated.stderr);
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/commands").bearer(&token)).status, 401);
    let fresh = browser.token();
    assert_ne!(fresh, token);
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/commands").bearer(&fresh)).status, 200);
}

#[test]
fn sensitive_actions_wait_for_the_user_and_deny_focuses_the_answer() {
    let pages = Pages::start();
    let browser = Instance::launch_with(&[], Some(json!({ "agents": { "space_confirm": { "*": "always" } } })));
    let url = pages.url("/page/held");
    let held = browser.agent("codex", &["tab", "open", &url]);
    assert_eq!(held.status, Some(1), "{}", held.stderr);
    assert!(
        held.stderr.starts_with("approval_required: ") && held.stderr.contains("(approval a1); try approval_wait id=a1"),
        "{}",
        held.stderr
    );
    let again = browser.agent("codex", &["tab", "open", &url]);
    assert!(again.stderr.contains("(approval a1)"), "a repeated call reuses the pending approval: {}", again.stderr);
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| browser.agent("codex", &["approval", "wait", "a1"]));
        std::thread::sleep(Duration::from_millis(800));
        let answered = browser.human_json(&["approval", "respond", "a1", "--decision", "allow_once"]);
        assert_eq!(answered["decision"], "allow_once");
        let waited = waiter.join().expect("waiter");
        assert!(waited.ok(), "{}", waited.stderr);
        assert_eq!(waited.stdout.trim(), "approved once");
    });
    let opened = browser.agent_json("codex", &["tab", "open", &url]);
    tab_of(&opened);
    let next = browser.agent("codex", &["tab", "open", &url]);
    assert!(next.stderr.contains("(approval a2)"), "allow once is consumed: {}", next.stderr);
    browser.human_json(&["approval", "respond", "a2", "--decision", "deny"]);
    let denied = browser.agent("codex", &["approval", "wait", "a2"]);
    assert_eq!(denied.status, Some(4), "{}", denied.stderr);
    assert!(denied.stderr.starts_with("denied_by_policy: "), "{}", denied.stderr);
    let later = browser.agent("codex", &["tab", "open", &url]);
    assert!(later.stderr.contains("(approval a3)"), "{}", later.stderr);
    browser.human_json(&["approval", "respond", "a3", "--decision", "allow_task"]);
    browser.agent_json("codex", &["tab", "open", &url]);
    browser.agent_json("codex", &["tab", "open", &url]);
    let other = browser.agent("claude", &["tab", "open", &url]);
    assert!(other.stderr.contains("(approval a4)"), "grants belong to one agent: {}", other.stderr);
    browser.human_json(&["approval", "respond", "a4", "--decision", "always_deny"]);
    let refused = browser.agent("claude", &["tab", "open", &url]);
    assert_eq!(refused.status, Some(4), "{}", refused.stderr);
    let audit = browser.agent_json("codex", &["audit", "read", "--limit", "100"]);
    let held: Vec<&Value> = audit["entries"].as_array().unwrap().iter().filter(|entry| entry["result"] == "approval_required").collect();
    assert_eq!(held.first().map(|entry| entry["approval"].clone()), Some(json!("a1")), "{audit}");
    let reads = browser.agent("codex", &["tabs", "list"]);
    assert!(reads.ok(), "reads never need approval: {}", reads.stderr);
}

#[test]
fn pause_takeover_and_the_kill_switch_stop_agents() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let url = pages.url("/page/pause");
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &url]));
    let paused = browser.human_json(&["agents", "pause", "alpha"]);
    assert_eq!(paused["paused"], json!(["alpha"]));
    let blocked = browser.agent("alpha", &["tab", "open", &url]);
    assert!(blocked.stderr.starts_with("paused_by_user: ") && blocked.stderr.contains("try wait_resume"), "{}", blocked.stderr);
    assert!(browser.agent("alpha", &["tabs", "list"]).ok(), "reads still work while paused");
    assert!(browser.agent("beta", &["tab", "open", &url]).ok(), "other agents keep working");
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| browser.agent("alpha", &["wait", "resume", "--timeout", "20000"]));
        std::thread::sleep(Duration::from_millis(800));
        browser.human_json(&["agents", "resume", "alpha"]);
        let waited = waiter.join().expect("waiter");
        assert!(waited.ok(), "{}", waited.stderr);
        assert_eq!(waited.stdout.trim(), "resumed");
    });
    let taken = browser.human_json(&["agents", "take", "over", &tab]);
    assert_eq!((taken["taken_over"].as_bool(), taken["agent"].as_str()), (Some(true), Some("alpha")));
    let listed = browser.agent_json("alpha", &["agents", "list"]);
    assert_eq!(agent(&listed, "alpha").map(|entry| entry["paused"].clone()), Some(json!(true)));
    let back = browser.human_json(&["agents", "take", "over", &tab]);
    assert_eq!(back["taken_over"], false);
    for taken in [true, false] {
        let found = browser.human_json(&["agents", "take", "over"]);
        assert_eq!((found["tab"].as_str(), found["taken_over"].as_bool()), (Some(tab.as_str()), Some(taken)), "{found}");
    }
    let stopped = browser.human_json(&["agents", "stop", "--all"]);
    assert_eq!(stopped["stopped"], json!(["all"]));
    for who in ["alpha", "beta"] {
        let killed = browser.agent(who, &["tabs", "list"]);
        assert_eq!(killed.status, Some(4), "{}", killed.stderr);
        assert!(killed.stderr.starts_with("killed_by_user: "), "{}", killed.stderr);
    }
    let kill_event = browser.human_json(&["events", "read", "--types", "kill_switch"]);
    assert_eq!(kill_event["events"].as_array().map(Vec::len), Some(1));
    browser.human_json(&["agents", "resume"]);
    assert!(browser.agent("alpha", &["tabs", "list"]).ok());
    let one = browser.human_json(&["agents", "stop", "beta"]);
    assert_eq!(one["stopped"], json!(["beta"]));
    assert_eq!(browser.agent("beta", &["tabs", "list"]).status, Some(4));
    assert!(browser.agent("alpha", &["tabs", "list"]).ok());
}

#[test]
fn leases_keep_two_agents_out_of_each_others_tabs() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &pages.url("/page/lease")]));
    let conflict = browser.agent("beta", &["tab", "claim", &tab]);
    assert!(
        conflict.stderr.starts_with("lease_conflict: ") && conflict.stderr.contains(&format!("{tab} belongs to alpha")),
        "{}",
        conflict.stderr
    );
    let read = browser.agent_json("beta", &["tab", "claim", &tab, "--mode", "read"]);
    conforms("tab.claim", &read);
    assert_eq!(read["mode"], "read");
    let upgrade = browser.agent("alpha", &["tab", "claim", &tab]);
    assert!(upgrade.stderr.contains("beta holds a read lease"), "{}", upgrade.stderr);
    let released = browser.agent_json("beta", &["tab", "release", &tab]);
    assert_eq!(released["released"], true);
    let handed = browser.agent_json("alpha", &["tab", "release", &tab]);
    assert_eq!(handed["released"], true);
    let claimed = browser.agent_json("beta", &["tab", "claim", &tab, "--ttl", "60000"]);
    assert_eq!(claimed["mode"], "write");
    let blocked = browser.agent("alpha", &["tab", "claim", &tab]);
    assert!(blocked.stderr.contains("beta holds a write lease"), "{}", blocked.stderr);
    let not_yours = browser.agent("gamma", &["tab", "transfer", &tab, "--to-agent", "gamma"]);
    assert!(not_yours.stderr.starts_with("lease_conflict: "), "{}", not_yours.stderr);
    let moved = browser.agent_json("alpha", &["tab", "transfer", &tab, "--to-agent", "gamma"]);
    conforms("tab.transfer", &moved);
    assert_eq!((moved["from"].as_str(), moved["to"].as_str()), (Some("alpha"), Some("gamma")));
    let listed = browser.agent_json("gamma", &["agents", "list"]);
    assert_eq!(agent(&listed, "gamma").map(|entry| entry["tabs"].clone()), Some(json!([tab])), "{listed}");
    assert_eq!(agent(&listed, "alpha").map(|entry| entry["tabs"].clone()), Some(json!([])), "{listed}");
    let gone = browser.agent("beta", &["tab", "claim", &tab]);
    assert!(gone.stderr.contains("belongs to gamma"), "transfers drop old leases: {}", gone.stderr);
}

#[test]
fn agents_ask_the_user_and_hand_off_a_tab_until_a_url_matches() {
    let pages = Pages::start();
    let browser = Instance::launch();
    std::thread::scope(|scope| {
        let asking = scope.spawn(|| browser.agent("alpha", &["ask", "Which workspace?", "--options", "Acme", "--options", "Globex"]));
        let question = browser.eventually("the question", || {
            let listed = browser.human_json(&["agents", "list"]);
            let waiting = agent(&listed, "alpha")?["waiting"].as_array()?.first()?.clone();
            waiting["id"].as_str().map(str::to_owned)
        });
        assert_eq!(question, "q1");
        browser.human_json(&["ask", "respond", "q1", "Globex"]);
        let answered = asking.join().expect("ask");
        assert!(answered.ok(), "{}", answered.stderr);
        assert_eq!(answered.stdout.trim(), "Globex");
    });
    let events = browser.human_json(&["events", "read", "--types", "human_answered"]);
    assert_eq!(events["events"].as_array().map(Vec::len), Some(1));
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &pages.url("/login")]));
    let handed = browser.agent_json("alpha", &["handoff", "--reason", "login", "--until-url", "**/dashboard", "--timeout", "30000"]);
    conforms("handoff", &handed);
    assert_eq!((handed["status"].as_str(), handed["tab"].as_str()), (Some("completed"), Some(tab.as_str())));
    assert!(handed["url"].as_str().is_some_and(|url| url.ends_with("/dashboard")), "{handed}");
    let other = tab_of(&browser.agent_json("alpha", &["tab", "open", &pages.url("/page/captcha")]));
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| browser.agent("alpha", &["handoff", "--tab", &other, "--reason", "captcha"]));
        let id = browser.eventually("the handoff", || {
            let listed = browser.human_json(&["agents", "list"]);
            let entry = agent(&listed, "alpha")?["waiting"].as_array()?.iter().find(|w| w["kind"] == "handoff")?.clone();
            entry["id"].as_str().map(str::to_owned)
        });
        let blocked = browser.agent("alpha", &["tab", "claim", &other]);
        assert!(blocked.stderr.starts_with("paused_by_user: "), "the tab is with the user: {}", blocked.stderr);
        browser.human_json(&["handoff", "done", &id]);
        let finished = waiting.join().expect("handoff");
        assert!(finished.ok(), "{}", finished.stderr);
        assert!(finished.stdout.starts_with(&format!("completed {other} ")), "{}", finished.stdout);
    });
    let resumed = browser.human_json(&["events", "read", "--types", "resumed"]);
    assert_eq!(resumed["events"].as_array().map(Vec::len), Some(2), "{resumed}");
}

#[test]
fn skills_install_runs_only_for_the_user_and_writes_every_client() {
    let browser = Instance::launch();
    let home = browser.home.path().to_path_buf();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    let refused = browser.agent("alpha", &["skills", "install"]);
    assert_eq!(refused.status, Some(4), "{}", refused.stderr);
    assert!(!home.join(".agents").exists());
    let planned = browser.human(&["setup", "--dry-run"]);
    assert!(planned.ok(), "{} {}", planned.stdout, planned.stderr);
    assert!(planned.stdout.contains("client") && planned.stdout.contains("claude-desktop"), "{}", planned.stdout);
    assert!(!home.join(".agents").exists(), "a dry run writes nothing");
    let installed = browser.human_json(&["skills", "install", "--mcp"]);
    conforms("skills.install", &installed);
    let rows: Vec<(String, String)> = installed["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["client"].as_str().unwrap().to_owned(), row["what"].as_str().unwrap().to_owned()))
        .collect();
    assert!(rows.contains(&("claude-code".into(), "mcp".into())) && rows.contains(&("codex".into(), "mcp".into())), "{rows:?}");
    assert!(!rows.iter().any(|(client, _)| client == "zed"), "only detected clients: {rows:?}");
    let skill = std::fs::read_to_string(home.join(".agents/skills/orbweave/SKILL.md")).unwrap();
    assert!(skill.starts_with("---\nname: orbweave\n"));
    assert!(home.join(".claude/skills/orbweave-demo/SKILL.md").is_file());
    let claude: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(claude["mcpServers"]["orbweave"]["args"], json!(["mcp"]));
    let codex = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(codex.contains("[mcp_servers.orbweave]") && codex.contains("tool_timeout_sec = 900"), "{codex}");
    let doctor = browser.agent_json("alpha", &["doctor"]);
    let check = doctor["checks"].as_array().unwrap().iter().find(|c| c["name"] == "skill").cloned().unwrap();
    assert_eq!(check["status"], "ok", "{doctor}");
    let removed = browser.human(&["skills", "uninstall"]);
    assert!(removed.ok() && removed.stdout.contains("removed"), "{}", removed.stdout);
    assert!(!home.join(".agents/skills/orbweave").exists());
}

#[test]
fn a_remote_listener_needs_its_own_token_and_is_read_only_by_default() {
    let browser_dir = support::TempDir::new("remote-token");
    let token_file = temp_file(browser_dir.path(), "token", "remote-secret\n");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let auth = format!("token-file:{}", token_file.display());
    let browser = Instance::launch_with(&["serve", "--agents-only", "--listen", &addr, "--auth", &auth], None);
    let remote: std::net::SocketAddr = addr.parse().unwrap();
    let local_token = browser.token();
    let health = browser.eventually("the remote listener", || {
        HttpClient::connect_timeout(remote, Duration::from_millis(500)).ok()?;
        Some(send(remote, &ClientRequest::get("/healthz")))
    });
    assert_eq!(health.status, 200);
    assert_eq!(send(remote, &ClientRequest::get("/api/v1/commands").bearer(&local_token)).status, 401);
    let read = send(remote, &ClientRequest::post("/api/v1/commands/tabs_list").bearer("remote-secret").json(&json!({})));
    assert_eq!(read.status, 200, "{}", read.text());
    let write =
        send(remote, &ClientRequest::post("/api/v1/commands/tab_open").bearer("remote-secret").json(&json!({ "url": "about:blank" })));
    assert_eq!(write.status, 403, "{}", write.text());
    assert_eq!(write.json().unwrap()["error"]["code"], "denied_by_policy");
    let url = format!("http://{addr}");
    let over_cli =
        browser.command().args(["--remote", &url, "--token-file"]).arg(&token_file).args(["tabs", "list", "--json"]).output().unwrap();
    assert!(over_cli.status.success(), "{}", String::from_utf8_lossy(&over_cli.stderr));
    let listed: Value = serde_json::from_slice(&over_cli.stdout).unwrap();
    assert!(listed["tabs"].is_array(), "{listed}");
}

fn seeded_spaces() -> Value {
    let mut state = orbweave_core::State::default();
    let bank = state.add_space("Bank", "b");
    state.space_mut(&bank).expect("bank").policy.agent_access = Some(orbweave_core::AgentAccess::Off);
    let notes = state.add_space("Notes", "n");
    state.space_mut(&notes).expect("notes").policy.agent_access = Some(orbweave_core::AgentAccess::ReadOnly);
    serde_json::to_value(&state).expect("state json")
}

#[test]
fn off_spaces_hide_their_tabs_and_user_tabs_need_more_access() {
    let pages = Pages::start();
    let browser = Instance::launch_seeded(&[], None, Some(seeded_spaces()));
    let open = |space: &str, page: &str| tab_of(&browser.human_json(&["tab", "open", &pages.url(page), "--space", space]));
    let banking = open("Bank", "/page/bank");
    let note = open("Notes", "/page/notes");
    let mine = open("Personal", "/page/mine");
    let hidden = browser.agent("alpha", &["handoff", "--tab", &banking, "--timeout", "1000"]);
    assert_eq!(hidden.status, Some(4), "{}", hidden.stderr);
    assert!(hidden.stderr.starts_with("denied_by_policy: agent access is off"), "{}", hidden.stderr);
    let read_only = browser.agent("alpha", &["ask", "Which note?", "--tab", &note, "--timeout", "1000"]);
    assert_eq!(read_only.status, Some(4), "{}", read_only.stderr);
    assert!(read_only.stderr.contains("one of the user's tabs"), "{}", read_only.stderr);
    let claimed = browser.agent("alpha", &["tab", "claim", &mine]);
    assert!(claimed.stderr.starts_with("approval_required: "), "claiming a user tab needs the user: {}", claimed.stderr);
    browser.eventually("events for the user's bank tab", || {
        let read = browser.human_json(&["events", "read", "--tabs", &banking]);
        read["events"].as_array().is_some_and(|events| !events.is_empty()).then_some(())
    });
    browser.eventually("events for the user's own tab", || {
        let read = browser.agent_json("alpha", &["events", "read", "--tabs", &mine]);
        read["events"].as_array().is_some_and(|events| !events.is_empty()).then_some(())
    });
    let all = browser.agent_json("alpha", &["events", "read", "--limit", "1000"]);
    let leaked: Vec<&Value> = all["events"].as_array().unwrap().iter().filter(|event| event["data"]["tab"] == banking.as_str()).collect();
    assert!(leaked.is_empty(), "events from an off Space reached an agent: {leaked:?}");
}

#[test]
fn http_streams_results_websocket_carries_calls_and_events_and_agents_cannot_open_user_tabs() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let addr = browser.http();
    let token = browser.token();
    let streamed = send(
        addr,
        &ClientRequest::post("/api/v1/commands/capabilities").bearer(&token).header("Accept", "text/event-stream").json(&json!({})),
    );
    assert_eq!(streamed.status, 200);
    let text = streamed.text();
    assert!(text.contains("event: progress") && text.contains("event: result") && text.contains("\"orbweave\""), "{text}");
    assert_eq!(send(addr, &ClientRequest::get("/api/v1/files/f1").bearer(&token)).status, 404);
    let open = json!({ "jsonrpc": "2.0", "id": 9, "method": "orbweave/open", "params": { "urls": [pages.url("/page/sneaky")] } });
    let over_http =
        send(addr, &ClientRequest::post("/mcp").bearer(&token).header("Accept", "application/json, text/event-stream").json(&open));
    assert!(over_http.text().contains("-32601"), "{}", over_http.text());
    let mut mcp = browser.mcp(&[]);
    let over_socket = mcp.request(9, "orbweave/open", open["params"].clone());
    assert_eq!(over_socket["error"]["code"], -32601, "{over_socket}");
    let listed = browser.human_json(&["tabs", "list"]);
    assert!(!listed.to_string().contains("/page/sneaky"), "{listed}");
    let auth = format!("Bearer {token}");
    let mut socket =
        orbweave_net::client::connect_websocket(addr, "/ws", &[("Authorization", auth.as_str()), ("X-Orbweave-Agent", "ws-e2e")])
            .unwrap_or_else(|error| panic!("websocket: {error:?}"));
    socket.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let subscribe = json!({ "jsonrpc": "2.0", "id": 1, "method": "events/subscribe", "params": { "types": ["tab_created"] } });
    socket.send_text(&subscribe.to_string()).unwrap();
    let subscribed = ws_next(&mut socket);
    assert_eq!(subscribed["result"]["subscribed"], true, "{subscribed}");
    let invoke = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "orbweave/invoke",
        "params": { "command": "tab_open", "params": { "url": pages.url("/page/ws") } }
    });
    socket.send_text(&invoke.to_string()).unwrap();
    let mut result = None;
    let mut created = None;
    while result.is_none() || created.is_none() {
        let message = ws_next(&mut socket);
        if message["id"] == 2 {
            result = Some(message);
        } else if message["method"] == "orbweave/event" {
            created = Some(message);
        }
    }
    let tab = tab_of(&result.unwrap()["result"]);
    let created = created.unwrap();
    assert_eq!((created["params"]["type"].as_str(), created["params"]["tab"].as_str()), (Some("tab_created"), Some(tab.as_str())));
    let listed = browser.human_json(&["agents", "list"]);
    let owner = listed["agents"].as_array().unwrap().iter().find(|entry| entry["id"].as_str().is_some_and(|id| id.starts_with("ws-e2e")));
    assert_eq!(owner.map(|entry| entry["tabs"].clone()), Some(json!([tab])), "{listed}");
    let denied = json!({ "jsonrpc": "2.0", "id": 3, "method": "orbweave/invoke", "params": { "command": "agents_stop", "params": { "all": true } } });
    socket.send_text(&denied.to_string()).unwrap();
    let refused = ws_next(&mut socket);
    assert!(refused.get("error").is_some() && refused.get("result").is_none(), "{refused}");
}

fn ws_next(socket: &mut orbweave_net::ws::WebSocket) -> Value {
    match socket.recv().expect("websocket message") {
        orbweave_net::ws::Message::Text(text) => serde_json::from_str(&text).expect("json"),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn handoffs_finish_when_text_appears_and_waits_end_on_the_kill_switch() {
    let pages = Pages::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &pages.url("/login")]));
    let handed = browser.agent_json("alpha", &["handoff", "--reason", "login", "--until", "text:\"Dashboard\"", "--timeout", "30000"]);
    assert_eq!((handed["status"].as_str(), handed["tab"].as_str()), (Some("completed"), Some(tab.as_str())), "{handed}");
    let bad = browser.agent("alpha", &["handoff", "--until", "role:button", "--timeout", "1000"]);
    assert_eq!(bad.status, Some(2), "{}", bad.stderr);
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| browser.agent("beta", &["events", "wait", "--types", "watcher_fired", "--timeout", "60000"]));
        std::thread::sleep(Duration::from_millis(800));
        browser.human_json(&["agents", "stop", "--all"]);
        let ended = waiting.join().expect("waiter");
        assert_eq!(ended.status, Some(4), "{}", ended.stderr);
        assert!(ended.stderr.starts_with("killed_by_user: "), "{}", ended.stderr);
    });
    browser.human_json(&["agents", "resume"]);
    let since = browser.agent_json("alpha", &["events", "read", "--since", "c1", "--types", "kill_switch,resumed"]);
    let kinds: Vec<&str> = since["events"].as_array().unwrap().iter().filter_map(|event| event["kind"].as_str()).collect();
    assert!(kinds.contains(&"kill_switch") && kinds.contains(&"resumed"), "{since}");
}

#[test]
fn named_instances_keep_their_own_run_files() {
    let browser = Instance::launch();
    let other = browser.command().args(["--instance", "work", "tabs", "list", "--no-launch"]).output().unwrap();
    assert_eq!(other.status.code(), Some(3), "{}", String::from_utf8_lossy(&other.stderr));
    let bad = browser.command().args(["--instance", "../up", "tabs", "list", "--no-launch"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2), "{}", String::from_utf8_lossy(&bad.stderr));
    assert!(browser.cli(&["tabs", "list"]).ok());
}

#[test]
fn the_mcp_bridge_reconnects_after_the_browser_restarts() {
    let mut browser = Instance::launch();
    let mut mcp = browser.mcp(&[]);
    let init = mcp.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "restart-e2e", "version": "1" } }),
    );
    assert!(init["result"]["serverInfo"].is_object(), "{init}");
    mcp.notify("notifications/initialized");
    let before = mcp.request(2, "tools/call", json!({ "name": "tools_enable", "arguments": { "packs": ["multiagent"] } }));
    assert_eq!(before["result"]["isError"], false, "{before}");
    browser.restart();
    std::thread::sleep(Duration::from_millis(500));
    let after = mcp.request(3, "tools/call", json!({ "name": "tools_enable", "arguments": { "packs": ["watchers"] } }));
    assert_eq!(after["result"]["isError"], false, "{after}");
    let tools = mcp.request(4, "tools/list", json!({}));
    assert!(names(&tools["result"]["tools"]).contains(&"events_read".to_owned()), "{tools}");
}
