use std::collections::VecDeque;

use orbweave_core::PageSettings;
use orbweave_platform::App;
use orbweave_registry::Permission;
use serde_json::Value;

use super::common::{Live, Then};
use super::engine;
use super::vault_store::site_origin;
use crate::browser::Browser;
use crate::commands::data::jobs;
use crate::commands::surfaces::policy;
use crate::error::{CommandError, ErrorCode, Failure};

type Start = Box<dyn FnOnce(&mut Browser)>;

#[derive(Default)]
pub struct Queue {
    busy: bool,
    waiting: VecDeque<Start>,
    leaving: Vec<String>,
}

impl Queue {
    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn leaving(&self, id: &str) -> bool {
        self.leaving.iter().any(|leaving| leaving == id)
    }
}

pub fn read<T: Send + 'static>(
    browser: &mut Browser,
    work: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(&mut Browser, &mut App, T) + 'static,
) {
    jobs::background(browser, "vault", work, finish);
}

pub fn read_for_page(
    browser: &mut Browser,
    live: &Live,
    work: impl FnOnce() -> Result<String, CommandError> + Send + 'static,
    kept: impl FnOnce(&Browser) -> Result<(), CommandError> + 'static,
    done: Then<String>,
) {
    let (caller, tab) = (live.caller.clone(), live.tab.clone());
    let site = site_origin(&browser.tab_url(&tab));
    let wait = engine::hold(
        browser,
        &live.tab,
        Box::new(move |browser, app, secret| {
            let secret = secret.and_then(|secret| {
                policy::still_allowed(browser, &caller, &tab, Permission::Sensitive)?;
                kept(browser)?;
                if site_origin(&browser.tab_url(&tab)) != site {
                    return Err(CommandError::new(ErrorCode::NotActionable, "the page changed before the vault answered")
                        .with_hint("snapshot")
                        .into());
                }
                Ok(secret.as_str().unwrap_or_default().to_owned())
            });
            done(browser, app, secret);
        }),
    );
    read(browser, work, move |browser, app, secret| {
        engine::release(browser, app, wait, secret.map(Value::from).map_err(Failure::Command));
    });
}

pub fn remove<T: Send + 'static>(
    browser: &mut Browser,
    id: String,
    work: impl FnOnce(&mut PageSettings, &str) -> T + Send + 'static,
    finish: impl FnOnce(&mut Browser, &mut App, T) + 'static,
) {
    browser.page.vault_queue.leaving.push(id.clone());
    let gone = id.clone();
    change(
        browser,
        move |settings| work(settings, &id),
        move |browser, app, value| {
            let leaving = &mut browser.page.vault_queue.leaving;
            if let Some(at) = leaving.iter().position(|id| *id == gone) {
                leaving.swap_remove(at);
            }
            finish(browser, app, value);
        },
    );
}

pub fn change<T: Send + 'static>(
    browser: &mut Browser,
    work: impl FnOnce(&mut PageSettings) -> T + Send + 'static,
    finish: impl FnOnce(&mut Browser, &mut App, T) + 'static,
) {
    let start: Start = Box::new(move |browser| {
        let before = browser.settings.page.clone();
        let started = jobs::start(
            browser,
            "vault",
            move || {
                let mut after = before.clone();
                let value = work(&mut after);
                (before, after, value)
            },
            move |browser, app, (before, after, value)| {
                if before != after {
                    merge(&mut browser.settings.page, &before, after);
                    browser.changed();
                }
                match browser.page.vault_queue.waiting.pop_front() {
                    Some(next) => next(browser),
                    None => browser.page.vault_queue.busy = false,
                }
                finish(browser, app, value);
                if browser.quitting && !browser.page.vault_queue.busy {
                    browser.leave(app);
                }
            },
        );
        if !started {
            browser.page.vault_queue.busy = false;
        }
    });
    if std::mem::replace(&mut browser.page.vault_queue.busy, true) {
        browser.page.vault_queue.waiting.push_back(start);
    } else {
        start(browser);
    }
}

fn merge(now: &mut PageSettings, before: &PageSettings, after: PageSettings) {
    merge_list(&mut now.vault, &before.vault, after.vault, |entry| &entry.id);
    merge_list(&mut now.passkeys, &before.passkeys, after.passkeys, |entry| &entry.id);
    merge_list(&mut now.cards, &before.cards, after.cards, |card| &card.id);
}

fn merge_list<T: PartialEq>(now: &mut Vec<T>, before: &[T], after: Vec<T>, id: fn(&T) -> &String) {
    now.retain(|entry| {
        let listed = |list: &[T]| list.iter().any(|other| id(other) == id(entry));
        !listed(before) || listed(&after)
    });
    for entry in after {
        if before.contains(&entry) {
            continue;
        }
        match now.iter_mut().find(|other| id(other) == id(&entry)) {
            Some(slot) => *slot = entry,
            None => now.push(entry),
        }
    }
}

#[cfg(test)]
mod tests {
    use orbweave_core::VaultEntry;

    use super::*;

    fn entry(id: &str, username: &str) -> VaultEntry {
        VaultEntry { id: id.into(), origin: "https://example.com".into(), username: username.into(), totp: false, last_used_ms: None }
    }

    fn settings(entries: &[(&str, &str)]) -> PageSettings {
        PageSettings { vault: entries.iter().map(|(id, username)| entry(id, username)).collect(), ..PageSettings::default() }
    }

    #[test]
    fn a_late_change_keeps_what_happened_meanwhile() {
        let before = settings(&[("c1", "ada"), ("c2", "grace"), ("c3", "edsger")]);
        let after = settings(&[("c1", "ada"), ("c2", "hopper"), ("c4", "new")]);
        let mut now = settings(&[("c1", "lovelace"), ("c2", "grace"), ("c3", "edsger"), ("c5", "meanwhile")]);
        now.save_passwords = false;
        merge(&mut now, &before, after);
        assert_eq!(now.vault, settings(&[("c1", "lovelace"), ("c2", "hopper"), ("c5", "meanwhile"), ("c4", "new")]).vault);
        assert!(!now.save_passwords);
    }
}
