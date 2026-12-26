mod page;
mod support;

use orbweave::catalogue::{Catalogue, Slice};
use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use page::{App, EMAIL, PASSWORD, Pages, TOTP_SECRET, first_ref, initialize};
use serde_json::{Value, json};

#[test]
fn the_page_slice_is_part_of_the_catalogue() {
    let catalogue = Catalogue::load();
    assert!(catalogue.owners.values().all(|slice| Slice::ALL.contains(slice)));
    assert_eq!(Slice::Page.name(), "page");
    assert_eq!(catalogue.owners.values().filter(|slice| **slice == Slice::Page).count(), 85);
}

#[test]
fn reading_snapshots_find_markdown_and_captures() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/signup"));
    let snapshot = app.json(&["snapshot", "--tab", &tab]);
    let text = snapshot["text"].as_str().expect("snapshot text");
    assert!(text.starts_with(&format!("page {tab} ")), "{text}");
    assert!(text.contains("textbox \"Full name\" @e"), "{text}");
    let found = app.json(&["find", "Create account", "--tab", &tab]);
    let button = first_ref(&found);
    assert!(button.starts_with("@e"), "{found}");
    let markdown = app.json(&["markdown", "--tab", &tab]);
    assert!(markdown["markdown"].as_str().unwrap_or_default().contains("# Create account"), "{markdown}");
    let info = app.json(&["page", "info", "--tab", &tab]);
    assert_eq!(info["title"], json!("Sign up"));

    let jpeg = app.file("shot.jpg");
    let shot = app.json(&["screenshot", "--tab", &tab, "--output", jpeg.to_str().unwrap()]);
    assert_eq!(shot["format"], json!("jpeg"));
    assert!(shot["width"].as_u64().unwrap_or(0) > 100, "{shot}");
    assert_eq!(&std::fs::read(&jpeg).expect("jpeg")[..2], &[0xFF, 0xD8]);
    let png = app.file("button.png");
    let element = app.json(&["screenshot", "--tab", &tab, "--target", &button, "--output", png.to_str().unwrap()]);
    assert!(element["width"].as_u64().unwrap_or(0) < shot["width"].as_u64().unwrap_or(0), "{element}");
    assert_eq!(&std::fs::read(&png).expect("png")[..4], &[0x89, b'P', b'N', b'G']);
    assert_eq!(element["format"], json!("png"));
    app.json(&["screenshot", "--tab", &tab, "--format", "jpeg", "--output", png.to_str().unwrap()]);
    assert_eq!(&std::fs::read(&png).expect("jpeg")[..2], &[0xFF, 0xD8], "a format that is asked for wins over the name");
    let pdf = app.file("page.pdf");
    let printed = app.json(&["pdf", "--tab", &tab, "--path", pdf.to_str().unwrap()]);
    assert!(printed["pages"].as_u64().unwrap_or(0) >= 1, "{printed}");
    assert_eq!(&std::fs::read(&pdf).expect("pdf")[..4], b"%PDF");

    let archive = app.file("page.archive");
    let (format, other) = if cfg!(target_os = "macos") { ("webarchive", "mhtml") } else { ("mhtml", "webarchive") };
    let archived = app.json(&["archive", "page", "--tab", &tab, "--path", archive.to_str().unwrap()]);
    assert_eq!(archived["bytes"].as_u64(), std::fs::metadata(&archive).ok().map(|file| file.len()), "{archived}");
    app.json(&["archive", "page", "--tab", &tab, "--format", format, "--path", archive.to_str().unwrap()]);
    let refused = app.cli(&["archive", "page", "--tab", &tab, "--format", other, "--path", archive.to_str().unwrap()]);
    assert!(refused.stderr.starts_with("unsupported_on_platform: "), "{}", refused.stderr);
    let inspector = app.cli(&["devtools", "open", &tab]);
    assert!(inspector.stderr.starts_with("unsupported_on_platform: the inspector needs a visible window"), "{}", inspector.stderr);

    let framed = app.open(&pages.url("/frames"));
    app.wait_text(&framed, "Outer text");
    let frames = app.json(&["frames", "list", "--tab", &framed]);
    assert!(frames.to_string().contains("/inner"), "{frames}");
}

#[test]
fn playing_videos_offer_picture_in_picture() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/signup"));
    let offered = app.eval(
        &tab,
        "if (!document.pictureInPictureEnabled) return false;
         const canvas = document.createElement('canvas');
         const pen = canvas.getContext('2d');
         setInterval(() => pen.fillRect(0, 0, Math.random() * 300, 100), 50);
         const video = document.createElement('video');
         video.muted = true;
         video.srcObject = canvas.captureStream(20);
         document.body.append(video);
         await video.play();
         return video.webkitSupportsPresentationMode?.('picture-in-picture') ?? typeof video.requestPictureInPicture === 'function';",
    );
    assert_eq!(offered, json!(!cfg!(target_os = "linux")));
}

#[test]
fn forms_fill_select_check_and_submit_in_one_call() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/signup"));
    let described = app.json(&["form", "describe", "--tab", &tab]);
    let fields = described["form"]["fields"].as_array().expect("fields");
    assert!(fields.len() >= 4, "{described}");
    let values = json!({ "Full name": "Ada Lovelace", "email": EMAIL, "Country": "India", "Accept the terms": "yes" }).to_string();
    let filled = app.json(&["form", "fill", "--tab", &tab, "--values", &values, "--submit"]);
    let statuses: Vec<&str> =
        filled["result"]["fields"].as_array().expect("fields").iter().filter_map(|field| field["status"].as_str()).collect();
    assert!(statuses.iter().all(|status| *status == "filled" || *status == "unchanged"), "{filled}");
    app.wait_text(&tab, "Thanks Ada Lovelace");
    let body = app.eval(&tab, "document.body.innerText");
    assert!(body.as_str().unwrap_or_default().contains("Country in terms on"), "{body}");
}

#[test]
#[cfg_attr(target_os = "linux", ignore = "GTK 4 cannot synthesize trusted input events")]
fn interactions_click_type_select_check_and_wait_on_dynamic_content() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/dynamic"));
    let clicked = app.json(&["click", "role:button \"Load more\"", "--tab", &tab]);
    assert_eq!(clicked["action"], json!("click"));
    app.wait_text(&tab, "Loaded item 3");
    app.json(&["wait", "for", "--target", "css:#spinner", "--state", "hidden", "--tab", &tab]);
    app.wait_text(&tab, "Ready now");

    app.json(&["type", "usb hub", "--target", "label:Search", "--tab", &tab]);
    app.json(&["press", "Enter", "--target", "label:Search", "--tab", &tab]);
    assert_eq!(app.eval(&tab, "document.getElementById('out').textContent"), json!("searched usb hub"));
    app.json(&["select", "label:Size", "--values", "L", "--tab", &tab]);
    assert_eq!(app.eval(&tab, "document.getElementById('out').textContent"), json!("size L"));
    app.json(&["set", "checked", "label:Newsletter", "--tab", &tab]);
    assert_eq!(app.eval(&tab, "document.getElementById('out').textContent"), json!("news true"));
    app.json(&["hover", "role:button \"Trusted check\"", "--tab", &tab]);
    app.json(&["scroll", "--direction", "down", "--tab", &tab]);
    let native = app.json(&["click", "role:button \"Trusted check\"", "--input", "native", "--tab", &tab]);
    assert_eq!(native["input"], json!("native"));
    let trusted = app.json(&["wait", "for", "--js", "document.getElementById('out').textContent === 'trusted true'", "--tab", &tab]);
    assert_eq!(trusted["result"]["index"], json!(0));
    let any =
        app.json(&["wait", "any", "--tab", &tab, "--conditions", "{\"text\":\"never shown\"}", "--conditions", "{\"text\":\"Ready now\"}"]);
    assert_eq!(any["result"]["index"], json!(1));
    let missing = app.cli(&["click", "role:button \"Nope\"", "--tab", &tab, "--timeout", "500"]);
    assert_eq!(missing.status, Some(1), "{}", missing.stderr);
    assert!(missing.stderr.starts_with("not_found: "), "{}", missing.stderr);
}

#[test]
fn dialogs_follow_the_tab_policy_and_can_be_answered() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/dialogs"));
    let out = "document.getElementById('out').textContent";
    app.json(&["click", "role:button \"Save\"", "--tab", &tab]);
    assert_eq!(app.eval(&tab, out), json!("alerted"));
    let asked = app.json(&["click", "role:button \"Delete\"", "--tab", &tab]);
    assert!(asked.to_string().contains("Delete 3 items?"), "{asked}");
    let blocked = app.cli(&["snapshot", "--tab", &tab]);
    assert!(blocked.stderr.starts_with("dialog_open: "), "{}", blocked.stderr);
    let handled = app.json(&["dialog", "handle", "dismiss", "--tab", &tab]);
    assert_eq!(handled["kind"], json!("confirm"));
    assert_eq!(app.eval(&tab, out), json!("cancelled"));
    app.json(&["dialog", "policy", "--confirm", "accept", "--prompt", "accept", "--prompt-text", "Ada", "--tab", &tab]);
    app.json(&["click", "role:button \"Delete\"", "--tab", &tab]);
    assert_eq!(app.eval(&tab, out), json!("confirmed"));
    app.json(&["click", "role:button \"Rename\"", "--tab", &tab]);
    assert_eq!(app.eval(&tab, out), json!("name Ada"));
}

#[test]
fn uploads_reach_file_inputs_without_a_panel() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/upload"));
    let cv = app.file("cv.txt");
    std::fs::write(&cv, b"twelve bytes").expect("write upload");
    app.json(&["upload", "label:Attachment", "--files", cv.to_str().unwrap(), "--tab", &tab]);
    assert_eq!(app.eval(&tab, "document.getElementById('out').textContent"), json!("cv.txt:12"));
    let relative = app.cli(&["upload", "label:Attachment", "--files", "/definitely/missing.txt", "--tab", &tab]);
    assert_eq!(relative.status, Some(1), "{}", relative.stderr);
}

fn vault_settings(pages: &Pages) -> Value {
    json!({
        "agents": { "confirm_sensitive": false },
        "page": { "vault": [
            { "id": "acme", "origin": pages.origin(), "username": EMAIL, "totp": true },
            { "id": "stale", "origin": pages.origin(), "username": EMAIL, "totp": false }
        ] }
    })
}

#[test]
fn auth_login_signs_in_with_the_vault_and_totp_without_leaking_secrets() {
    let pages = Pages::start();
    let seed = json!({ "acme:password": PASSWORD, "acme:totp": TOTP_SECRET, "stale:password": "old-password" });
    let app = App::launch_with(vault_settings(&pages), Some(seed));
    let listed = app.json(&["vault", "list"]);
    assert_eq!(listed["entries"].as_array().map(Vec::len), Some(2), "{listed}");
    assert!(!listed.to_string().contains(PASSWORD));

    let tab = app.open(&pages.url("/login"));
    let status = app.json(&["auth", "status", "--tab", &tab]);
    assert_eq!(status["state"], json!("signed_out"));
    let wrong = app.json(&["auth", "login", "--credential", "stale", "--tab", &tab]);
    assert_eq!(wrong["result"]["state"], json!("wrong_credentials"), "{wrong}");
    let login = app.json(&["auth", "login", "--credential", "acme", "--tab", &tab]);
    assert_eq!(login["result"]["state"], json!("logged_in"), "{login}");
    app.wait_text(&tab, "Welcome Ada");
    assert_eq!(app.json(&["auth", "status", "--tab", &tab])["state"], json!("signed_in"));

    let again = app.open(&pages.url("/login"));
    let reference = app.json(&["fill", "label:Password", "vault:acme/password", "--tab", &again]);
    assert!(!reference.to_string().contains(PASSWORD), "{reference}");
    let read_back = person(&app, "evaluate", json!({ "tab": again, "js": "document.querySelector('input[type=password]').value" }));
    assert_eq!(read_back["value"], json!("[vault:acme/password]"));
    let refused = app.json(&["form", "fill", "--tab", &again, "--values", &json!({ "Password": "typed-secret" }).to_string()]);
    assert!(refused.to_string().contains("use_vault"), "{refused}");
}

#[test]
fn one_time_codes_and_secrets_stay_away_from_other_origins() {
    let pages = Pages::start();
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": { "vault": [{ "id": "elsewhere", "origin": "http://127.0.0.1:1", "username": EMAIL, "totp": true }] }
    });
    let seed = json!({ "elsewhere:password": PASSWORD, "elsewhere:totp": TOTP_SECRET });
    let app = App::launch_with(settings, Some(seed));
    let tab = app.open(&pages.url("/otp"));
    let login = app.json(&["auth", "login", "--credential", "elsewhere", "--tab", &tab]);
    assert_eq!(login["result"]["state"], json!("needs_human"), "{login}");
    assert_eq!(app.eval(&tab, "document.querySelector('input[name=code]').value"), json!(""));
    let form = app.open(&pages.url("/login"));
    let refused = app.cli(&["vault", "fill", "label:Password", "--credential", "elsewhere", "--tab", &form]);
    assert!(refused.stderr.starts_with("denied_by_policy: "), "{}", refused.stderr);
    assert_eq!(app.eval(&form, "document.querySelector('input[type=password]').value"), json!(""));
}

#[test]
fn navigation_headers_and_http_auth_reach_the_server() {
    let pages = Pages::start();
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": { "vault": [
            { "id": "staff", "origin": pages.origin(), "username": EMAIL, "totp": false },
            { "id": "stale", "origin": pages.origin(), "username": EMAIL, "totp": false }
        ] }
    });
    let seed = json!({ "staff:password": PASSWORD, "stale:password": "old-password" });
    let app = App::launch_with(settings, Some(seed));
    let locked = app.open(&pages.url("/login"));
    app.json(&["navigate", &pages.url("/staff"), "--tab", &locked]);
    assert_eq!(app.json(&["page", "info", "--tab", &locked])["title"], json!("Locked"));

    let stale = app.open(&pages.url("/login"));
    app.json(&["http", "auth", "--credential", "stale", "--tab", &stale]);
    app.json(&["navigate", &pages.url("/staff"), "--tab", &stale]);
    assert_eq!(app.json(&["page", "info", "--tab", &stale])["title"], json!("Locked"));

    let sent = app.open(&pages.url("/login"));
    let headers = json!({ "X-Trace": "t-42" }).to_string();
    app.json(&["navigate", &pages.url("/headers"), "--headers", &headers, "--referrer", "http://ref.test/start", "--tab", &sent]);
    let shown = app.json(&["text", "--tab", &sent]).to_string();
    assert!(shown.contains("trace t-42") && shown.contains("referer http://ref.test/"), "{shown}");

    let tab = app.open(&pages.url("/login"));
    let armed = app.json(&["http", "auth", "--credential", "staff", "--tab", &tab]);
    assert_eq!(armed["ok"], json!(true), "{armed}");
    app.json(&["navigate", &pages.url("/staff"), "--tab", &tab]);
    app.wait_text(&tab, "Staff area");
    let text = app.json(&["text", "--tab", &tab]);
    assert!(!text.to_string().contains(PASSWORD), "{text}");
}

#[test]
fn sensitive_work_hidden_behind_other_tools_still_needs_approval() {
    let pages = Pages::start();
    let settings = json!({
        "agents": { "confirm_sensitive": true },
        "page": {
            "page_world_eval": true,
            "vault": [{ "id": "acme", "origin": pages.origin(), "username": EMAIL, "totp": false }]
        }
    });
    let app = App::launch_with(settings, Some(json!({ "acme:password": PASSWORD })));
    let form = app.open(&pages.url("/login"));
    let values = json!({ "Password": "vault:acme/password" }).to_string();
    let filled = app.cli(&["form", "fill", "--tab", &form, "--values", &values]);
    assert!(filled.stderr.starts_with("approval_required: "), "{}", filled.stderr);
    let typed = person(&app, "evaluate", json!({ "tab": form, "js": "document.querySelector('input[type=password]').value" }));
    assert_eq!(typed["value"], json!(""));
    let page_world = app.cli(&["evaluate", "document.title", "--world", "page", "--tab", &form]);
    assert!(page_world.stderr.starts_with("approval_required: "), "{}", page_world.stderr);
    let upload = app.open(&pages.url("/upload"));
    let file = app.file("notes.txt");
    std::fs::write(&file, b"private").expect("write file");
    let pasted = app.cli(&["paste", "label:Attachment", "--files", file.to_str().unwrap(), "--tab", &upload]);
    assert!(pasted.stderr.starts_with("approval_required: "), "{}", pasted.stderr);
    let stepped = app.json(&[
        "run",
        "--tab",
        &form,
        "--steps",
        &json!({ "tool": "fill", "target": "label:Password", "value": "vault:acme/password" }).to_string(),
    ]);
    assert!(stepped.to_string().contains("approval_required"), "{stepped}");
}

fn spaces_state(pages: &Pages) -> Value {
    let tab = |id: &str, path: &str, title: &str| json!({ "type": "tab", "id": id, "url": pages.url(path), "title": title, "created_ms": 1, "last_active_ms": 1 });
    json!({
        "version": 1,
        "active_space": "home",
        "spaces": [
            { "id": "home", "name": "Home", "store_key": "5f1c2a9e7b3d4c60a1e2f3b4c5d6e7f8", "today": [tab("t1", "/signup", "Sign up")], "active_tab": "t1" },
            { "id": "bank", "name": "Bank", "store_key": "9a8b7c6d5e4f40312a2b3c4d5e6f7081", "agent_access": "off", "today": [tab("t2", "/list", "Bank statement")] }
        ]
    })
}

#[test]
fn spaces_with_agent_access_off_stay_invisible_and_scripts_skip_user_tabs() {
    let pages = Pages::start();
    let app = App::launch_full(page::default_settings(), None, Some(spaces_state(&pages)));
    let listed = app.json(&["tabs", "list"]);
    assert!(listed.to_string().contains("Sign up"), "{listed}");
    assert!(!listed.to_string().contains("Bank statement"), "{listed}");
    let found = app.json(&["tab", "find", "--title", "^bank"]);
    assert_eq!(found["tabs"], json!([]), "{found}");
    let signup = app.json(&["tab", "find", "--title", "^sign\\s+up$"]);
    assert_eq!(signup["tabs"].as_array().map(Vec::len), Some(1), "{signup}");
    let info = app.json(&["session", "info"]);
    let spaces: Vec<&str> = info["spaces"].as_array().expect("spaces").iter().filter_map(|space| space["name"].as_str()).collect();
    assert_eq!(spaces, vec!["Home"], "{info}");
    assert_eq!(info["spaces"][0]["access"], json!("full"));
    let resolved = app.json(&["space", "resolve", &pages.url("/list")]);
    assert!(!resolved.to_string().contains("Bank"), "{resolved}");
    let user_tab = listed["tabs"][0]["tab"].as_str().expect("user tab").to_owned();
    let user_live = listed["tabs"][0]["sleeping"] == json!(false);

    let agent_tab = app.open(&pages.url("/dynamic"));
    let script =
        app.json(&["init", "script", "--js", "document.documentElement.dataset.mark = 'set'", "--scope", "space", "--tab", &agent_tab]);
    assert_eq!(script["applied"], json!(1), "{script} user tab live: {user_live}");
    let denied = app.cli(&["snapshot", "--tab", &user_tab]);
    assert!(denied.stderr.starts_with("denied_by_policy: "), "{}", denied.stderr);
}

#[test]
fn parallel_runs_steps_across_many_background_tabs_at_once() {
    let pages = Pages::start();
    let app = App::launch();
    let mut args: Vec<String> = vec!["parallel".into()];
    for n in 1..=8 {
        args.push("--urls".into());
        args.push(pages.url(&format!("/item/{n}")));
    }
    args.extend(["--steps".into(), "{\"tool\":\"page.info\"}".into(), "--concurrency".into(), "4".into()]);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = app.json(&words);
    let results = result["results"].as_array().expect("results");
    assert_eq!(results.len(), 8);
    for (index, item) in results.iter().enumerate() {
        assert_eq!(item["ok"], json!(true), "{item}");
        assert_eq!(item["result"]["title"], json!(format!("Item {}", index + 1)), "{item}");
        assert_eq!(item["closed"], json!(true));
    }
    assert!(pages.peak.load(std::sync::atomic::Ordering::SeqCst) >= 2, "tabs did not load concurrently");
    let mine = app.json(&["tabs", "list", "--scope", "mine"]);
    assert!(!mine.to_string().contains("/item/"), "{mine}");

    let list = app.open(&pages.url("/list"));
    let mapped = app.json(&["map", "--list", "css:.result", "--steps", "{\"tool\":\"text\",\"target\":\"$item\"}", "--tab", &list]);
    let texts: Vec<String> = mapped["results"]
        .as_array()
        .expect("results")
        .iter()
        .map(|item| item["result"]["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(texts.len(), 5, "{mapped}");
    assert!(texts[0].contains("Result 1"), "{texts:?}");
    let together = app.json(&[
        "map",
        "--list",
        "css:.result",
        "--steps",
        "{\"tool\":\"text\",\"target\":\"$item\"}",
        "--concurrency",
        "3",
        "--tab",
        &list,
    ]);
    let again: Vec<String> = together["results"]
        .as_array()
        .expect("results")
        .iter()
        .map(|item| item["result"]["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(again, texts, "{together}");
}

#[test]
fn run_batches_steps_and_console_and_eval_report_page_state() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/signup"));
    let steps = [
        json!({ "tool": "fill", "target": "label:Full name", "value": "Grace" }),
        json!({ "tool": "find", "query": "Create account", "as": "button" }),
        json!({ "tool": "evaluate", "js": "document.querySelector('input[name=name]').value" }),
    ];
    let mut words: Vec<String> = vec!["run".into(), "--tab".into(), tab.clone()];
    for step in &steps {
        words.push("--steps".into());
        words.push(step.to_string());
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ran = app.json(&words);
    assert_eq!(ran["completed"], json!(3), "{ran}");
    assert_eq!(ran["result"]["value"], json!("Grace"));
    let text = app.text(&words[..words.len()]);
    assert!(text.lines().next().unwrap_or_default().starts_with("1 ok fill"), "{text}");

    let console = app.open(&pages.url("/console"));
    app.wait_text(&console, "Console");
    app.reads(&["console", "read", "--levels", "error", "--tab", &console], "boom happened");
    app.reads(&["errors", "read", "--tab", &console], "kaboom");
    assert_eq!(app.eval(&console, "1 + 2"), json!(3));
    let denied = app.cli(&["evaluate", "document.title", "--world", "page", "--tab", &console]);
    assert!(denied.stderr.starts_with("denied_by_policy: "), "{}", denied.stderr);
}

#[test]
fn mcp_screenshots_come_back_as_image_content() {
    let pages = Pages::start();
    let app = App::launch();
    let mut requests = initialize();
    requests.push(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "tab_open", "arguments": { "url": pages.url("/dynamic") } } }));
    requests.push(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "screenshot", "arguments": {} } }));
    requests.push(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "snapshot", "arguments": {} } }));
    let replies = app.mcp(&requests);
    assert!(replies[1].to_string().contains("Dynamic"), "{}", replies[1]);
    let content = replies[2]["result"]["content"].as_array().expect("content");
    let image = content.iter().find(|item| item["type"] == json!("image")).unwrap_or_else(|| panic!("no image in {}", replies[2]));
    assert_eq!(image["mimeType"], json!("image/jpeg"));
    assert!(image["data"].as_str().unwrap_or_default().len() > 1000);
    assert!(replies[3].to_string().contains("Load more"), "{}", replies[3]);
}

fn person(app: &App, id: &str, args: Value) -> Value {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let mut connection = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("connect to the browser");
    connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} failed to send: {error}"))["ok"].clone()
}

#[test]
fn a_password_does_not_follow_a_tab_to_another_site() {
    let pages = Pages::start();
    let app = App::launch();
    let tab = app.open(&pages.url("/login"));
    let elsewhere = json!({ "top": "https://bank.test", "origin": "https://bank.test" });
    let request = json!({ "op": "fill", "args": { "target": "css:input[type=password]", "value": "pw-9911", "expect": elsewhere } });
    let script = format!("try {{ await __orbweave.run({request}); return 'filled' }} catch (error) {{ return error.code }}");
    assert_eq!(app.eval(&tab, &script), json!("detached"));
    assert_eq!(app.eval(&tab, "document.querySelector('input[type=password]').value"), json!(""));
}

const SPELLED: &str = "[...document.querySelector('input[type=password]').value].join(' ')";

fn vault_app(pages: &Pages) -> App {
    App::launch_with(vault_settings(pages), Some(json!({ "acme:password": PASSWORD })))
}

#[test]
fn an_agent_cannot_spell_out_a_filled_password() {
    let pages = Pages::start();
    let app = vault_app(&pages);
    let tab = app.open(&pages.url("/login"));
    let other = app.open(&pages.url("/login"));
    app.json(&["fill", "label:Password", "vault:acme/password", "--tab", &tab]);
    for (words, place) in [(["evaluate", SPELLED].as_slice(), &tab), (&["evaluate", "1"], &other), (&["wait", "for", "--js", "true"], &tab)]
    {
        let run = app.cli(&[words, &["--tab", place]].concat());
        assert!(run.stderr.starts_with("denied_by_policy: "), "{words:?}: {} {}", run.stdout, run.stderr);
    }
    app.json(&["navigate", &pages.url("/login"), "--tab", &tab]);
    assert_eq!(app.eval(&tab, SPELLED), json!(""));
    let prepared = app.cli(&["fill", "label:Password", "vault:acme/password", "--tab", &tab]);
    assert!(prepared.stderr.starts_with("not_actionable: "), "{} {}", prepared.stdout, prepared.stderr);
}

#[test]
fn a_password_shown_by_the_page_stays_masked_in_pictures() {
    let pages = Pages::start();
    let app = vault_app(&pages);
    let tab = app.open(&pages.url("/login"));
    app.json(&["fill", "label:Password", "vault:acme/password", "--tab", &tab]);
    let js = "const el = document.querySelector('input[type=password]'); el.type = 'text'; return getComputedStyle(el).webkitTextSecurity";
    let shown = person(&app, "evaluate", json!({ "tab": tab, "js": js }));
    assert_eq!(shown["value"], json!("disc"), "{shown}");
}
