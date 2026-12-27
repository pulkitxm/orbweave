use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use orbweave_core::{PageSettings, VaultEntry, origin_allows, origin_host};
use orbweave_sys::keychain::{self, KeychainError};

use crate::command::Caller;
use crate::error::{CommandError, ErrorCode};

pub const SERVICE: &str = "orbweave-vault";
pub const STORED_FIELDS: &[&str] = &["password", "totp", "card_number", "card_cvc", "card_expiry", "custom"];

struct TestVault {
    path: PathBuf,
    delay: Duration,
    secrets: BTreeMap<String, String>,
}

impl TestVault {
    fn write(&self) -> Result<(), CommandError> {
        let text = serde_json::to_vec(&self.secrets).unwrap_or_default();
        std::fs::write(&self.path, text).map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("the test vault: {error}")))
    }
}

fn test_vault() -> Option<&'static Mutex<TestVault>> {
    static VAULT: OnceLock<Option<Mutex<TestVault>>> = OnceLock::new();
    VAULT
        .get_or_init(|| {
            if !cfg!(debug_assertions) {
                return None;
            }
            let path = PathBuf::from(std::env::var_os("ORBWEAVE_TEST_VAULT")?);
            let secrets = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
            let delay = std::env::var("ORBWEAVE_TEST_VAULT_DELAY_MS").ok().and_then(|text| text.parse().ok()).unwrap_or(0);
            Some(Mutex::new(TestVault { path, delay: Duration::from_millis(delay), secrets }))
        })
        .as_ref()
}

fn open_test_vault() -> Option<MutexGuard<'static, TestVault>> {
    let vault = test_vault()?.lock().unwrap_or_else(PoisonError::into_inner);
    std::thread::sleep(vault.delay);
    Some(vault)
}

fn refused(error: KeychainError) -> CommandError {
    let (reason, hint) = match error {
        KeychainError::Unsupported(_) if cfg!(target_os = "linux") => (
            "this system has no keyring service running, such as GNOME Keyring or KWallet".to_owned(),
            "ask the user to install or start a keyring service",
        ),
        KeychainError::NoAnswer => ("the keyring did not answer in time".to_owned(), "ask the user to unlock the keyring and try again"),
        error => (format!("the keychain refused: {error}"), "ask the user to unlock the keychain"),
    };
    CommandError::new(ErrorCode::NeedsHuman, reason).with_hint(hint)
}

pub fn not_saved(what: &'static str) -> impl Fn(CommandError) -> CommandError {
    move |error| CommandError::new(error.code, format!("the {what} was not saved: {}", error.message)).with_hint(error.hint)
}

pub fn stored_secret(id: &str, field: &str) -> Result<Option<String>, CommandError> {
    let account = format!("{id}:{field}");
    if let Some(vault) = open_test_vault() {
        return Ok(vault.secrets.get(&account).cloned());
    }
    keychain::get(SERVICE, &account).map(|bytes| bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())).map_err(refused)
}

pub fn store_secret(id: &str, field: &str, value: &str) -> Result<(), CommandError> {
    let account = format!("{id}:{field}");
    if let Some(mut vault) = open_test_vault() {
        vault.secrets.insert(account, value.to_owned());
        return vault.write();
    }
    keychain::set(SERVICE, &account, value.as_bytes()).map_err(refused)
}

pub fn delete_secret(id: &str, field: &str) -> Result<(), CommandError> {
    let account = format!("{id}:{field}");
    if let Some(mut vault) = open_test_vault() {
        vault.secrets.remove(&account);
        return vault.write();
    }
    keychain::delete(SERVICE, &account).map(|_| ()).map_err(refused)
}

#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub origin: String,
    pub username: String,
    pub password: String,
    pub totp: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Added,
    Updated,
    Unchanged,
}

impl Saved {
    pub fn as_str(self) -> &'static str {
        match self {
            Saved::Added => "added",
            Saved::Updated => "updated",
            Saved::Unchanged => "unchanged",
        }
    }
}

pub fn site_origin(address: &str) -> Option<String> {
    let address = address.trim();
    let (scheme, rest) = address.split_once("://").unwrap_or(("https", address));
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_ascii_lowercase();
    let valid = !origin_host(&host).is_empty() && !host.contains(|c: char| c.is_whitespace() || c.is_control());
    valid.then(|| format!("{scheme}://{host}"))
}

pub fn existing_login<'a>(settings: &'a PageSettings, origin: &str, username: &str) -> Option<&'a VaultEntry> {
    settings.vault.iter().find(|entry| site_origin(&entry.origin).as_deref() == Some(origin) && entry.username == username)
}

pub fn logins_for_page<'a>(settings: &'a PageSettings, page: &str) -> Vec<&'a VaultEntry> {
    let mut found: Vec<&VaultEntry> = settings.vault.iter().filter(|entry| origin_allows(&entry.origin, page)).collect();
    found.sort_by_key(|entry| std::cmp::Reverse(entry.last_used_ms.unwrap_or(0)));
    found
}

fn fresh_id(settings: &PageSettings) -> String {
    loop {
        let id = orbweave_core::new_id("c");
        if settings.credential(&id).is_none() {
            return id;
        }
    }
}

pub fn save_login(settings: &mut PageSettings, login: &Login) -> Result<(VaultEntry, Saved), CommandError> {
    let origin =
        site_origin(&login.origin).ok_or_else(|| CommandError::new(ErrorCode::NotActionable, "a login needs the address of a web site"))?;
    if login.password.is_empty() {
        return Err(CommandError::new(ErrorCode::NotActionable, "a login needs a password"));
    }
    let known = existing_login(settings, &origin, &login.username).map(|entry| entry.id.clone());
    let id = known.clone().unwrap_or_else(|| fresh_id(settings));
    let not_saved = not_saved("password");
    let same_password = known.is_some() && stored_secret(&id, "password").map_err(&not_saved)?.as_deref() == Some(login.password.as_str());
    let same_totp = match &login.totp {
        Some(totp) => known.is_some() && stored_secret(&id, "totp").map_err(&not_saved)?.as_deref() == Some(totp.as_str()),
        None => true,
    };
    if !same_password {
        store_secret(&id, "password", &login.password).map_err(&not_saved)?;
    }
    if let Some(totp) = login.totp.as_ref().filter(|_| !same_totp)
        && let Err(error) = store_secret(&id, "totp", totp)
    {
        if known.is_none() {
            let _ = delete_secret(&id, "password");
        }
        return Err(not_saved(error));
    }
    let saved = match known {
        None => {
            settings.vault.push(VaultEntry { id: id.clone(), origin, username: login.username.clone(), totp: false, last_used_ms: None });
            Saved::Added
        }
        Some(_) if same_password && same_totp => Saved::Unchanged,
        Some(_) => Saved::Updated,
    };
    let entry = settings
        .vault
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(|| CommandError::not_found(format!("no vault entry {id}")).with_hint("vault_list"))?;
    entry.totp |= login.totp.is_some();
    Ok((entry.clone(), saved))
}

pub fn remove_login(settings: &mut PageSettings, id: &str) -> Result<VaultEntry, CommandError> {
    if let Some(removed) = super::passkeys::remove(settings, id) {
        return removed;
    }
    let position = settings
        .vault
        .iter()
        .position(|entry| entry.id == id)
        .ok_or_else(|| CommandError::not_found(format!("no vault entry {id}")).with_hint("vault_list"))?;
    for field in STORED_FIELDS {
        delete_secret(id, field)?;
    }
    Ok(settings.vault.remove(position))
}

pub fn never_saves(settings: &PageSettings, page: &str) -> bool {
    let origin = site_origin(page);
    settings.never_save.iter().any(|site| site_origin(site) == origin)
}

pub fn person_only(caller: &Caller, action: &str) -> Result<(), CommandError> {
    if caller.is_agent() { Err(CommandError::denied(format!("only a person can {action}"))) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, origin: &str, username: &str, used: Option<i64>) -> VaultEntry {
        VaultEntry { id: id.into(), origin: origin.into(), username: username.into(), totp: false, last_used_ms: used }
    }

    #[test]
    fn addresses_become_origins() {
        assert_eq!(site_origin("https://user@Shop.Example.com/login?next=1").as_deref(), Some("https://shop.example.com"));
        assert_eq!(site_origin("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(site_origin("http://127.0.0.1:8000/x").as_deref(), Some("http://127.0.0.1:8000"));
        assert_eq!(site_origin("javascript://alert"), None);
        assert_eq!(site_origin("https://"), None);
        assert_eq!(site_origin("not a site"), None);
    }

    #[test]
    fn a_page_gets_its_own_logins_with_the_last_used_first() {
        let settings = PageSettings {
            vault: vec![
                entry("c1", "https://example.com", "ada", None),
                entry("c2", "https://example.com", "grace", Some(5)),
                entry("c3", "https://other.test", "ada", Some(9)),
            ],
            ..PageSettings::default()
        };
        let ids = |page: &str| logins_for_page(&settings, page).iter().map(|entry| entry.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids("https://example.com/login"), ["c2", "c1"]);
        assert!(ids("http://example.com/login").is_empty());
        assert_eq!(existing_login(&settings, "https://example.com", "ada").map(|entry| entry.id.as_str()), Some("c1"));
    }

    #[test]
    fn sites_can_be_left_out_of_saving() {
        let settings = PageSettings { never_save: vec!["https://bank.test".into()], ..PageSettings::default() };
        assert!(never_saves(&settings, "https://bank.test/login"));
        assert!(!never_saves(&settings, "http://bank.test/login"));
        assert!(!never_saves(&settings, "https://shop.test/"));
    }

    #[test]
    fn a_login_needs_a_site_and_a_password() {
        let mut settings = PageSettings::default();
        let login =
            |origin: &str, password: &str| Login { origin: origin.into(), username: "ada".into(), password: password.into(), totp: None };
        assert!(save_login(&mut settings, &login("file:///etc", "x")).is_err());
        assert!(save_login(&mut settings, &login("example.com", "")).is_err());
        assert!(remove_login(&mut settings, "c9").is_err());
        assert!(settings.vault.is_empty());
    }
}
