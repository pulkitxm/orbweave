mod browse;
mod page;
mod support;
#[path = "support/webauthn.rs"]
mod webauthn;

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use browse::eventually;
use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use orbweave_sys::base64::{decode, encode, encode_url};
use orbweave_sys::sign::der::p256_public_key_info;
use page::App;
use serde_json::{Value, json};
use support::TempDir;
use webauthn::{Account, Site};

const USER: &[u8] = b"user-ada-1";

const PAGE: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>Passkeys</title></head><body>
<h1>Passkeys</h1><button id="register">Register</button><button id="sign-in">Sign in</button><p id="out">idle</p>
<script>
const out = document.getElementById("out");
const bytes = (text) => Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (char) => char.charCodeAt(0));
const call = async (path, body) => (await fetch(path + "?value=" + encodeURIComponent(JSON.stringify(body || {})))).json();
async function run(work) {
  out.textContent = "working";
  try {
    out.textContent = await work();
  } catch (error) {
    out.textContent = "failed " + error.name;
  }
}
async function register(extra) {
  const { challenge, user } = await call("/challenge");
  const made = await navigator.credentials.create({ publicKey: Object.assign({
    challenge: bytes(challenge), rp: { name: "Fixture" }, user: { id: bytes(user), name: "ada@example.com", displayName: "Ada" },
    pubKeyCredParams: [{ type: "public-key", alg: -7 }], extensions: { credProps: true },
  }, extra) });
  if (!(made instanceof PublicKeyCredential) || !(made.response instanceof AuthenticatorAttestationResponse)) return "wrong types";
  if (made.getClientExtensionResults().credProps.rk !== true || new Uint8Array(made.rawId).length !== 32) return "wrong members";
  const json = made.toJSON();
  return call("/registered", Object.assign({ id: json.id }, json.response));
}
async function signIn(extra) {
  const { challenge } = await call("/challenge");
  const made = await navigator.credentials.get({ publicKey: Object.assign({ challenge: bytes(challenge), rpId: location.hostname }, extra) });
  if (!(made instanceof PublicKeyCredential) || !(made.response instanceof AuthenticatorAssertionResponse)) return "wrong types";
  const json = made.toJSON();
  return call("/signed-in", Object.assign({ id: json.id }, json.response));
}
document.getElementById("register").onclick = () => run(() => register());
document.getElementById("sign-in").onclick = () => run(() => signIn());
</script></body></html>"#;

#[derive(Default)]
struct Accounts {
    origin: String,
    challenge: Vec<u8>,
    account: Option<Account>,
}

impl Accounts {
    fn registered(&mut self, value: &Value) -> Result<String, String> {
        let origin = self.origin.clone();
        let account = Site { rp: "localhost", origin: &origin }.registered(value, &self.challenge, USER)?;
        self.account = Some(account);
        Ok("registered".into())
    }

    fn signed_in(&mut self, value: &Value) -> Result<String, String> {
        let origin = self.origin.clone();
        let account = self.account.as_mut().ok_or("nobody registered")?;
        Site { rp: "localhost", origin: &origin }.signed_in(value, &self.challenge, account, &openssl_accepts)?;
        Ok(format!("signed in {}", account.count))
    }
}

fn openssl_accepts(public: &[u8; 65], message: &[u8], signature: &[u8]) -> bool {
    let folder = TempDir::new("openssl");
    let file = |name: &str, bytes: &[u8]| {
        let path = folder.path().join(name);
        std::fs::write(&path, bytes).expect("write a file for openssl");
        path
    };
    let pem = format!("-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n", encode(&p256_public_key_info(public)));
    let (key, signature, message) = (file("key.pem", pem.as_bytes()), file("signature", signature), file("message", message));
    let output = Command::new("openssl")
        .args(["dgst", "-sha256", "-verify"])
        .arg(key)
        .arg("-signature")
        .arg(signature)
        .arg(message)
        .output()
        .expect("the openssl command checks signatures in this test");
    output.status.success()
}

struct Fixture {
    server: Server,
    accounts: Arc<Mutex<Accounts>>,
}

impl Fixture {
    fn start() -> Fixture {
        let accounts = Arc::new(Mutex::new(Accounts::default()));
        let answer = |ex: &mut Exchange<'_>, value: Value| {
            ex.respond(Response::new(200).header("Content-Type", "application/json").body(value.to_string().into_bytes()))
        };
        let (challenges, made, used) = (Arc::clone(&accounts), Arc::clone(&accounts), Arc::clone(&accounts));
        let result = |outcome: Result<String, String>| json!(outcome.unwrap_or_else(|error| format!("refused: {error}")));
        let parsed = |req: &Request| serde_json::from_str::<Value>(&req.query_param("value").unwrap_or_default()).unwrap_or_default();
        let router = Router::new()
            .get("/", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(PAGE.as_bytes().to_vec()))
            })
            .get("/challenge", move |_req: Request, ex: &mut Exchange<'_>| {
                let mut challenge = vec![0u8; 32];
                orbweave_sys::random_bytes(&mut challenge);
                let reply = json!({ "challenge": encode_url(&challenge), "user": encode_url(USER) });
                challenges.lock().expect("accounts").challenge = challenge;
                answer(ex, reply)
            })
            .get("/registered", move |req: Request, ex: &mut Exchange<'_>| {
                let outcome = made.lock().expect("accounts").registered(&parsed(&req));
                answer(ex, result(outcome))
            })
            .get("/signed-in", move |req: Request, ex: &mut Exchange<'_>| {
                let outcome = used.lock().expect("accounts").signed_in(&parsed(&req));
                answer(ex, result(outcome))
            });
        let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the passkey fixture starts");
        let fixture = Fixture { server, accounts };
        fixture.accounts.lock().expect("accounts").origin = fixture.origin("localhost");
        fixture
    }

    fn asked(&self) -> bool {
        !self.accounts.lock().expect("accounts").challenge.is_empty()
    }

    fn origin(&self, host: &str) -> String {
        format!("http://{host}:{}", self.server.local_addr().port())
    }

    fn url(&self) -> String {
        self.origin("localhost") + "/"
    }
}

fn launch(confirm: bool) -> App {
    App::launch_with(json!({ "agents": { "confirm_sensitive": confirm } }), Some(json!({})))
}

fn person(app: &App, id: &str, args: Value) -> Value {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let mut connection = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("connect to the browser");
    connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} failed to send: {error}"))
}

fn arm(app: &App, action: &str, rp: &str, tab: &str) -> support::Run {
    app.cli(&["passkey", "agent", action, "--rp", rp, "--tab", tab])
}

fn armed(app: &App, action: &str, tab: &str) {
    let run = arm(app, action, "localhost", tab);
    assert!(run.ok(), "{}", run.stderr);
}

fn outcome(app: &App, tab: &str) -> String {
    eventually("the ceremony to end", || {
        let text = app.eval(tab, "document.getElementById('out').textContent").as_str().unwrap_or_default().to_owned();
        (text != "working" && text != "idle").then_some(text)
    })
}

fn press(app: &App, tab: &str, button: &str) -> String {
    app.text(&["click", &format!("css:#{button}"), "--tab", tab]);
    outcome(app, tab)
}

fn passkeys(app: &App) -> Vec<Value> {
    let listed = person(app, "vault.list", json!({}))["ok"]["entries"].as_array().cloned().expect("entries");
    listed.into_iter().filter(|entry| entry["passkey"] == json!(true)).collect()
}

fn vault_file(app: &App) -> Value {
    serde_json::from_slice(&std::fs::read(app.file("vault.json")).expect("the test vault")).expect("the test vault is JSON")
}

fn files_under(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .flat_map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => files_under(&entry.path()),
            Ok(kind) if kind.is_file() => vec![entry.path()],
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn an_agent_registers_signs_in_and_a_person_removes_the_passkey() {
    let site = Fixture::start();
    let app = launch(false);
    let tab = app.open(&site.url());
    let early = arm(&app, "use", "localhost", &tab);
    assert!(!early.ok() && early.stderr.contains("not_found"), "{}", early.stderr);

    armed(&app, "register", &tab);
    assert_eq!(press(&app, &tab, "register"), "registered");
    armed(&app, "use", &tab);
    assert_eq!(press(&app, &tab, "sign-in"), "signed in 1");
    armed(&app, "use", &tab);
    app.text(&["navigate", &site.url(), "--tab", &tab]);
    assert_eq!(press(&app, &tab, "sign-in"), "signed in 2");

    let listed = passkeys(&app);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((&listed[0]["origin"], &listed[0]["username"]), (&json!("https://localhost"), &json!("ada@example.com")));
    assert!(listed[0]["lastUsedMs"].is_i64());
    let id = listed[0]["id"].as_str().expect("an id").to_owned();
    let secret = vault_file(&app)[format!("{id}:passkey")].as_str().expect("a stored passkey").to_owned();
    let stored: Value = serde_json::from_str(&secret).expect("the stored passkey is JSON");
    let key = stored["key"].as_str().expect("a key").to_owned();
    let scalar = decode(&key).expect("base64")[65..].to_vec();
    let hex: String = scalar.iter().map(|byte| format!("{byte:02x}")).collect();
    let forms = [key.into_bytes(), scalar.clone(), encode_url(&scalar).into_bytes(), encode(&scalar).into_bytes(), hex.into_bytes()];
    eventually("the passkey to reach the settings file", || {
        std::fs::read_to_string(app.data_dir().join("settings.json")).unwrap_or_default().contains(&id).then_some(())
    });
    let events = person(&app, "events.read", json!({ "limit": 1000 })).to_string();
    assert!(events.contains("\"served\""), "{events}");
    let mut places = vec![("events".to_owned(), events.into_bytes())];
    places
        .extend(files_under(app.data_dir()).into_iter().map(|path| (path.display().to_string(), std::fs::read(&path).unwrap_or_default())));
    for (place, bytes) in places {
        assert!(!forms.iter().any(|form| bytes.windows(form.len()).any(|part| part == form)), "the key is in {place}");
    }

    let refused = app.cli(&["vault", "remove", &id]);
    assert!(!refused.ok() && refused.stderr.contains("denied_by_policy"), "{}", refused.stderr);
    assert!(person(&app, "vault.reveal", json!({ "id": id }))["ok"].is_null());
    assert_eq!(person(&app, "vault.remove", json!({ "id": id }))["ok"]["id"], json!(id));
    assert!(passkeys(&app).is_empty());
    assert_eq!(vault_file(&app), json!({}));
    assert!(!arm(&app, "use", "localhost", &tab).ok());
}

#[test]
fn a_tab_that_a_person_takes_over_gets_no_passkey_from_a_late_vault() {
    let site = Fixture::start();
    let app = App::launch_late(page::default_settings(), json!({}), Duration::from_secs(3));
    let tab = app.open(&site.url());
    armed(&app, "register", &tab);
    app.text(&["click", "css:#register", "--tab", &tab]);
    let shown =
        || person(&app, "evaluate", json!({ "tab": tab, "js": "document.getElementById('out').textContent" }))["ok"]["value"].clone();
    eventually("the page to ask for a passkey", || site.asked().then_some(()));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(person(&app, "agents.take.over", json!({ "tab": tab }))["ok"]["taken_over"], json!(true));
    let ended = eventually("the ceremony to end", || Some(shown()).filter(|text| *text != json!("working")));
    assert_eq!(ended, json!("failed NotAllowedError"));
    eventually("the unused passkey to go", || (passkeys(&app).is_empty() && vault_file(&app) == json!({})).then_some(()));
}

#[test]
fn arming_needs_an_agents_own_tab_and_the_pages_own_site() {
    let site = Fixture::start();
    let app = launch(false);
    let denied = |tab: &str, rp: &str| {
        let run = arm(&app, "register", rp, tab);
        assert!(!run.ok() && run.stderr.contains("denied_by_policy"), "{tab} {rp}: {}{}", run.stdout, run.stderr);
    };
    let own = app.open(&site.url());
    for rp in ["example.com", "host", "com", "evil.localhost", ""] {
        denied(&own, rp);
    }
    let address = app.open(&(site.origin("127.0.0.1") + "/"));
    denied(&address, "127.0.0.1");

    let open = |background: bool| {
        let opened = person(&app, "tab.open", json!({ "url": site.url(), "background": background }));
        opened["ok"]["tab"].as_str().expect("tab id").to_owned()
    };
    for tab in [open(false), open(true)] {
        denied(&tab, "localhost");
        let forced = person(&app, "passkey.agent", json!({ "action": "register", "rp": "localhost", "tab": tab }));
        assert!(forced.to_string().contains("denied_by_policy"), "{forced}");
    }

    armed(&app, "register", &own);
    assert!(person(&app, "tab.show", json!({ "tab": own }))["ok"].is_object());
    person(&app, "evaluate", json!({ "tab": own, "js": "document.getElementById('register').click(); return true;" }));
    std::thread::sleep(Duration::from_secs(2));
    assert!(passkeys(&app).is_empty(), "a tab handed to a person is no longer served");
    denied(&own, "localhost");
    assert_eq!(vault_file(&app), json!({}));
}

#[test]
fn arming_waits_for_approval() {
    let site = Fixture::start();
    let app = launch(true);
    let tab = app.open(&site.url());
    let run = arm(&app, "register", "localhost", &tab);
    assert!(!run.ok() && run.stderr.contains("approval_required"), "{}{}", run.stdout, run.stderr);
    assert!(passkeys(&app).is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn one_arm_serves_one_ceremony_and_everything_else_goes_to_the_engine() {
    let site = Fixture::start();
    let app = launch(false);
    let tab = app.open(&site.url());
    assert_eq!(app.eval(&tab, "'credentials' in navigator"), json!(false));
    armed(&app, "register", &tab);
    assert_eq!(press(&app, &tab, "sign-in"), "failed NotSupportedError", "another ceremony does not use the arm up");
    assert_eq!(press(&app, &tab, "register"), "registered");
    assert_eq!(press(&app, &tab, "register"), "failed NotSupportedError");
    assert_eq!(passkeys(&app).len(), 1);

    armed(&app, "use", &tab);
    let page_call = |call: &str| {
        let script = format!("<script>run(() => {call})</script>");
        let js = format!(
            "const holder = document.createRange().createContextualFragment({script:?}); document.body.append(holder); return true;"
        );
        app.eval(&tab, &js);
        outcome(&app, &tab)
    };
    assert_eq!(page_call("signIn({ rpId: 'example.com' })"), "failed NotSupportedError");
    assert_eq!(page_call("signIn({ userVerification: 'required' })"), "failed NotAllowedError");
    assert_eq!(press(&app, &tab, "sign-in"), "failed NotSupportedError", "a refusal uses the arm up");
    armed(&app, "use", &tab);
    assert_eq!(press(&app, &tab, "sign-in"), "signed in 1");
    app.text(&["navigate", &site.url(), "--tab", &tab]);
    assert_eq!(app.eval(&tab, "'credentials' in navigator"), json!(false), "the script is gone after the ceremony");
}
