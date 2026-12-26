use std::hash::{DefaultHasher, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use orbweave_core::store::{Loaded, SETTINGS_FILE, STATE_FILE, Source, Store};
use orbweave_core::{Node, Settings, State};

use super::Browser;
use crate::commands::browse::{downloads, lifecycle};

pub const SAVE_DELAY: Duration = Duration::from_millis(800);

const SESSIONS_DELAY: Duration = Duration::from_secs(10);
const RETRY_DELAY: Duration = Duration::from_secs(5);

pub struct Persist {
    store: Store,
    troubles: Vec<String>,
    failing: bool,
    dirty: bool,
    clearing: bool,
    scheduled: bool,
    sessions_scheduled: bool,
    state: Option<u64>,
    settings: Option<u64>,
    downloads: Option<u64>,
}

struct Digest(DefaultHasher);

impl std::io::Write for Digest {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn digest(value: &impl serde::Serialize) -> Option<u64> {
    let mut digest = Digest(DefaultHasher::new());
    serde_json::to_writer(&mut digest, value).ok()?;
    Some(digest.0.finish())
}

fn save_changed<T: serde::Serialize>(
    saved: &mut Option<u64>,
    value: &T,
    save: impl FnOnce(&T) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let now = digest(value);
    if now.is_some() && *saved == now {
        return Ok(());
    }
    *saved = None;
    save(value)?;
    *saved = now;
    Ok(())
}

impl Persist {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            store: Store::new(dir),
            troubles: Vec::new(),
            failing: false,
            dirty: false,
            clearing: false,
            scheduled: false,
            sessions_scheduled: false,
            state: None,
            settings: None,
            downloads: None,
        }
    }

    pub fn dir(&self) -> &std::path::Path {
        self.store.dir()
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn load(&mut self) -> (State, Settings) {
        orbweave_sys::paths::clear_unfinished(self.store.dir());
        orbweave_sys::paths::clear_unfinished(&orbweave_sys::paths::backups_dir());
        let state = self.store.load_state();
        let newer = matches!(state, Loaded::Recovered { source: Source::Newer, .. });
        let settings = self.store.load_settings();
        if newer && let Err(error) = self.store.copy_aside(SETTINGS_FILE, "newer") {
            eprintln!("orbweave: keeping a copy of the newer settings failed: {error}");
        }
        self.dirty = state.trouble("").or(settings.trouble("")).is_some();
        for trouble in [state.trouble("tabs and Spaces"), settings.trouble("settings")].into_iter().flatten() {
            self.report(trouble);
        }
        (state.into_inner(), settings.into_inner())
    }

    pub fn report(&mut self, trouble: String) {
        eprintln!("orbweave: {trouble}");
        self.troubles.push(trouble);
    }

    pub fn take_troubles(&mut self) -> Option<String> {
        (!self.troubles.is_empty()).then(|| std::mem::take(&mut self.troubles).join(" "))
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn clear_copies(&mut self) {
        self.clearing = true;
        self.dirty = true;
    }

    fn renew_copies(&mut self) -> std::io::Result<()> {
        if self.clearing {
            for name in [STATE_FILE, downloads::DOWNLOADS_FILE, lifecycle::HISTORY_FILE] {
                self.store.renew_copy(name)?;
            }
            self.clearing = false;
        }
        Ok(())
    }
}

fn keep(node: &Node) -> bool {
    match node {
        Node::Tab(tab) => !tab.background,
        Node::Folder(_) => true,
    }
}

fn prune(nodes: &mut Vec<Node>) {
    nodes.retain(keep);
    for node in nodes {
        if let Node::Folder(folder) = node {
            prune(&mut folder.children);
        }
    }
}

pub fn persistable(state: &State) -> State {
    let mut copy = state.clone();
    let ephemeral: Vec<String> = copy.spaces.iter().filter(|space| space.ephemeral).map(|space| space.id.clone()).collect();
    copy.spaces.retain(|space| !space.ephemeral);
    copy.closed.retain(|entry| !ephemeral.contains(&entry.space_id));
    copy.archive.retain(|entry| !ephemeral.contains(&entry.space_id));
    if copy.spaces.is_empty() {
        return State::default();
    }
    if copy.space(&copy.active_space).is_none() {
        copy.active_space = copy.spaces[0].id.clone();
    }
    for space in &mut copy.spaces {
        prune(&mut space.pinned);
        prune(&mut space.today);
        if space.active_tab.as_deref().is_some_and(|id| space.tab(id).is_none()) {
            space.active_tab = None;
        }
    }
    copy.sanitize();
    let known: Vec<bool> =
        copy.windows.iter().map(|window| window.active_tab.as_deref().is_some_and(|tab| copy.find_tab(tab).is_some())).collect();
    let mut known = known.into_iter();
    copy.windows.retain(|_| known.next().unwrap_or(false));
    copy
}

pub fn schedule(browser: &mut Browser) {
    if !browser.persist.dirty || browser.persist.scheduled {
        return;
    }
    browser.persist.scheduled = true;
    let delay = if browser.persist.failing { RETRY_DELAY } else { SAVE_DELAY };
    browser.timers.after(
        delay,
        Box::new(|browser, _app| {
            browser.persist.scheduled = false;
            flush(browser);
        }),
    );
    schedule_sessions(browser);
}

fn schedule_sessions(browser: &mut Browser) {
    if std::mem::replace(&mut browser.persist.sessions_scheduled, true) {
        return;
    }
    browser.timers.after(
        SESSIONS_DELAY,
        Box::new(|browser, app| {
            browser.persist.sessions_scheduled = false;
            browser.idle.settle();
            crate::commands::browse::lifecycle::save_sessions(browser, app);
        }),
    );
}

pub fn flush(browser: &mut Browser) {
    if !browser.persist.dirty {
        return;
    }
    super::windows::remember(browser);
    let state = persistable(&browser.state);
    let downloads = browser.browse.downloads.saved();
    let persist = &mut browser.persist;
    let store = &persist.store;
    let saved = [
        ("your tabs", save_changed(&mut persist.state, &state, |state| store.save_state(state))),
        ("your settings", save_changed(&mut persist.settings, &browser.settings, |settings| store.save_settings(settings))),
        ("your downloads list", save_changed(&mut persist.downloads, &downloads, |list| store.save(downloads::DOWNLOADS_FILE, list))),
        ("your history", browser.browse.history.flush()),
    ];
    let cleared = ("your cleared lists", browser.persist.renew_copies());
    let failed = saved.into_iter().chain([cleared]).find_map(|(what, result)| result.err().map(|error| (what, error)));
    let persist = &mut browser.persist;
    persist.dirty = failed.is_some();
    let first = failed.is_some() && !persist.failing;
    persist.failing = failed.is_some();
    if let Some((what, error)) = failed.filter(|_| first) {
        persist.report(format!("orbweave cannot save {what}: {error}. It tries again every few seconds while it is open."));
        browser.windows.mark_dirty();
    }
    crate::commands::data::sync::noticed(browser);
}

#[cfg(test)]
mod tests {
    use orbweave_core::{Section, Tab};

    use super::*;

    #[test]
    fn only_a_changed_value_is_written_and_a_failed_write_is_tried_again() {
        let (mut saved, mut writes) = (None, 0);
        let mut save = |value: &str, works: bool| {
            let result = save_changed(&mut saved, &value.to_owned(), |_| {
                writes += 1;
                if works { Ok(()) } else { Err(std::io::Error::other("full")) }
            });
            (result.is_ok(), writes)
        };
        assert_eq!(
            [save("a", true), save("a", true), save("b", false), save("b", true), save("a", true)],
            [(true, 1), (true, 1), (false, 2), (true, 3), (true, 4)]
        );
    }

    #[test]
    fn agent_tabs_and_ephemeral_spaces_are_never_written() {
        let mut state = State::default();
        let space = state.spaces[0].id.clone();
        let kept = state.open_tab(&space, Tab::new("https://a.test/"), Section::Today, None, None).unwrap();
        let agent = Tab { background: true, ..Tab::new("https://b.test/") };
        let dropped = state.open_tab(&space, agent, Section::Today, None, None).unwrap();
        state.spaces[0].active_tab = Some(dropped.clone());
        let scratch = state.add_space("Scratch", "x");
        state.space_mut(&scratch).unwrap().ephemeral = true;
        let saved = persistable(&state);
        assert!(saved.find_tab(&kept).is_some());
        assert!(saved.find_tab(&dropped).is_none());
        assert_eq!(saved.spaces[0].active_tab, None);
        assert!(saved.space(&scratch).is_none());
    }

    #[test]
    fn closed_tabs_of_an_ephemeral_space_are_never_written() {
        let mut state = State::default();
        let scratch = state.add_space("Scratch", "x");
        state.space_mut(&scratch).unwrap().ephemeral = true;
        for space in [state.spaces[0].id.clone(), scratch] {
            let tab = state.open_tab(&space, Tab::new(format!("https://{space}.test/")), Section::Today, None, None).unwrap();
            state.windows.push(orbweave_core::SavedWindow { active_tab: Some(tab.clone()) });
            let closed = state.open_tab(&space, Tab::new("https://closed.test/"), Section::Today, None, None).unwrap();
            state.archive_with(&closed, 1, true).unwrap();
        }
        let saved = persistable(&state);
        assert_eq!((saved.closed.len(), saved.archive.len(), saved.windows.len()), (1, 1, 1));
    }
}
