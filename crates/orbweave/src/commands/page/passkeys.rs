use std::net::IpAddr;
use std::time::{Duration, Instant};

use orbweave_core::{PageSettings, PasskeyEntry, VaultEntry, new_id, origin_host, secure_page};
use orbweave_engine::js_literal;
use orbweave_platform::{App, UserScript, WebViewId, World};
use orbweave_sys::base64::{decode, encode, encode_url};
use orbweave_sys::public_suffix::is_public_suffix;
use orbweave_sys::sha256;
use orbweave_sys::sign::PrivateKey;
use orbweave_sys::sign::der::{ecdsa_signature, p256_public_key_info};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::common::{Access, pick_tab, text, with_live};
use super::vault_prompt::page_origin;
use super::vault_queue;
use super::vault_store::{delete_secret, store_secret, stored_secret};
use crate::browser::Browser;
use crate::command::{Ctx, Responder};
use crate::commands::env::util::eval;
use crate::commands::env::{AGENT_HANDLER, push_config};
use crate::error::{CommandError, ErrorCode};

const SCRIPT: &str = include_str!("js/passkeys.js");
const FIELD: &str = "passkey";
const ARM_TIME: Duration = Duration::from_secs(60);
const USER_PRESENT: u8 = 0x01;
const CREDENTIAL_INCLUDED: u8 = 0x40;
const ES256: i64 = -7;
const MAX_USER_HANDLE: usize = 64;
const MAX_NAME: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ceremony {
    Register,
    Use,
}

impl Ceremony {
    fn parse(name: &str) -> Option<Ceremony> {
        match name {
            "register" => Some(Ceremony::Register),
            "use" => Some(Ceremony::Use),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Ceremony::Register => "register",
            Ceremony::Use => "use",
        }
    }

    fn client_type(self) -> &'static str {
        match self {
            Ceremony::Register => "webauthn.create",
            Ceremony::Use => "webauthn.get",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arm {
    agent: String,
    ceremony: Ceremony,
    rp: String,
    until: Instant,
}

impl Arm {
    fn serves(&self, agent: &str, ceremony: Ceremony, rp: &str, now: Instant) -> bool {
        now < self.until && self.agent == agent && self.ceremony == ceremony && self.rp == rp
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    key: String,
    rp: String,
    user: String,
    count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refusal {
    name: &'static str,
    message: &'static str,
}

const fn refusal(name: &'static str, message: &'static str) -> Refusal {
    Refusal { name, message }
}

const VAULT_FAILED: Refusal = refusal("NotAllowedError", "the vault could not be used");

struct Vault<'a> {
    read: &'a dyn Fn(&str) -> Result<Option<String>, CommandError>,
    write: &'a dyn Fn(&str, &str) -> Result<(), CommandError>,
}

fn page_host(page: &str) -> Result<&str, CommandError> {
    let refuse = |reason: &str| Err(CommandError::denied(reason.to_owned()).with_hint("open the site's https page first"));
    if !secure_page(page) {
        return refuse("passkeys need an https page or a page on this machine");
    }
    let host = origin_host(page);
    if host.starts_with('[') || host.parse::<IpAddr>().is_ok() {
        return refuse("passkeys need a page with a domain name, not an IP address");
    }
    Ok(host)
}

fn rp_covers(rp: &str, host: &str, suffix: impl Fn(&str) -> Option<bool>) -> bool {
    if rp.is_empty() || rp == host {
        return rp == host && !rp.is_empty();
    }
    let parent = host.strip_suffix(rp).is_some_and(|rest| rest.ends_with('.') && rest.len() > 1);
    parent && rp.contains('.') && !rp.starts_with('.') && suffix(rp) == Some(false)
}

fn agent_of_tab(browser: &Browser, tab: &str) -> Option<String> {
    let (_, entry) = browser.state.find_tab(tab)?;
    let webview = browser.tabs.webview(tab);
    let shown = webview.is_some() && browser.page.tabs.get(tab).is_some_and(|state| state.handed_over == webview);
    let person =
        !entry.background || shown || browser.agents.takeovers.contains_key(tab) || browser.surfaces.human.handoff_on(tab).is_some();
    entry.owner.clone().filter(|_| !person)
}

fn check_page(page: &str, rp: &str) -> Result<(), CommandError> {
    let host = page_host(page)?;
    if rp_covers(rp, host, is_public_suffix) {
        return Ok(());
    }
    Err(CommandError::denied(format!("{rp} is not {host} or a registrable parent of it")).with_hint("pass the site's own domain as rp"))
}

pub fn arm(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let Some(ceremony) = text(&args, "action").and_then(Ceremony::parse) else {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "action is register or use"));
    };
    let rp = text(&args, "rp").unwrap_or_default().trim().to_ascii_lowercase();
    let tab = match pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let ready = agent_of_tab(ctx.browser, &tab)
        .ok_or_else(|| CommandError::denied(format!("{tab} is not an agent's own tab")).with_hint("tab_open"))
        .and_then(|_| check_page(&ctx.browser.tab_url(&tab), &rp));
    if let Err(error) = ready {
        return responder.fail(error);
    }
    if ceremony == Ceremony::Use && !ctx.browser.settings.page.passkeys.iter().any(|entry| entry.rp == rp) {
        return responder.fail(CommandError::not_found(format!("no passkey for {rp}")).with_hint(format!("passkey_agent register {rp}")));
    }
    with_live(ctx, &args, Access::Write, responder, move |browser, app, live, responder| {
        let tab = live.tab;
        let checked = page_origin(browser, app, &tab, live.webview)
            .ok_or_else(|| CommandError::new(ErrorCode::NotActionable, "the page is still changing").with_hint("wait_for"))
            .and_then(|origin| check_page(&origin, &rp));
        let agent = match (checked, agent_of_tab(browser, &tab)) {
            (Ok(()), Some(agent)) => agent,
            (Err(error), _) => return responder.fail(error),
            (Ok(()), None) => return responder.fail(CommandError::denied(format!("{tab} is not an agent's own tab"))),
        };
        let until = Instant::now() + ARM_TIME;
        browser.page.tab(&tab).passkey = Some(Arm { agent, ceremony, rp: rp.clone(), until });
        push_config(browser, app, &tab);
        let expiring = tab.clone();
        browser.timers.after(
            ARM_TIME,
            Box::new(move |browser, app| {
                if browser.page.tabs.get(&expiring).and_then(|state| state.passkey.as_ref()).is_some_and(|arm| arm.until == until) {
                    disarm(browser, app, &expiring);
                }
            }),
        );
        let answer = json!({ "ok": true, "tab": tab, "action": ceremony.as_str(), "rp": rp, "expiresMs": ARM_TIME.as_millis() as u64 });
        install(browser, app, tab, live.webview, answer, responder);
    });
}

fn disarm(browser: &mut Browser, app: &mut App, tab: &str) {
    browser.page.tab(tab).passkey = None;
    push_config(browser, app, tab);
}

fn install(browser: &Browser, app: &mut App, tab: String, webview: WebViewId, answer: Value, responder: Responder) {
    let [bridge, page] = [World::Agent, World::Page].map(|world| installer(&browser.env.channel, world));
    let failed = |browser: &mut Browser, app: &mut App, tab: &str, responder: Responder| {
        disarm(browser, app, tab);
        responder.fail(CommandError::new(ErrorCode::NotActionable, "the page did not take the passkey script").with_hint("navigate"));
    };
    eval(
        app,
        webview,
        World::Agent,
        &format!("return JSON.stringify({bridge});"),
        Box::new(move |browser, app, fresh| match fresh {
            Ok(Value::Bool(false)) => responder.ok(answer),
            Ok(_) => eval(
                app,
                webview,
                World::Page,
                &format!("{page}; return true;"),
                Box::new(move |browser, app, done| match done {
                    Ok(_) => responder.ok(answer),
                    Err(_) => failed(browser, app, &tab, responder),
                }),
            ),
            Err(_) => failed(browser, app, &tab, responder),
        }),
    );
}

fn hook_name(channel: &str) -> String {
    format!("{channel}:passkey")
}

fn installer(channel: &str, world: World) -> String {
    let link = format!("pk-{}", encode_url(&sha256(hook_name(channel).as_bytes())));
    let config = match world {
        World::Agent => json!({ "side": "agent", "link": link, "hook": hook_name(channel), "handler": AGENT_HANDLER }),
        World::Page => json!({ "side": "page", "link": link }),
    };
    format!("{}({})", SCRIPT.trim_end(), js_literal(&config))
}

pub fn scripts(browser: &Browser, tab: &str) -> Vec<UserScript> {
    let armed = browser.page.tabs.get(tab).and_then(|state| state.passkey.as_ref()).is_some_and(|arm| Instant::now() < arm.until);
    if !armed || agent_of_tab(browser, tab).is_none() {
        return Vec::new();
    }
    [World::Agent, World::Page]
        .into_iter()
        .map(|world| UserScript { source: format!("{};\n", installer(&browser.env.channel, world)), world, all_frames: false })
        .collect()
}

pub fn on_record(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId, record: &Value) {
    let mut reply = json!({ "page": record.get("page"), "id": record.get("id") });
    let request = record.get("request").cloned().unwrap_or_default();
    let Some(ask) = accept(browser, app, tab, webview, &request) else {
        reply["pass"] = json!(true);
        return send_reply(browser, app, webview, &reply);
    };
    let tab = tab.to_owned();
    vault_queue::change(
        browser,
        move |settings| {
            let vault = Vault { read: &|id| stored_secret(id, FIELD), write: &|id, value| store_secret(id, FIELD, value) };
            let result = match ask.ceremony {
                Ceremony::Register => register(settings, &vault, &ask.rp, &ask.origin, &request),
                Ceremony::Use => assert(settings, &vault, &ask.rp, &ask.origin, &request),
            };
            (ask, result)
        },
        move |browser, app, (ask, result)| {
            let same_agent = agent_of_tab(browser, &tab).as_ref() == Some(&ask.agent);
            let same_page = page_origin(browser, app, &tab, webview).as_ref() == Some(&ask.origin);
            let result = if same_agent && same_page { result } else { result.and_then(|made| Err(withdraw(browser, &ask, &made))) };
            let refused = result.as_ref().err().map(|refusal| refusal.message);
            let state = if refused.is_some() { "refused" } else { "served" };
            browser.events.emit(
                "passkey",
                json!({ "tab": tab, "agent": ask.agent, "rp": ask.rp, "action": ask.ceremony.as_str(), "state": state, "reason": refused }),
            );
            match result {
                Ok(value) => reply["value"] = value,
                Err(refusal) => {
                    reply["error"] = json!(refusal.name);
                    reply["message"] = json!(refusal.message);
                }
            }
            send_reply(browser, app, webview, &reply);
        },
    );
}

fn withdraw(browser: &mut Browser, ask: &Asked, made: &Value) -> Refusal {
    let made = text(made, "id").filter(|_| ask.ceremony == Ceremony::Register);
    let unused = browser.settings.page.passkeys.iter().find(|entry| Some(entry.credential.as_str()) == made).map(|entry| entry.id.clone());
    if let Some(id) = unused {
        vault_queue::remove(browser, id, remove, |_, _, _| {});
    }
    refusal("NotAllowedError", "the page is no longer the agent's")
}

fn send_reply(browser: &Browser, app: &mut App, webview: WebViewId, reply: &Value) {
    let script = format!(
        "const answer = window[{}]; if (typeof answer === \"function\") answer({}); return true;",
        js_literal(&hook_name(&browser.env.channel)),
        js_literal(reply)
    );
    app.eval(webview, World::Agent, &script, Box::new(|_, _| {}));
}

struct Asked {
    ceremony: Ceremony,
    agent: String,
    origin: String,
    rp: String,
}

fn accept(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId, request: &Value) -> Option<Asked> {
    let ceremony = text(request, "ceremony").and_then(Ceremony::parse)?;
    let origin = page_origin(browser, app, tab, webview)?;
    let host = page_host(&origin).ok()?;
    let rp = text(request, "rp").unwrap_or(host).to_owned();
    let agent = agent_of_tab(browser, tab)?;
    let arm = browser.page.tabs.get(tab)?.passkey.as_ref()?;
    if !arm.serves(&agent, ceremony, &rp, Instant::now()) || !rp_covers(&rp, host, is_public_suffix) {
        return None;
    }
    disarm(browser, app, tab);
    Some(Asked { ceremony, agent, origin, rp })
}

fn client_data(ceremony: Ceremony, challenge: &[u8], origin: &str) -> Vec<u8> {
    let quoted = |text: &str| Value::from(text).to_string();
    format!(
        "{{\"type\":{},\"challenge\":{},\"origin\":{},\"crossOrigin\":false}}",
        quoted(ceremony.client_type()),
        quoted(&encode_url(challenge)),
        quoted(origin)
    )
    .into_bytes()
}

fn authenticator_data(rp: &str, flags: u8, count: u32) -> Vec<u8> {
    let mut data = sha256(rp.as_bytes()).to_vec();
    data.push(flags);
    data.extend_from_slice(&count.to_be_bytes());
    data
}

fn attested_credential(id: &[u8; 32], public: &[u8; 65]) -> Vec<u8> {
    let mut data = vec![0u8; 16];
    data.extend_from_slice(&[0, 32]);
    data.extend_from_slice(id);
    data.extend_from_slice(&[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
    data.extend_from_slice(&public[1..33]);
    data.extend_from_slice(&[0x22, 0x58, 0x20]);
    data.extend_from_slice(&public[33..]);
    data
}

fn attestation_object(data: &[u8]) -> Vec<u8> {
    let mut object = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58".to_vec();
    object.push(u8::try_from(data.len()).expect("the authenticator data has a fixed size below 256 bytes"));
    object.extend_from_slice(data);
    object
}

fn buffer(request: &Value, pointer: &str) -> Result<Vec<u8>, Refusal> {
    let text = request.pointer(pointer).and_then(Value::as_str);
    text.and_then(|text| decode(text).ok()).ok_or(refusal("TypeError", "a passkey option is missing"))
}

fn names_credential(request: &Value, credential: &str) -> bool {
    request.get("credentials").and_then(Value::as_array).is_some_and(|list| list.iter().any(|item| item == credential))
}

fn check_verification(request: &Value) -> Result<(), Refusal> {
    if text(request, "verification") == Some("required") {
        return Err(refusal("NotAllowedError", "the site requires user verification, which an agent passkey cannot give"));
    }
    Ok(())
}

fn register(settings: &mut PageSettings, vault: &Vault<'_>, rp: &str, origin: &str, request: &Value) -> Result<Value, Refusal> {
    check_verification(request)?;
    if text(request, "attachment") == Some("cross-platform") {
        return Err(refusal("NotAllowedError", "the site asks for a security key"));
    }
    let algorithms = request.get("algorithms").and_then(Value::as_array);
    let open = request.get("open").and_then(Value::as_bool) == Some(true);
    if !open && !algorithms.is_some_and(|list| list.iter().any(|item| item.as_i64() == Some(ES256))) {
        return Err(refusal("NotSupportedError", "the site does not accept ES256 passkeys"));
    }
    let challenge = buffer(request, "/challenge")?;
    let user = buffer(request, "/user/id")?;
    if user.is_empty() || user.len() > MAX_USER_HANDLE {
        return Err(refusal("TypeError", "the user id must have 1 to 64 bytes"));
    }
    if settings.passkeys.iter().any(|entry| entry.rp == rp && names_credential(request, &entry.credential)) {
        return Err(refusal("InvalidStateError", "a passkey for this account is already in the vault"));
    }
    let key = PrivateKey::generate().map_err(|_| refusal("NotAllowedError", "the system could not make a key"))?;
    let mut credential = [0u8; 32];
    orbweave_sys::random_bytes(&mut credential);
    let id = new_id("pk");
    let stored = Stored { key: encode(key.as_bytes()), rp: rp.to_owned(), user: encode_url(&user), count: 0 };
    save(vault, &id, &stored)?;
    let username: String = request
        .pointer("/user/name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    let public = key.public_key();
    let mut data = authenticator_data(rp, USER_PRESENT | CREDENTIAL_INCLUDED, stored.count);
    data.extend(attested_credential(&credential, &public));
    settings.passkeys.push(PasskeyEntry { id, rp: rp.to_owned(), username, credential: encode_url(&credential), last_used_ms: None });
    Ok(json!({
        "id": encode_url(&credential),
        "clientDataJSON": encode_url(&client_data(Ceremony::Register, &challenge, origin)),
        "attestationObject": encode_url(&attestation_object(&data)),
        "authenticatorData": encode_url(&data),
        "publicKey": encode_url(&p256_public_key_info(&public)),
    }))
}

fn assert(settings: &mut PageSettings, vault: &Vault<'_>, rp: &str, origin: &str, request: &Value) -> Result<Value, Refusal> {
    check_verification(request)?;
    let challenge = buffer(request, "/challenge")?;
    let any = request.get("credentials").and_then(Value::as_array).is_none_or(Vec::is_empty);
    let entry = settings
        .passkeys
        .iter_mut()
        .filter(|entry| entry.rp == rp && (any || names_credential(request, &entry.credential)))
        .max_by_key(|entry| entry.last_used_ms.unwrap_or(0))
        .ok_or(refusal("NotAllowedError", "no passkey in the vault fits this request"))?;
    let secret = (vault.read)(&entry.id).ok().flatten().ok_or(VAULT_FAILED)?;
    let mut stored: Stored = serde_json::from_str(&secret).map_err(|_| VAULT_FAILED)?;
    if stored.rp != rp {
        return Err(VAULT_FAILED);
    }
    let key = decode(&stored.key).ok().and_then(|bytes| PrivateKey::from_bytes(&bytes).ok()).ok_or(VAULT_FAILED)?;
    stored.count = stored.count.checked_add(1).ok_or(refusal("NotAllowedError", "this passkey was used too many times"))?;
    save(vault, &entry.id, &stored)?;
    let data = authenticator_data(rp, USER_PRESENT, stored.count);
    let client = client_data(Ceremony::Use, &challenge, origin);
    let mut message = data.clone();
    message.extend_from_slice(&sha256(&client));
    let signature = key.sign(&message).map_err(|_| refusal("NotAllowedError", "the system could not sign"))?;
    entry.last_used_ms = Some(orbweave_sys::now_ms());
    Ok(json!({
        "id": entry.credential,
        "clientDataJSON": encode_url(&client),
        "authenticatorData": encode_url(&data),
        "signature": encode_url(&ecdsa_signature(&signature)),
        "userHandle": stored.user,
    }))
}

fn save(vault: &Vault<'_>, id: &str, stored: &Stored) -> Result<(), Refusal> {
    let text = serde_json::to_string(stored).map_err(|_| VAULT_FAILED)?;
    (vault.write)(id, &text).map_err(|_| VAULT_FAILED)
}

fn as_login(entry: &PasskeyEntry) -> VaultEntry {
    VaultEntry {
        id: entry.id.clone(),
        origin: format!("https://{}", entry.rp),
        username: entry.username.clone(),
        totp: false,
        last_used_ms: entry.last_used_ms,
    }
}

pub fn listed(settings: &PageSettings) -> Vec<VaultEntry> {
    settings.passkeys.iter().map(as_login).collect()
}

pub fn remove(settings: &mut PageSettings, id: &str) -> Option<Result<VaultEntry, CommandError>> {
    let position = settings.passkeys.iter().position(|entry| entry.id == id)?;
    Some(delete_secret(id, FIELD).map(|()| as_login(&settings.passkeys.remove(position))))
}

#[cfg(test)]
#[path = "../../../tests/support/webauthn.rs"]
mod webauthn;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use orbweave_sys::sign::verify_p256;

    use super::webauthn::{Account, Site, field};
    use super::*;

    const SITE: Site<'static> = Site { rp: "example.com", origin: "https://login.example.com" };
    const USER: &[u8] = b"user-1";

    #[derive(Default)]
    struct Memory {
        settings: PageSettings,
        secrets: RefCell<BTreeMap<String, String>>,
        locked: bool,
    }

    impl Memory {
        fn run(&mut self, ceremony: Ceremony, rp: &str, request: &Value) -> Result<Value, Refusal> {
            let locked = || CommandError::new(ErrorCode::NeedsHuman, "locked");
            let read = |id: &str| Ok(self.secrets.borrow().get(id).cloned());
            let write = |id: &str, value: &str| {
                if self.locked {
                    return Err(locked());
                }
                self.secrets.borrow_mut().insert(id.to_owned(), value.to_owned());
                Ok(())
            };
            let vault = Vault { read: &read, write: &write };
            match ceremony {
                Ceremony::Register => register(&mut self.settings, &vault, rp, SITE.origin, request),
                Ceremony::Use => assert(&mut self.settings, &vault, rp, SITE.origin, request),
            }
        }

        fn enrol(&mut self, user: &[u8]) -> Account {
            let value = self.run(Ceremony::Register, SITE.rp, &creation(b"first challenge", user)).expect("a passkey");
            SITE.registered(&value, b"first challenge", user).expect("a valid registration")
        }
    }

    fn creation(challenge: &[u8], user: &[u8]) -> Value {
        json!({
            "challenge": encode_url(challenge),
            "user": { "id": encode_url(user), "name": "ada" },
            "algorithms": [-257, -7],
            "credentials": [],
            "verification": "preferred",
        })
    }

    fn request(challenge: &[u8], credentials: &[&str]) -> Value {
        json!({ "challenge": encode_url(challenge), "credentials": credentials, "verification": "preferred" })
    }

    fn with(mut value: Value, key: &str, item: Value) -> Value {
        value[key] = item;
        value
    }

    fn integer(der: &[u8]) -> ([u8; 32], &[u8]) {
        assert_eq!(der[0], 2);
        let (digits, rest) = der[2..].split_at(usize::from(der[1]));
        let digits = if digits.len() == 33 { &digits[1..] } else { digits };
        let mut out = [0u8; 32];
        out[32 - digits.len()..].copy_from_slice(digits);
        (out, rest)
    }

    fn check(public: &[u8; 65], message: &[u8], signature: &[u8]) -> bool {
        assert_eq!((signature[0], usize::from(signature[1])), (0x30, signature.len() - 2));
        let (r, rest) = integer(&signature[2..]);
        let (s, rest) = integer(rest);
        assert!(rest.is_empty());
        let raw: [u8; 64] = [r, s].concat().try_into().expect("64 bytes");
        verify_p256(public, message, &raw) == Ok(true)
    }

    #[test]
    fn a_passkey_registers_and_signs_in_with_a_growing_counter() {
        let mut memory = Memory::default();
        let mut account = memory.enrol(USER);
        assert_eq!(account.count, 0);
        for round in 1..=20u8 {
            let value = memory.run(Ceremony::Use, SITE.rp, &request(&[round; 32], &[&account.credential])).expect("an assertion");
            assert_eq!(SITE.signed_in(&value, &[round; 32], &mut account, &check), Ok(()));
            assert_eq!(account.count, u32::from(round));
        }
        assert!(memory.settings.passkeys[0].last_used_ms.is_some());
    }

    #[test]
    fn the_verifier_notices_changed_answers() {
        let mut memory = Memory::default();
        let mut account = memory.enrol(USER);
        let value = memory.run(Ceremony::Use, SITE.rp, &request(b"one", &[])).expect("an assertion");
        assert!(SITE.signed_in(&value, b"two", &mut account.clone(), &check).is_err());
        let elsewhere = Site { origin: "https://example.com", ..SITE };
        assert!(elsewhere.signed_in(&value, b"one", &mut account.clone(), &check).is_err());
        let mut data = field(&value, "authenticatorData").expect("data");
        data[36] += 1;
        let changed = with(value.clone(), "authenticatorData", json!(encode_url(&data)));
        assert_eq!(SITE.signed_in(&changed, b"one", &mut account.clone(), &check), Err("the signature is wrong".into()));
        assert_eq!(SITE.signed_in(&value, b"one", &mut account, &check), Ok(()));
        assert_eq!(SITE.signed_in(&value, b"one", &mut account, &check), Err("the sign counter did not grow".into()));
    }

    #[test]
    fn client_data_is_written_as_the_standard_says() {
        let client = client_data(Ceremony::Use, &[0xfb, 0xff], "https://example.com");
        assert_eq!(
            String::from_utf8(client).unwrap(),
            r#"{"type":"webauthn.get","challenge":"-_8","origin":"https://example.com","crossOrigin":false}"#
        );
    }

    #[test]
    fn the_private_key_stays_in_the_vault() {
        let mut memory = Memory::default();
        let made = memory.run(Ceremony::Register, SITE.rp, &creation(b"one", USER)).expect("a passkey");
        let used = memory.run(Ceremony::Use, SITE.rp, &request(b"two", &[])).expect("an assertion");
        let secret = memory.secrets.borrow().values().next().cloned().expect("a secret");
        let stored: Stored = serde_json::from_str(&secret).expect("the stored form");
        let key = decode(&stored.key).expect("a key");
        assert_eq!((key.len(), stored.count), (97, 1));
        let settings = serde_json::to_vec(&memory.settings).expect("settings");
        let answers = [made, used];
        let outside: Vec<Vec<u8>> = answers
            .iter()
            .flat_map(|answer| answer.as_object().expect("an object").keys().map(|name| field(answer, name).expect("bytes")))
            .chain([settings])
            .collect();
        for bytes in outside {
            assert!(!bytes.windows(32).any(|part| part == &key[65..]));
            assert!(!String::from_utf8_lossy(&bytes).contains(&stored.key));
        }
    }

    #[test]
    fn requests_an_agent_cannot_meet_honestly_are_refused() {
        let mut memory = Memory::default();
        let account = memory.enrol(USER);
        let create = creation(b"one", USER);
        let name = |memory: &mut Memory, ceremony, rp, request: Value| memory.run(ceremony, rp, &request).expect_err("a refusal").name;
        for (change, value, wanted) in [
            ("verification", json!("required"), "NotAllowedError"),
            ("attachment", json!("cross-platform"), "NotAllowedError"),
            ("algorithms", json!([-257]), "NotSupportedError"),
            ("algorithms", json!([]), "NotSupportedError"),
            ("credentials", json!([account.credential]), "InvalidStateError"),
            ("challenge", Value::Null, "TypeError"),
            ("user", json!({ "id": "", "name": "ada" }), "TypeError"),
            ("user", json!({ "id": encode_url(&[1; 65]), "name": "ada" }), "TypeError"),
        ] {
            assert_eq!(name(&mut memory, Ceremony::Register, SITE.rp, with(create.clone(), change, value)), wanted, "{change}");
        }
        let get = request(b"one", &[]);
        assert_eq!(name(&mut memory, Ceremony::Use, SITE.rp, with(get.clone(), "verification", json!("required"))), "NotAllowedError");
        assert_eq!(name(&mut memory, Ceremony::Use, "other.test", get.clone()), "NotAllowedError");
        assert_eq!(name(&mut memory, Ceremony::Use, SITE.rp, request(b"one", &["AAAA"])), "NotAllowedError");
        assert_eq!(memory.settings.passkeys.len(), 1);
        memory.locked = true;
        assert_eq!(name(&mut memory, Ceremony::Use, SITE.rp, get.clone()), "NotAllowedError");
        assert_eq!(name(&mut memory, Ceremony::Register, SITE.rp, create), "NotAllowedError");
        assert_eq!(memory.settings.passkeys.len(), 1);
        memory.locked = false;
        memory.secrets.borrow_mut().values_mut().for_each(|secret| *secret = secret.replace("example.com", "other.test"));
        assert_eq!(memory.run(Ceremony::Use, SITE.rp, &get), Err(VAULT_FAILED));
    }

    #[test]
    fn an_empty_algorithm_list_means_the_default_ones() {
        let open = with(with(creation(b"one", USER), "algorithms", json!([])), "open", json!(true));
        assert!(Memory::default().run(Ceremony::Register, SITE.rp, &open).is_ok());
    }

    #[test]
    fn the_wanted_or_newest_passkey_answers() {
        let mut memory = Memory::default();
        let (first, second) = (memory.enrol(b"ada"), memory.enrol(b"grace"));
        let used = |memory: &mut Memory, wanted: &[&str]| {
            memory.run(Ceremony::Use, SITE.rp, &request(b"one", wanted)).expect("an assertion")["id"].as_str().map(str::to_owned)
        };
        assert_eq!(used(&mut memory, &[]), Some(second.credential));
        memory.settings.passkeys[1].last_used_ms = Some(1);
        assert_eq!(used(&mut memory, &[&first.credential]), Some(first.credential.clone()));
        assert_eq!(used(&mut memory, &[]), Some(first.credential));
    }

    #[test]
    fn relying_parties_are_the_host_or_a_registrable_parent() {
        let suffix = |domain: &str| Some(["com", "co.uk", "github.io"].contains(&domain));
        for (rp, host) in [
            ("example.com", "example.com"),
            ("example.com", "login.example.com"),
            ("example.co.uk", "a.b.example.co.uk"),
            ("localhost", "localhost"),
            ("github.io", "github.io"),
        ] {
            assert!(rp_covers(rp, host, suffix), "{rp} for {host}");
        }
        for (rp, host) in [
            ("", ""),
            ("", "example.com"),
            ("com", "example.com"),
            ("co.uk", "example.co.uk"),
            ("github.io", "ada.github.io"),
            ("localhost", "app.localhost"),
            ("login.example.com", "example.com"),
            ("example.com", "notexample.com"),
            ("example.com", "example.com.evil.test"),
            (".example.com", "login.example.com"),
            ("Example.com", "example.com"),
        ] {
            assert!(!rp_covers(rp, host, suffix), "{rp} for {host}");
        }
        assert!(!rp_covers("example.com", "login.example.com", |_| None), "without a suffix list only the host itself counts");
    }

    #[test]
    fn pages_must_be_secure_and_have_a_name() {
        assert_eq!(page_host("https://login.example.com:8443/a").ok(), Some("login.example.com"));
        assert_eq!(page_host("http://localhost:4000/").ok(), Some("localhost"));
        for page in
            ["http://example.com/", "http://127.0.0.1:4000/", "https://192.0.2.1/", "https://[::1]/", "file:///etc", "about:blank", ""]
        {
            assert!(page_host(page).is_err(), "{page}");
        }
    }

    #[test]
    fn an_arm_serves_its_own_agent_ceremony_and_site_until_it_expires() {
        let now = Instant::now();
        let arm = Arm { agent: "a1".into(), ceremony: Ceremony::Use, rp: "example.com".into(), until: now + ARM_TIME };
        assert!(arm.serves("a1", Ceremony::Use, "example.com", now));
        assert!(arm.serves("a1", Ceremony::Use, "example.com", now + Duration::from_millis(59_999)));
        assert!(!arm.serves("a1", Ceremony::Use, "example.com", now + Duration::from_secs(60)));
        assert!(!arm.serves("a2", Ceremony::Use, "example.com", now));
        assert!(!arm.serves("a1", Ceremony::Register, "example.com", now));
        assert!(!arm.serves("a1", Ceremony::Use, "login.example.com", now));
    }

    #[test]
    fn the_page_never_learns_the_browser_channel() {
        assert!(SCRIPT.starts_with("(function (config) {") && SCRIPT.trim_end().ends_with("})"));
        assert!(!SCRIPT.contains("//") && !SCRIPT.contains("/*") && !SCRIPT.contains('\u{2014}'));
        assert!(!installer("ow-env-1", World::Page).contains("ow-env-1"));
        assert!(installer("ow-env-1", World::Agent).contains("ow-env-1:passkey"));
    }
}
