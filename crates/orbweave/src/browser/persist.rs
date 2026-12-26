use std::path::PathBuf;
use std::time::Duration;

use orbweave_core::store::Store;
use orbweave_core::{Node, Settings, State};

use super::Browser;

pub const SAVE_DELAY: Duration = Duration::from_millis(800);

pub struct Persist {
    store: Store,
    dirty: bool,
    scheduled: bool,
}

impl Persist {
    pub fn new(dir: PathBuf) -> Self {
        Self { store: Store::new(dir), dirty: false, scheduled: false }
    }

    pub fn dir(&self) -> &std::path::Path {
        self.store.dir()
    }

    pub fn load(&self) -> (State, Settings) {
        (self.store.load_state().into_inner(), self.store.load_settings().into_inner())
    }

    pub fn mark_dirty(&mut self) {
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
    copy.spaces.retain(|space| !space.ephemeral);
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
    copy
}

pub fn schedule(browser: &mut Browser) {
    if !browser.persist.dirty || browser.persist.scheduled {
        return;
    }
    browser.persist.scheduled = true;
    browser.timers.after(
        SAVE_DELAY,
        Box::new(|browser, _app| {
            browser.persist.scheduled = false;
            flush(browser);
        }),
    );
}

pub fn flush(browser: &mut Browser) {
    if !browser.persist.dirty {
        return;
    }
    browser.persist.dirty = false;
    if let Err(error) = browser.persist.store.save_state(&persistable(&browser.state)) {
        eprintln!("orbweave: saving state failed: {error}");
    }
    if let Err(error) = browser.persist.store.save_settings(&browser.settings) {
        eprintln!("orbweave: saving settings failed: {error}");
    }
    crate::commands::data::sync::noticed(browser);
}

#[cfg(test)]
mod tests {
    use orbweave_core::{Section, Tab};

    use super::*;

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
}
