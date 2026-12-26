mod env;
mod support;

use std::time::Duration;

use env::{Env, Fixture};
use orbweave::catalogue::{Catalogue, Slice};
use serde_json::{Value, json};

fn entries(value: &Value, key: &str) -> Vec<Value> {
    value[key].as_array().cloned().unwrap_or_default()
}

fn origin(fixture: &Fixture) -> String {
    fixture.url("")
}

fn save_macro(env: &Env, name: &str, steps: Value) {
    let saved = env.json(&["macro", "save", name, "--steps", &steps.to_string()]);
    assert_eq!(saved["steps"].as_u64(), steps.as_array().map(|items| items.len() as u64), "{saved}");
}

fn run_macro(env: &Env, name: &str, tab: &str) -> Value {
    let ran = env.json(&["macro", "run", name, "--tab", tab]);
    assert_eq!(ran["ok"], true, "macro {name} failed: {ran}");
    ran
}

fn space_of(env: &Env, tab: &str) -> String {
    let listed = env.json(&["tabs", "list"]);
    entries(&listed, "tabs")
        .iter()
        .find(|entry| entry["tab"] == json!(tab))
        .and_then(|entry| entry["space"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("no {tab} in {listed}"))
}

#[test]
fn the_env_slice_is_part_of_the_catalogue() {
    let catalogue = Catalogue::load();
    assert!(catalogue.owners.values().all(|slice| Slice::ALL.contains(slice)));
    assert_eq!(Slice::Env.name(), "env");
    let env_commands = catalogue.owners.values().filter(|slice| **slice == Slice::Env).count();
    assert_eq!(env_commands, 45);
}

#[test]
fn the_network_log_discovers_apis_fetches_mocks_and_exports() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let tab = env.open(&fixture.url("/app"));
    let log = env.until("the page's API calls", Duration::from_secs(20), || {
        let log = env.json(&["network", "log", "--filter", "/api/", "--tab", &tab]);
        (entries(&log, "entries").iter().filter(|entry| entry["status"] == 200).count() >= 3).then_some(log)
    });
    let calls = entries(&log, "entries");
    assert!(
        calls.iter().any(|entry| entry["type"] == "xhr" && entry["url"].as_str().is_some_and(|url| url.contains("/api/users/42"))),
        "{log}"
    );
    assert!(calls.iter().all(|entry| entry["source"] == "page"), "{log}");
    let documents = env.json(&["network", "log", "--type", "document", "--tab", &tab]);
    assert!(entries(&documents, "entries").iter().any(|entry| entry["status"] == 200 && entry["source"] == "document"), "{documents}");
    let text = env.cli(&["network", "log", "--filter", "/api/items/", "--tab", &tab]);
    assert!(text.ok() && text.stdout.lines().count() >= 2 && text.stdout.contains("GET 200 fetch /api/items/"), "{}", text.stdout);

    let discovered = env.json(&["api", "discover", "--tab", &tab]);
    let endpoints = entries(&discovered, "endpoints");
    let items = endpoints
        .iter()
        .find(|endpoint| endpoint["template"].as_str().is_some_and(|t| t.ends_with("/api/items/{id}")))
        .unwrap_or_else(|| panic!("{discovered}"));
    assert_eq!(items["count"], 2);
    assert_eq!(items["shape"]["name"], "string");
    let users = endpoints
        .iter()
        .find(|endpoint| endpoint["template"].as_str().is_some_and(|t| t.ends_with("/api/users/{id}")))
        .unwrap_or_else(|| panic!("{discovered}"));
    assert_eq!(users["queryKeys"], json!(["expand"]));

    let first = calls.iter().find(|entry| entry["url"].as_str().is_some_and(|url| url.ends_with("/api/items/1"))).expect("items/1");
    let detail = env.json(&["network", "get", first["id"].as_str().unwrap_or_default()]);
    assert_eq!(detail["request"]["status"], 200);
    assert!(
        entries(&detail["request"], "responseHeaders")
            .iter()
            .any(|header| header["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case("content-type"))),
        "{detail}"
    );

    env.json(&["network", "capture", "--bodies", "--tab", &tab]);
    save_macro(&env, "flags", json!([{ "tool": "click", "target": "css:#load" }]));
    run_macro(&env, "flags", &tab);
    env.page_text_until(&tab, "#flags", "beta false");
    let flags = env.json(&["network", "log", "--filter", "/api/flags", "--tab", &tab]);
    let flag_id = entries(&flags, "entries").last().and_then(|entry| entry["id"].as_str()).map(str::to_owned).expect("flags request");
    let body = env.until("the captured body", Duration::from_secs(10), || {
        let body = env.json(&["network", "get", &flag_id, "--body", "--json-path", "$.beta"]);
        body["responseBody"].is_string().then_some(body)
    });
    assert_eq!(body["json"], false, "{body}");

    let routed = env.json(&["route", "*/api/flags", "--response", r#"{"body":{"beta":true}}"#, "--tab", &tab]);
    assert!(routed["rule"].as_str().is_some_and(|rule| rule.starts_with('m')), "{routed}");
    run_macro(&env, "flags", &tab);
    env.page_text_until(&tab, "#flags", "beta true");
    let mocked = env.json(&["network", "log", "--filter", "/api/flags", "--tab", &tab]);
    assert!(entries(&mocked, "entries").iter().any(|entry| entry["mocked"] == true && entry["source"] == "route"), "{mocked}");
    let off = env.json(&["route", "*/api/flags", "--off", "--tab", &tab]);
    assert_eq!(off["routes"], 0);

    let fetched = env.json(&["fetch", &fixture.url("/api/items/7"), "--json-path", "$.name"]);
    assert_eq!(fetched["status"], 200);
    assert_eq!(fetched["json"], "Item 7");
    let text = env.cli(&["fetch", &fixture.url("/api/items/8"), "--as", "text"]);
    assert!(text.ok() && text.stdout.contains("Item 8"), "{}", text.stdout);

    let har = env.json(&["har", "export", "--path", "run.har", "--tab", &tab]);
    let path = har["path"].as_str().unwrap_or_default();
    assert!(path.starts_with(env.agent_folder().to_str().unwrap_or_default()), "{har}");
    let document: Value = serde_json::from_slice(&std::fs::read(path).expect("har file")).expect("har json");
    assert_eq!(document["log"]["version"], "1.2");
    assert!(document["log"]["entries"].as_array().is_some_and(|items| items.len() >= 4));

    let slow = env.json(&["throttle", "3g", "--tab", &tab]);
    assert_eq!(slow["latencyMs"], 560);
    env.json(&["throttle", "offline", "--tab", &tab]);
    env.page_text_until(&tab, "#probe", "offline");
    run_macro(&env, "flags", &tab);
    env.page_text_until(&tab, "#flags", "flags failed");
    let failed = env.json(&["network", "log", "--filter", "/api/flags", "--tab", &tab]);
    assert!(entries(&failed, "entries").last().is_some_and(|entry| entry["error"] == "offline"), "{failed}");
    env.json(&["throttle", "none", "--tab", &tab]);
    env.page_text_until(&tab, "#probe", "online");
}

#[test]
fn blocking_rules_and_emulation_change_what_the_page_sees() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let tab = env.open(&fixture.url("/app"));
    let fonts = env.json(&["block", "--lists", "fonts", "--lists", "media", "--tab", &tab]);
    assert_eq!(entries(&fonts, "rules").len(), 1, "{fonts}");
    let cleared = env.json(&["block", "--clear", "--tab", &tab]);
    assert_eq!(cleared["removed"], 1);
    let bad = env.fails(&["block", "--types", "fonts", "--tab", &tab]);
    assert!(bad.stderr.starts_with("not_found: "), "{}", bad.stderr);

    env.json(&["block", "--patterns", "*/blocked.js", "--scope", "space", "--tab", &tab]);
    let blocked = env.open(&fixture.url("/blocked"));
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(fixture.blocked_hits.load(std::sync::atomic::Ordering::SeqCst), 0, "the blocked script was fetched");
    env.json(&["block", "--clear", "--scope", "space", "--tab", &blocked]);
    env.open(&fixture.url("/blocked"));
    env.until("the unblocked script", Duration::from_secs(15), || {
        (fixture.blocked_hits.load(std::sync::atomic::Ordering::SeqCst) >= 1).then_some(json!(true))
    });

    let baseline = env.page_text_until(&tab, "#probe", "online");
    let (current, scheme) = if baseline.contains("| dark |") { ("dark", "light") } else { ("light", "dark") };
    let (native, seen) = if cfg!(target_os = "linux") { ("unsupported", current) } else { ("applied", scheme) };
    let emulated = env.json(&[
        "emulate",
        "--color-scheme",
        scheme,
        "--locale",
        "de-DE",
        "--timezone",
        "Europe/Berlin",
        "--reduced-motion",
        "reduce",
        "--tab",
        &tab,
    ]);
    assert!(entries(&emulated, native).contains(&json!("colorScheme")), "{emulated}");
    assert!(entries(&emulated, "pageLevel").contains(&json!("locale")), "{emulated}");
    env.page_text_until(&tab, "#probe", &format!("de-DE | Europe/Berlin | 1,5 | reduce | {seen}"));
    let printed = env.json(&["emulate", "--media", "print", "--no-javascript", "--tab", &tab]);
    assert!(entries(&printed, native).contains(&json!("media")), "{printed}");
    assert!(entries(&printed, "applied").contains(&json!("javascript")), "{printed}");
    env.page_text_until(&tab, "#probe", "waiting");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(env.page_text(&tab, "#probe"), "waiting", "page scripts still ran with javascript off");
    env.json(&["emulate", "--reset", "--tab", &tab]);
    env.page_text_until(&tab, "#probe", &baseline);

    let viewport = env.json(&["viewport", "set", "--width", "800", "--height", "600", "--tab", &tab]);
    assert_eq!(viewport["width"], 800, "{viewport}");
    assert_eq!(viewport["height"], 600, "{viewport}");
}

#[test]
fn downloads_land_in_the_agent_folder_and_risky_files_are_held() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let tab = env.open(&fixture.url("/app"));
    save_macro(&env, "report", json!([{ "tool": "click", "target": "css:#report" }]));
    run_macro(&env, "report", &tab);
    let report = env.json(&["download", "wait", "--match", "*.csv", "--timeout", "30000"]);
    let path = report["path"].as_str().unwrap_or_default().to_owned();
    assert!(path.starts_with(env.agent_folder().to_str().unwrap_or_default()), "{report}");
    let bytes = std::fs::read(&path).expect("downloaded file");
    assert_eq!(bytes, b"name,amount\nalpha,1\nbeta,2\n");
    assert_eq!(report["sha256"], orbweave_sys::hash::hex(&orbweave_sys::sha256(&bytes)));
    assert_eq!(report["held"], false);
    let id = report["id"].as_str().unwrap_or_default().to_owned();
    let listed = env.json(&["downloads", "list", "--state", "complete"]);
    assert!(entries(&listed, "downloads").iter().any(|item| item["id"] == json!(id) && item["mime"] == "text/csv"), "{listed}");
    let read = env.json(&["file", "read", &id]);
    assert!(read["content"].as_str().is_some_and(|content| content.contains("alpha,1")), "{read}");
    let meta = env.json(&["file", "read", "report.csv", "--as", "meta"]);
    assert_eq!(meta["sha256"], report["sha256"]);
    assert!(meta["content"].is_null());
    let outside = env.fails(&["file", "read", "../../settings.json"]);
    assert!(outside.stderr.starts_with("not_found: ") || outside.stderr.starts_with("denied_by_policy: "), "{}", outside.stderr);
    let done = env.fails(&["download", "cancel", &id]);
    assert!(done.stderr.starts_with("not_actionable: "), "{}", done.stderr);

    save_macro(&env, "tool", json!([{ "tool": "click", "target": "css:#tool" }]));
    run_macro(&env, "tool", &tab);
    let tool = env.json(&["download", "wait", "--match", "*.zip", "--timeout", "30000"]);
    assert_eq!(tool["held"], true, "{tool}");
    assert_eq!(tool["reason"], "archive");
    let held = tool["id"].as_str().unwrap_or_default().to_owned();
    if !cfg!(target_os = "linux") {
        assert!(env::quarantined(tool["path"].as_str().unwrap_or_default()), "the held file has no quarantine mark");
    }
    let denied = env.fails(&["file", "read", &held]);
    assert!(denied.stderr.starts_with("denied_by_policy: "), "{}", denied.stderr);
    let kept = env.json(&["downloads", "keep", &held]);
    assert_eq!(kept["state"], "complete");
    let none = env.fails(&["download", "wait", "--match", "*.pdf", "--timeout", "500"]);
    assert!(none.stderr.starts_with("timeout: "), "{}", none.stderr);
}

fn synthetic_pdf(pages: &[&str], trailer: &str) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len()).map(|index| format!("{} 0 R", 4 + index * 2)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for (index, text) in pages.iter().enumerate() {
        let content = format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET");
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + index * 2
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    let mut pdf = String::from("%PDF-1.4\n");
    let mut table = String::from("0000000000 65535 f \n");
    for (index, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let (start, size) = (pdf.len(), objects.len() + 1);
    pdf.push_str(&format!("xref\n0 {size}\n{table}trailer\n<< /Size {size} /Root 1 0 R {trailer} >>\nstartxref\n{start}\n%%EOF\n"));
    pdf.into_bytes()
}

#[test]
fn pdf_files_are_read_as_text_or_refused_with_a_hint() {
    let env = Env::launch();
    let folder = env.agent_folder();
    std::fs::create_dir_all(&folder).expect("the agent folder");
    let write = |name: &str, bytes: &[u8]| std::fs::write(folder.join(name), bytes).expect("a PDF fixture");
    write("two pages #1.pdf", &synthetic_pdf(&["Quarterly report", "Second page"], ""));
    write("fake.pdf", b"plain words, not a document");
    let key = "41".repeat(32);
    let lock = format!("/ID [<00> <00>] /Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <{key}> /U <{key}> >>");
    write("locked.pdf", &synthetic_pdf(&["Hidden words"], &lock));
    let owner = "65fbeeb76e4691b7dc4babe5b911ce87196f39d0cfda0f00920838327413a714";
    let user = "e50572901b42359d9b07b36d80f979250122456a91bae5134273a6db134c87c4";
    let open = format!(
        "/ID [<31415926535897932384626433832795> <00>] /Encrypt << /Filter /Standard /V 4 /R 4 /Length 128 /P -4 /O <{owner}> /U <{user}>
        /CF << /StdCF << /AuthEvent /DocOpen /CFM /AESV2 /Length 16 >> >> /StmF /Identity /StrF /Identity >>"
    );
    write("protected.pdf", &synthetic_pdf(&["Protected words"], &open));
    write("scan.pdf", &synthetic_pdf(&["", ""], ""));

    for mode in ["text", "markdown"] {
        let read = env.json(&["file", "read", "two pages #1.pdf", "--as", mode]);
        let content = read["content"].as_str().unwrap_or_default();
        let (first, second) = (content.find("Quarterly report"), content.find("Second page"));
        assert!(first.is_some() && first < second, "{read}");
        assert_eq!(read["mime"], "application/pdf");
        assert_eq!(read["truncated"], false);
    }
    let protected = env.json(&["file", "read", "protected.pdf"]);
    assert_eq!(protected["content"].as_str().map(str::trim), Some("Protected words"), "{protected}");
    let mut unreadable = vec!["fake.pdf", "scan.pdf"];
    if !cfg!(target_os = "macos") {
        unreadable.push("locked.pdf");
    }
    for name in unreadable {
        let run = env.fails(&["file", "read", name]);
        assert!(
            run.stderr.starts_with("unsupported_on_platform: this PDF has no extractable text on this platform"),
            "{name}: {}",
            run.stderr
        );
        assert!(run.stderr.contains("file_read --as meta"), "{name}: {}", run.stderr);
        assert_eq!(run.stderr.contains("the file opens only with its password"), name == "locked.pdf", "{name}: {}", run.stderr);
        assert!(!run.stderr.contains("Hidden words"), "{name}: {}", run.stderr);
    }
    let missing = env.fails(&["file", "read", "absent.pdf"]);
    assert!(missing.stderr.starts_with("not_found: "), "{}", missing.stderr);
    let meta = env.json(&["file", "read", "two pages #1.pdf", "--as", "meta"]);
    assert_eq!(meta["mime"], "application/pdf");
    assert!(meta["content"].is_null(), "{meta}");
}

#[test]
fn cookies_storage_sessions_and_indexeddb_round_trip() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let site = origin(&fixture);
    let cookie_tab = env.open(&fixture.url("/cookie"));
    let cookies = env.json(&["cookies", "get", "--url", &site]);
    let sid = entries(&cookies, "cookies").into_iter().find(|cookie| cookie["name"] == "sid").unwrap_or_else(|| panic!("{cookies}"));
    assert_eq!(sid["httpOnly"], true);
    assert!(sid.get("value").is_none(), "{sid}");
    let denied = env.fails(&["cookies", "get", "--url", &site, "--values"]);
    assert!(denied.stderr.starts_with("denied_by_policy: "), "{}", denied.stderr);
    let set = env.json(&["cookies", "set", "--cookies", &json!({ "name": "theme", "value": "dark", "url": site }).to_string()]);
    assert_eq!(set["count"], 1);

    let tab = env.open(&fixture.url("/app"));
    let seeded = env.until("localStorage", Duration::from_secs(10), || {
        let got = env.json(&["storage", "get", "local", "--tab", &tab]);
        (got["entries"]["seed"] == "1").then_some(got)
    });
    assert!(seeded["origin"].as_str().is_some_and(|origin| site.starts_with(origin)), "{seeded}");
    let written = env.json(&["storage", "set", "local", "--entries", r#"{"k":"v","n":3}"#, "--tab", &tab]);
    assert_eq!(written["count"], 2);
    let read = env.json(&["storage", "get", "local", "--keys", "k", "--keys", "n", "--tab", &tab]);
    assert_eq!(read["entries"], json!({ "k": "v", "n": "3" }));
    let session = env.json(&["storage", "get", "session", "--tab", &tab]);
    assert_eq!(session["total"], 0);

    let refused = env.fails(&["storage", "state", "export", "--origins", &site, "--path", "state.json"]);
    assert!(refused.stderr.starts_with("denied_by_policy: "), "{}", refused.stderr);
    let escaped = env.fails(&["har", "export", "--path", "../outside.har"]);
    assert!(escaped.stderr.starts_with("denied_by_policy: "), "{}", escaped.stderr);

    let space = space_of(&env, &cookie_tab);
    let forked = env.json(&["session", "fork", &space, "--origins", &site, "--name", "Forked"]);
    let fork = forked["space"].as_str().unwrap_or_default().to_owned();
    assert_ne!(fork, space);
    assert!(forked["cookies"].as_u64().unwrap_or(0) >= 2, "{forked}");
    assert_eq!(forked["origins"], 1, "{forked}");
    let fork_names = env.json(&["cookies", "get", "--url", &site, "--space", &fork]);
    assert!(entries(&fork_names, "cookies").iter().any(|cookie| cookie["name"] == "sid" && cookie.get("value").is_none()), "{fork_names}");
    let fork_values = env.fails(&["cookies", "get", "--url", &site, "--values", "--space", &fork]);
    assert!(
        fork_values.stderr.starts_with("denied_by_policy: "),
        "a fork must not reveal the values its source hides: {}",
        fork_values.stderr
    );
    let fork_storage = env.json(&["storage", "get", "local", "--origin", &site, "--space", &fork]);
    assert_eq!(fork_storage["entries"]["seed"], "1", "{fork_storage}");

    let host = site.trim_start_matches("http://").split(':').next().unwrap_or_default().to_owned();
    let seeded_state = json!({
        "cookies": [{ "name": "sid", "value": "abc123", "domain": host, "path": "/", "expires": -1, "httpOnly": true, "secure": false, "sameSite": "Lax" }],
        "origins": [{ "origin": site, "localStorage": [{ "name": "seed", "value": "1" }] }],
    });
    std::fs::create_dir_all(env.agent_folder()).expect("agent folder");
    std::fs::write(env.agent_folder().join("seed.json"), seeded_state.to_string()).expect("seed state");
    let imported = env.json(&["storage", "state", "import", "--path", "seed.json"]);
    assert_eq!(imported["cookies"], 1, "{imported}");
    let scratch = imported["space"].as_str().unwrap_or_default().to_owned();
    assert_ne!(scratch, space);
    let exported = env.json(&["storage", "state", "export", "--space", &scratch, "--origins", &site, "--path", "state.json"]);
    let path = exported["path"].as_str().unwrap_or_default().to_owned();
    let state: Value = serde_json::from_slice(&std::fs::read(&path).expect("state file")).expect("state json");
    assert!(entries(&state, "cookies").iter().any(|cookie| cookie["name"] == "sid" && cookie["value"] == "abc123"), "{state}");
    assert!(
        entries(&state, "origins").iter().any(|origin| entries(origin, "localStorage").iter().any(|item| item["name"] == "seed")),
        "{state}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).expect("state meta").permissions().mode() & 0o777, 0o600);
    }
    let copy = env.json(&["session", "fork", &scratch, "--origins", &site, "--name", "Copy"]);
    let copy_space = copy["space"].as_str().unwrap_or_default().to_owned();
    let copy_cookies = env.json(&["cookies", "get", "--url", &site, "--values", "--space", &copy_space]);
    assert!(
        entries(&copy_cookies, "cookies").iter().any(|cookie| cookie["name"] == "sid" && cookie["value"] == "abc123"),
        "{copy_cookies}"
    );

    let deleted = env.json(&["cookies", "delete", "--url", &site, "--names", "sid"]);
    assert_eq!(deleted["count"], 1, "{deleted}");
    let after = env.json(&["cookies", "get", "--url", &site]);
    assert!(!entries(&after, "cookies").iter().any(|cookie| cookie["name"] == "sid"), "{after}");

    let idb = env.open(&fixture.url("/idb"));
    env.until("the IndexedDB fixture", Duration::from_secs(15), || {
        let listed = env.json(&["tabs", "list"]);
        entries(&listed, "tabs").iter().any(|entry| entry["tab"] == json!(idb) && entry["title"] == "idb ready").then_some(json!(true))
    });
    let dumped = env.json(&["indexeddb", "dump", &site, "--db", "app", "--store", "items"]);
    assert_eq!(dumped["count"], 3, "{dumped}");
    assert_eq!(dumped["rows"][0]["value"]["name"], "row 1");
    let missing = env.fails(&["indexeddb", "dump", &site, "--db", "nope", "--store", "items"]);
    assert!(missing.stderr.starts_with("not_found: "), "{}", missing.stderr);
}

fn signup_steps() -> Value {
    json!([
        { "tool": "fill", "target": "label:Email", "value": "{{email}}" },
        { "tool": "fill", "target": "label:Password", "value": "hunter2" },
        { "tool": "select", "target": "label:Plan", "labels": ["Pro"] },
        { "tool": "set_checked", "target": "css:#terms", "checked": true },
        { "tool": "click", "target": "role:button \"Sign up\"" },
    ])
}

fn check_video(fixture: &Fixture, env: &Env, stopped: &Value, size: (u64, u64)) -> Value {
    let format = stopped["format"].as_str().unwrap_or_default();
    let path = stopped["path"].as_str().unwrap_or_default();
    assert!(path.ends_with(&format!(".{format}")), "{stopped}");
    let video = std::fs::read(path).expect("video file");
    assert_eq!(stopped["size"], json!(video.len()), "{stopped}");
    let mime = match format {
        "mp4" => {
            assert_eq!(&video[4..8], b"ftyp");
            "video/mp4"
        }
        "webm" => {
            assert_eq!(&video[..4], &[0x1a, 0x45, 0xdf, 0xa3]);
            "video/webm"
        }
        _ => panic!("not a video: {stopped}"),
    };
    let played = fixture.play(env, mime, video);
    assert_eq!((played["width"].as_u64(), played["height"].as_u64()), (Some(size.0), Some(size.1)), "{played}");
    let (wanted, real) = (stopped["durationMs"].as_u64().unwrap_or(0), played["durationMs"].as_u64().unwrap_or(0));
    assert!(real > 0 && real.abs_diff(wanted) <= 200, "the file lasts {real} ms: {stopped}");
    played
}

fn dark_corner(played: &Value) -> bool {
    (0..3).all(|index| played["corner"][index].as_u64().is_some_and(|channel| channel < 60))
}

#[cfg(target_os = "linux")]
mod stuck_gstreamer {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Instant;

    use orbweave::client::Connection;
    use orbweave::server::RUN;
    use orbweave_net::endpoint::RunDir;

    use super::*;
    use crate::support::{TempDir, command};

    const AT_ONCE: Duration = Duration::from_secs(5);
    const IN_TIME: Duration = Duration::from_secs(17);

    struct Scanner(TempDir);

    impl Scanner {
        fn that_hangs() -> Scanner {
            let scanner = Scanner(TempDir::new("env-gstreamer"));
            let script = format!(
                "#!/bin/sh\ncd '{}'\ngrep -q WebKit /proc/$PPID/comm && exit 1\necho $$ $PPID > started\n[ -e released ] || exec sleep 100\n",
                scanner.0.path().display()
            );
            std::fs::write(scanner.path("scanner"), script).expect("the scanner");
            std::fs::set_permissions(scanner.path("scanner"), std::fs::Permissions::from_mode(0o755)).expect("the scanner runs");
            scanner
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn launch(&self) -> Env {
            let (registry, scanner) = (self.path("registry"), self.path("scanner"));
            Env::launch_where(None, &[], &[("GST_REGISTRY", &registry), ("GST_PLUGIN_SCANNER", &scanner)])
        }
    }

    fn timed<T>(job: impl FnOnce() -> T) -> (T, Duration) {
        let asked = Instant::now();
        let answer = job();
        (answer, asked.elapsed())
    }

    #[test]
    fn a_recorder_that_hangs_answers_and_holds_nothing_up() {
        let scanner = Scanner::that_hangs();
        let fixture = Fixture::start();
        let env = scanner.launch();
        let tab = env.open(&fixture.url("/"));

        let (stuck, waited) = timed(|| {
            std::thread::scope(|scope| {
                let asks = [(); 2].map(|()| scope.spawn(|| env.fails(&["record", "start", "--tab", &tab])));
                let (gif, waited) = timed(|| env.json(&["record", "start", "--format", "gif", "--tab", &tab]));
                assert_eq!(gif["format"], "gif", "{gif}");
                assert!(waited < AT_ONCE, "the browser took {waited:?} while the recorder hung");
                assert!(env.json(&["record", "stop"])["frames"].as_u64().unwrap_or(0) >= 1);
                asks.map(|ask| ask.join().expect("an answer"))
            })
        });
        for answer in stuck {
            assert!(answer.stderr.contains("try again, or record with format gif"), "{}", answer.stderr);
        }
        assert!(waited < IN_TIME, "the answer took {waited:?}");

        std::fs::write(scanner.path("released"), "").expect("the scanner is free again");
        let (later, waited) = timed(|| env.json(&["record", "start", "--tab", &tab]));
        assert_ne!(later["format"], "gif", "{later}");
        assert!(waited < AT_ONCE, "the later recording took {waited:?} to start");
        assert!(env.json(&["record", "stop"])["frames"].as_u64().unwrap_or(0) >= 1);
    }

    #[test]
    fn closing_the_browser_ends_a_search_that_hangs() {
        let scanner = Scanner::that_hangs();
        let fixture = Fixture::start();
        let mut env = scanner.launch();
        let tab = env.open(&fixture.url("/"));
        let mut ask = command(env.data_dir());
        let mut ask = ask.args(["record", "start", "--tab", &tab, "--no-launch"]).spawn().expect("the cli starts");
        let searching = env.until("the scanner", IN_TIME, || {
            let pids = std::fs::read_to_string(scanner.path("started")).ok().filter(|text| text.ends_with('\n'))?;
            Some(json!(pids.split_whitespace().collect::<Vec<_>>()))
        });

        let closed = env.quit();
        assert!(closed < AT_ONCE, "closing took {closed:?}");
        let _ = ask.wait();
        env.until("the end of the search", AT_ONCE, || {
            let alive = |pid: &Value| {
                let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.as_str().expect("a pid"))).unwrap_or_default();
                stat.rsplit_once(')').is_some_and(|(_, rest)| !rest.starts_with(" Z"))
            };
            (!searching.as_array()?.iter().any(alive)).then_some(Value::Null)
        });
    }

    #[test]
    fn a_refused_recording_never_touches_gstreamer() {
        let scanner = Scanner::that_hangs();
        let fixture = Fixture::start();
        let env = scanner.launch();
        let endpoint = RunDir::new(env.data_dir().join("run")).live_endpoint().expect("the run folder").expect("the endpoint");
        let mut person = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("the person's connection");
        let opened = person.request(RUN, json!({ "id": "tab.open", "args": { "url": fixture.url("/") } })).expect("the person opens a tab");
        let tab = opened["ok"]["tab"].as_str().unwrap_or_else(|| panic!("{opened}")).to_owned();

        for (flag, tab, code) in [
            ("--tab", "missing", "not_found: "),
            ("--tabs", "missing", "not_found: "),
            ("--tab", &tab, "denied_by_policy: "),
            ("--tabs", &tab, "denied_by_policy: "),
        ] {
            let (refused, waited) = timed(|| env.fails(&["record", "start", flag, tab]));
            assert!(refused.stderr.starts_with(code), "{flag} {tab}: {}", refused.stderr);
            assert!(waited < AT_ONCE, "the refusal took {waited:?}");
        }
        assert!(!scanner.path("started").exists(), "a refused recording started the plugin scanner");
    }
}

#[test]
fn recordings_write_video_gif_and_traces() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let tab = env.open(&fixture.url("/app"));
    env.json(&["viewport", "set", "--width", "800", "--height", "600", "--tab", &tab]);
    let saved = env.json(&[
        "macro",
        "save",
        "signup",
        "--steps",
        &signup_steps().to_string(),
        "--params",
        r#"{"name":"email","default":"a@b.test"}"#,
    ]);
    assert_eq!(saved["steps"], 5);

    let started = env.json(&["record", "start", "--tab", &tab, "--chrome", "minimal", "--keys"]);
    let recording = started["recording"].as_str().unwrap_or_default().to_owned();
    let format = started["format"].as_str().unwrap_or_default().to_owned();
    assert!(format == "mp4" || (cfg!(target_os = "linux") && format == "webm"), "{started}");
    assert!(started["path"].as_str().is_some_and(|path| path.ends_with(&format!(".{format}"))), "{started}");
    let again = env.fails(&["record", "start", "--tab", &tab]);
    assert!(again.stderr.starts_with("not_actionable: "), "{}", again.stderr);
    env.json(&["caption", "Signing up", "--tab", &tab]);
    std::thread::sleep(Duration::from_millis(800));
    run_macro(&env, "signup", &tab);
    env.json(&["marker", "Submitted", "--tab", &tab]);
    std::thread::sleep(Duration::from_millis(1500));
    let stopped = env.json(&["record", "stop", "--id", &recording]);
    assert_eq!(stopped["format"], json!(format), "{stopped}");
    let played = check_video(&fixture, &env, &stopped, (800, 640));
    assert!(dark_corner(&played), "the address bar is missing: {played}");
    assert!(stopped["frames"].as_u64().unwrap_or(0) >= 3, "{stopped}");
    assert!(stopped["durationMs"].as_u64().unwrap_or(0) >= 1000, "{stopped}");
    assert_eq!(stopped["chapters"][0]["label"], "Submitted");
    let poster = std::fs::read(stopped["poster"].as_str().unwrap_or_default()).expect("poster");
    let poster = fixture.play(&env, "image/jpeg", poster);
    assert_eq!((&poster["width"], &poster["height"]), (&json!(800), &json!(640)), "{poster}");
    assert!(dark_corner(&poster), "the address bar is missing: {poster}");

    let gif = env.json(&["record", "start", "--format", "gif", "--chrome", "window", "--fps", "5", "--tab", &tab]);
    std::thread::sleep(Duration::from_millis(1500));
    let gif_stop = env.json(&["record", "stop", "--id", gif["recording"].as_str().unwrap_or_default()]);
    let gif_bytes = std::fs::read(gif_stop["path"].as_str().unwrap_or_default()).expect("gif file");
    assert!(gif_bytes.starts_with(b"GIF87a") || gif_bytes.starts_with(b"GIF89a"), "not a gif");
    assert!(gif_stop["frames"].as_u64().unwrap_or(0) >= 1, "{gif_stop}");
    let gif_played = fixture.play(&env, "image/gif", gif_bytes);
    assert_eq!((&gif_played["width"], &gif_played["height"]), (&json!(800), &json!(640)), "{gif_played}");
    if cfg!(target_os = "linux") {
        let webm = env.json(&["record", "start", "--format", "webm", "--path", "clip.mp4", "--size", r#"{"width":400}"#, "--tab", &tab]);
        assert!(webm["path"].as_str().is_some_and(|path| path.ends_with("clip.webm")), "{webm}");
        std::thread::sleep(Duration::from_millis(500));
        check_video(&fixture, &env, &env.json(&["record", "stop"]), (400, 300));
    } else {
        let webm = env.fails(&["record", "start", "--format", "webm", "--tab", &tab]);
        assert!(webm.stderr.starts_with("unsupported_on_platform: "), "{}", webm.stderr);
    }
    let none = env.fails(&["record", "stop"]);
    assert!(none.stderr.starts_with("not_found: "), "{}", none.stderr);

    let trace = env.json(&["trace", "start", "--tabs", &tab, "--snapshots"]);
    assert_eq!(trace["trace"], "tr1");
    env.json(&["network", "log", "--tab", &tab]);
    env.json(&["storage", "get", "local", "--tab", &tab]);
    env.fails(&["network", "get", "r999999"]);
    env.json(&["marker", "Mid"]);
    std::thread::sleep(Duration::from_millis(500));
    let traced = env.json(&["trace", "stop"]);
    assert!(traced["steps"].as_u64().unwrap_or(0) >= 4, "{traced}");
    assert_eq!(traced["errors"], 1, "{traced}");
    let html = std::fs::read_to_string(traced["path"].as_str().unwrap_or_default()).expect("trace html");
    assert!(
        html.contains("Trace tr1") && html.contains("network.log") && html.contains("data:image/jpeg;base64,"),
        "trace viewer is incomplete"
    );
    let json_trace: Value = serde_json::from_slice(&std::fs::read(traced["json"].as_str().unwrap_or_default()).expect("trace json"))
        .expect("trace json parses");
    assert_eq!(json_trace["markers"][0]["label"], "Mid");
    assert!(json_trace["steps"][0].get("thumb").is_none());

    let demo = env.json(&["demo", "mode", "--pace", "human"]);
    assert_eq!(demo["pace"], "human");
    let timer = std::time::Instant::now();
    env.json(&["viewport", "set", "--width", "820", "--height", "600", "--tab", &tab]);
    assert!(timer.elapsed() >= Duration::from_millis(600), "demo pacing did not slow the action");
    env.json(&["demo", "mode", "--pace", "fast"]);
}

#[test]
fn macros_recorded_from_actions_replay_with_new_parameters() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let tab = env.open(&fixture.url("/app"));
    save_macro(&env, "signup", signup_steps());
    let started = env.json(&["macro", "record", "start", "learned", "--tab", &tab]);
    assert_eq!(started["tab"], json!(tab));
    let ran = env.json(&["macro", "run", "signup", "--tab", &tab, "--params", r#"{"email":"a@b.test"}"#]);
    assert_eq!(ran["ok"], true, "{ran}");
    let matched: Vec<&str> = ran["runs"][0]["steps"]
        .as_array()
        .map(|steps| steps.iter().filter_map(|step| step["matched"].as_str()).collect())
        .unwrap_or_default();
    assert!(matched.contains(&"label:Email"), "{ran}");
    env.page_text_until(&tab, "#out", "signed up a@b.test pro true");
    std::thread::sleep(Duration::from_millis(500));
    let stopped = env.json(&["macro", "record", "stop"]);
    let yaml = stopped["yaml"].as_str().unwrap_or_default();
    assert!(!yaml.contains("hunter2"), "the password leaked into the macro: {yaml}");
    assert!(yaml.contains("{{email}}") && yaml.contains("vault: "), "{yaml}");
    assert!(entries(&stopped, "params").contains(&json!("email")), "{stopped}");
    assert!(entries(&stopped, "params").contains(&json!("password")), "{stopped}");
    for tool in ["navigate", "fill", "select", "set_checked", "click"] {
        assert!(yaml.contains(&format!("tool: {tool}")), "{tool} missing from {yaml}");
    }

    let listed = env.json(&["macro", "list"]);
    assert!(entries(&listed, "macros").iter().any(|item| item["name"] == "learned"), "{listed}");
    let shown = env.json(&["macro", "list", "--name", "learned"]);
    assert!(shown["yaml"].as_str().is_some_and(|text| text.contains("steps:")), "{shown}");

    let needs = env.fails(&["macro", "run", "learned", "--tab", &tab]);
    assert!(needs.stderr.starts_with("needs_human: "), "{}", needs.stderr);
    let second = env.open(&fixture.url("/"));
    let replay = env.json(&["macro", "run", "learned", "--tab", &second, "--params", r#"{"password":"pw","email":"c@d.test"}"#]);
    assert_eq!(replay["ok"], true, "{replay}");
    env.page_text_until(&second, "#out", "signed up c@d.test pro true");
    env.json(&["macro", "delete", "learned"]);
    let gone = env.fails(&["macro", "list", "--name", "learned"]);
    assert!(gone.stderr.starts_with("not_found: "), "{}", gone.stderr);
}

#[test]
fn watchers_poll_pages_fire_and_persist() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let created = env.json(&[
        "watch",
        "create",
        &fixture.url("/status"),
        "--text",
        "Deployed",
        "--condition",
        "appears",
        "--every",
        "5s",
        "--name",
        "deploy",
    ]);
    let id = created["watcher"].as_str().unwrap_or_default().to_owned();
    assert_eq!(created["everyMs"], 5000);
    let fired = env.until("the watcher to fire", Duration::from_secs(40), || {
        let listed = env.json(&["watch", "list", "--id", &id]);
        (listed["watchers"][0]["fired"] == 1).then_some(listed)
    });
    assert_eq!(fired["watchers"][0]["lastValue"], "Deployed");
    let stored = std::fs::read_to_string(env.data_dir().join("watchers.json")).expect("watchers.json");
    assert!(stored.contains(&id) && stored.contains("Deployed"), "{stored}");

    let tab = env.open(&fixture.url("/app"));
    let live = env.json(&["watch", "create", "--tab", &tab, "--js", "1 + 1", "--mode", "live"]);
    let live_id = live["watcher"].as_str().unwrap_or_default().to_owned();
    env.until("the live watcher", Duration::from_secs(10), || {
        let listed = env.json(&["watch", "list", "--id", &live_id]);
        (listed["watchers"][0]["lastValue"] == "2").then_some(listed)
    });
    let denied = env.fails(&["watch", "create", &fixture.url("/status"), "--text", "x", "--notify", "command", "--command", "rm"]);
    assert!(denied.stderr.starts_with("denied_by_policy: "), "{}", denied.stderr);
    let vague = env.fails(&["watch", "create", &fixture.url("/status")]);
    assert!(vague.stderr.starts_with("not_actionable: "), "{}", vague.stderr);
    let poll_live = env.fails(&["watch", "create", &fixture.url("/status"), "--text", "x", "--mode", "live"]);
    assert!(poll_live.stderr.starts_with("not_actionable: "), "{}", poll_live.stderr);
    env.json(&["watch", "delete", &id]);
    env.json(&["watch", "delete", &live_id]);
    let gone = env.fails(&["watch", "list", "--id", &id]);
    assert!(gone.stderr.starts_with("not_found: "), "{}", gone.stderr);
}

#[test]
fn headless_mode_serves_agents_without_windows() {
    let fixture = Fixture::start();
    let env = Env::launch_with(&["--headless"]);
    let tab = env.open(&fixture.url("/app"));
    let log = env.until("requests in headless mode", Duration::from_secs(20), || {
        let log = env.json(&["network", "log", "--filter", "/api/", "--tab", &tab]);
        (!entries(&log, "entries").is_empty()).then_some(log)
    });
    assert!(!entries(&log, "entries").is_empty());
    let listed = env.json(&["tabs", "list"]);
    assert!(entries(&listed, "tabs").iter().all(|entry| entry["background"] == true), "{listed}");
}

#[test]
fn env_tools_answer_over_mcp() {
    let fixture = Fixture::start();
    let env = Env::launch();
    env.open(&fixture.url("/app"));
    let replies = env.mcp(
        &["--profile", "full"],
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "macro_list", "arguments": {} } }),
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "watch_list", "arguments": {} } }),
        ],
    );
    let names: Vec<&str> =
        replies[1]["result"]["tools"].as_array().expect("tools").iter().filter_map(|tool| tool["name"].as_str()).collect();
    for name in [
        "network_log",
        "api_discover",
        "record_start",
        "macro_run",
        "watch_create",
        "storage_state_export",
        "session_fork",
        "har_export",
        "emulate",
    ] {
        assert!(names.contains(&name), "{name} is not listed: {names:?}");
    }
    assert!(replies[2]["result"]["structuredContent"]["macros"].is_array(), "{}", replies[2]);
    assert!(replies[3]["result"]["structuredContent"]["watchers"].is_array(), "{}", replies[3]);
}

#[test]
fn agent_access_bounds_env_tools_to_their_space() {
    use orbweave_core::{AgentAccess, Section, State, Tab};
    let fixture = Fixture::start();
    let mut state = State::default();
    let main = state.active().id.clone();
    let locked = state.add_space("Locked", "lock");
    let tab = state.open_tab(&locked, Tab::new(fixture.url("/locked")), Section::Today, None, None).expect("seeded tab");
    if let Some(space) = state.space_mut(&locked) {
        space.policy.agent_access = Some(AgentAccess::Off);
        space.active_tab = Some(tab);
    }
    state.active_space = locked.clone();
    let env = Env::launch_seeded(Some(&state), &[]);
    env.until("the locked tab to load", Duration::from_secs(20), || {
        (fixture.locked_hits.load(std::sync::atomic::Ordering::SeqCst) > 0).then_some(json!(true))
    });
    std::thread::sleep(Duration::from_millis(1500));
    let mine = env.json(&["tab", "open", &fixture.url("/"), "--space", &main])["tab"].as_str().unwrap_or_default().to_owned();
    assert_ne!(mine, "t1");

    let direct = env.fails(&["network", "log", "--tab", "t1"]);
    assert!(direct.stderr.starts_with("denied_by_policy: "), "{}", direct.stderr);
    let everything = env.json(&["network", "log", "--tab", &mine, "--all", "--limit", "1000"]);
    assert!(!entries(&everything, "entries").iter().any(|entry| entry["tab"] == "t1"), "the off Space leaked: {everything}");
    let first = env.fails(&["network", "get", "r1"]);
    assert!(first.stderr.starts_with("not_found: ") || first.stderr.starts_with("denied_by_policy: "), "{}", first.stderr);
    let discovered = env.json(&["api", "discover", "--tab", &mine, "--all"]);
    assert!(
        !entries(&discovered, "endpoints").iter().any(|endpoint| endpoint["example"].as_str().unwrap_or_default().contains("/9")),
        "{discovered}"
    );

    let capture = env.fails(&["network", "capture", "--tab", "t1", "--space", &main, "--bodies"]);
    assert!(capture.stderr.starts_with("denied_by_policy: "), "{}", capture.stderr);
    let record = env.fails(&["record", "start", "--tabs", "t1", "--tab", &mine]);
    assert!(record.stderr.starts_with("denied_by_policy: "), "{}", record.stderr);
    let watch = env.fails(&["watch", "create", "--tab", "t1", "--space", &main, "--text", "Locked"]);
    assert!(watch.stderr.starts_with("denied_by_policy: "), "{}", watch.stderr);
}

#[test]
fn macros_replay_any_tool_from_the_run_step_language() {
    let fixture = Fixture::start();
    let env = Env::launch();
    let tab = env.open(&fixture.url("/"));
    save_macro(
        &env,
        "look",
        json!([
            { "tool": "navigate", "url": fixture.url("/app") },
            { "tool": "wait_for", "text": "Env fixture" },
            { "tool": "text" },
            { "tool": "navigate", "url": fixture.url("/") },
            { "tool": "find", "query": "Env home" },
        ]),
    );
    let ran = run_macro(&env, "look", &tab);
    let steps = ran["runs"][0]["steps"].as_array().cloned().unwrap_or_default();
    assert_eq!(steps.len(), 5, "{ran}");
    assert!(steps.iter().all(|step| step["ok"] == true), "{ran}");
    let refused = env.fails(&["macro", "save", "bad", "--steps", r#"[{"tool":"no_such_tool"}]"#]);
    assert!(refused.stderr.contains("no_such_tool is not a tool a macro step can run"), "{}", refused.stderr);
}
