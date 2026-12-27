use std::hash::{DefaultHasher, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use orbweave_core::history::Settling;
use orbweave_core::store::{Loaded, SETTINGS_FILE, STATE_FILE, Source, Store};
use orbweave_core::{Node, Settings, State};

use super::Browser;
use crate::commands::browse::downloads::Download;
use crate::commands::browse::{downloads, lifecycle};

pub const SAVE_DELAY: Duration = Duration::from_millis(800);

const SESSIONS_DELAY: Duration = Duration::from_secs(10);
const RETRY_DELAY: Duration = Duration::from_secs(5);

pub struct Persist {
    store: Store,
    troubles: Vec<String>,
    failing: bool,
    dirty: bool,
    went_back: bool,
    clearing: bool,
    scheduled: bool,
    sessions_scheduled: bool,
    saving: Option<bool>,
    saved: Arc<Mutex<Saved>>,
    disk: Disk,
}

#[derive(Default)]
struct Saved {
    state: Option<u64>,
    settings: Option<u64>,
    downloads: Option<u64>,
}

type Write = Box<dyn FnOnce() + Send>;

struct Disk(Sender<Write>);

impl Disk {
    fn start() -> Self {
        let (queue, waiting) = channel::<Write>();
        let started = std::thread::Builder::new().name("disk".into()).spawn(move || waiting.into_iter().for_each(|write| write()));
        if let Err(error) = started {
            eprintln!("orbweave: cannot start the thread that saves: {error}");
        }
        Self(queue)
    }

    fn queue(&self, write: impl FnOnce() + Send + 'static) {
        if let Err(refused) = self.0.send(Box::new(write)) {
            (refused.0)();
        }
    }

    fn settle(&self) {
        let (done, settled) = channel();
        self.queue(move || _ = done.send(()));
        let _ = settled.recv();
    }
}

type Failed = Option<(&'static str, std::io::Error)>;

struct Snapshot {
    store: Store,
    saved: Arc<Mutex<Saved>>,
    state: State,
    settings: Settings,
    downloads: Vec<Download>,
    history: std::io::Result<Option<Settling>>,
    clearing: bool,
}

impl Snapshot {
    fn write(self) -> Failed {
        let store = &self.store;
        let mut saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        let written = [
            ("your tabs", save_changed(&mut saved.state, &self.state, |state| store.save_state(state))),
            ("your settings", save_changed(&mut saved.settings, &self.settings, |settings| store.save_settings(settings))),
            (
                "your downloads list",
                save_changed(&mut saved.downloads, &self.downloads, |list| store.save(downloads::DOWNLOADS_FILE, list)),
            ),
            ("your history", self.history.and_then(|settling| settling.map_or(Ok(()), Settling::run))),
            ("your cleared lists", if self.clearing { renew_copies(store) } else { Ok(()) }),
        ];
        written.into_iter().find_map(|(what, result)| result.err().map(|error| (what, error)))
    }
}

fn renew_copies(store: &Store) -> std::io::Result<()> {
    [STATE_FILE, downloads::DOWNLOADS_FILE, lifecycle::HISTORY_FILE].into_iter().try_for_each(|name| store.renew_copy(name))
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

pub fn digest(value: &impl serde::Serialize) -> Option<u64> {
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
            went_back: false,
            clearing: false,
            scheduled: false,
            sessions_scheduled: false,
            saving: None,
            saved: Arc::default(),
            disk: Disk::start(),
        }
    }

    pub fn save_later(&self, what: &'static str, save: impl FnOnce(&Store) -> std::io::Result<()> + Send + 'static) {
        let store = self.store.clone();
        self.disk.queue(move || {
            if let Err(error) = save(&store) {
                eprintln!("orbweave: saving {what} failed: {error}");
            }
        });
    }

    pub fn settle(&self) {
        self.disk.settle();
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
        self.went_back = state.trouble("").or(settings.trouble("")).is_some();
        self.dirty = self.went_back;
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

    pub fn went_back(&self) -> bool {
        self.went_back
    }

    pub fn unsaved(&self) -> bool {
        self.dirty || self.saving.is_some()
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn clear_copies(&mut self) {
        self.clearing = true;
        self.dirty = true;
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
    if !browser.persist.dirty || browser.persist.scheduled || browser.persist.saving.is_some() {
        return;
    }
    browser.persist.scheduled = true;
    let delay = if browser.persist.failing { RETRY_DELAY } else { SAVE_DELAY };
    browser.timers.after(
        delay,
        Box::new(|browser, _app| {
            browser.persist.scheduled = false;
            save(browser);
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

fn snapshot(browser: &mut Browser) -> Snapshot {
    super::windows::remember(browser);
    let persist = &mut browser.persist;
    persist.dirty = false;
    Snapshot {
        store: persist.store.clone(),
        saved: persist.saved.clone(),
        state: persistable(&browser.state),
        settings: browser.settings.clone(),
        downloads: browser.browse.downloads.saved(),
        history: browser.browse.history.settling(),
        clearing: std::mem::take(&mut persist.clearing),
    }
}

pub fn save(browser: &mut Browser) {
    if !browser.persist.dirty || browser.persist.saving.is_some() {
        return;
    }
    let snapshot = snapshot(browser);
    let clearing = snapshot.clearing;
    let proxy = browser.proxy();
    browser.persist.saving = Some(clearing);
    browser.persist.disk.queue(move || {
        let failed = snapshot.write();
        proxy.send(Box::new(move |app| {
            super::with(app, move |browser, _app| {
                browser.persist.saving = None;
                conclude(browser, failed, clearing);
            });
        }));
    });
}

pub fn finish(browser: &mut Browser) {
    if let Some(clearing) = browser.persist.saving.take() {
        browser.persist.dirty = true;
        browser.persist.clearing |= clearing;
    }
    if browser.persist.dirty {
        let snapshot = snapshot(browser);
        browser.persist.disk.settle();
        let clearing = snapshot.clearing;
        let failed = snapshot.write();
        conclude(browser, failed, clearing);
    }
    browser.persist.disk.settle();
}

fn conclude(browser: &mut Browser, failed: Failed, clearing: bool) {
    let persist = &mut browser.persist;
    persist.dirty |= failed.is_some();
    persist.clearing |= clearing && failed.is_some();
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
