use crate::settings_browse::TabPolicy;

pub const AUDIO_GRACE_MS: i64 = 60_000;
pub const TICK_SECONDS: u64 = 30;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TabFacts {
    pub id: String,
    pub awake: bool,
    pub visible: bool,
    pub pinned: bool,
    pub loading: bool,
    pub agent: bool,
    pub keep_awake: bool,
    pub ephemeral: bool,
    pub audible: bool,
    pub last_audible_ms: Option<i64>,
    pub hidden_since_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    Asleep,
    Visible,
    Loading,
    Agent,
    KeepAwake,
    Ephemeral,
    Audio,
    Pinned,
}

impl Blocker {
    pub const fn as_str(self) -> &'static str {
        match self {
            Blocker::Asleep => "the tab is already asleep",
            Blocker::Visible => "the tab is visible",
            Blocker::Loading => "the tab is loading",
            Blocker::Agent => "an agent is working in the tab",
            Blocker::KeepAwake => "the tab is set to keep awake",
            Blocker::Ephemeral => "the tab is in an ephemeral Space",
            Blocker::Audio => "the tab is playing audio",
            Blocker::Pinned => "pinned tabs are set to never sleep",
        }
    }
}

pub fn blocker(policy: &TabPolicy, tab: &TabFacts, now_ms: i64, explicit: bool) -> Option<Blocker> {
    if !tab.awake {
        return Some(Blocker::Asleep);
    }
    if tab.visible {
        return Some(Blocker::Visible);
    }
    if tab.agent {
        return Some(Blocker::Agent);
    }
    if tab.ephemeral {
        return Some(Blocker::Ephemeral);
    }
    if explicit {
        return None;
    }
    if tab.loading {
        return Some(Blocker::Loading);
    }
    if tab.keep_awake {
        return Some(Blocker::KeepAwake);
    }
    let recently_audible = tab.audible || tab.last_audible_ms.is_some_and(|at| now_ms - at < AUDIO_GRACE_MS);
    if policy.never_sleep_audible && recently_audible {
        return Some(Blocker::Audio);
    }
    if policy.never_sleep_pinned && tab.pinned {
        return Some(Blocker::Pinned);
    }
    None
}

pub fn to_sleep(policy: &TabPolicy, tabs: &[TabFacts], now_ms: i64) -> Vec<String> {
    to_sleep_after(policy, tabs, now_ms, i64::from(policy.sleep_after_minutes) * 60_000)
}

pub fn to_sleep_after(policy: &TabPolicy, tabs: &[TabFacts], now_ms: i64, timeout_ms: i64) -> Vec<String> {
    if !policy.sleep_enabled {
        return Vec::new();
    }
    let mut eligible: Vec<&TabFacts> = tabs.iter().filter(|tab| blocker(policy, tab, now_ms, false).is_none()).collect();
    eligible.sort_by_key(|tab| tab.hidden_since_ms);
    let mut chosen: Vec<String> =
        eligible.iter().filter(|tab| now_ms - tab.hidden_since_ms >= timeout_ms).map(|tab| tab.id.clone()).collect();
    let awake = tabs.iter().filter(|tab| tab.awake).count();
    let limit = policy.max_awake_tabs.max(1) as usize;
    let mut remaining = awake.saturating_sub(chosen.len());
    for tab in eligible {
        if remaining <= limit {
            break;
        }
        if !chosen.contains(&tab.id) {
            chosen.push(tab.id.clone());
            remaining -= 1;
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn awake(id: &str, hidden_since_ms: i64) -> TabFacts {
        TabFacts { id: id.into(), awake: true, hidden_since_ms, ..TabFacts::default() }
    }

    #[test]
    fn hidden_tabs_sleep_after_the_timeout() {
        let policy = TabPolicy { sleep_after_minutes: 15, ..TabPolicy::default() };
        let now = 20 * 60_000;
        let tabs = vec![awake("t1", 0), awake("t2", 10 * 60_000)];
        assert_eq!(to_sleep(&policy, &tabs, now), vec!["t1".to_string()]);
        let off = TabPolicy { sleep_enabled: false, ..policy };
        assert!(to_sleep(&off, &tabs, now).is_empty());
    }

    #[test]
    fn a_timeout_in_milliseconds_overrides_the_minutes_setting() {
        let policy = TabPolicy { sleep_after_minutes: 15, ..TabPolicy::default() };
        let tabs = vec![awake("t1", 0), awake("t2", 4_000)];
        assert_eq!(to_sleep_after(&policy, &tabs, 5_000, 5_000), vec!["t1".to_string()]);
        assert!(to_sleep(&policy, &tabs, 5_000).is_empty());
    }

    #[test]
    fn the_awake_limit_sleeps_the_longest_hidden_first() {
        let policy = TabPolicy { sleep_after_minutes: 600, max_awake_tabs: 2, ..TabPolicy::default() };
        let mut visible = awake("t0", 0);
        visible.visible = true;
        let tabs = vec![visible, awake("t1", 300), awake("t2", 100), awake("t3", 200)];
        assert_eq!(to_sleep(&policy, &tabs, 1_000), vec!["t2".to_string(), "t3".to_string()]);
    }

    #[test]
    fn activity_blocks_timers_but_not_an_explicit_sleep() {
        let policy = TabPolicy::default();
        let mut tab = awake("t1", 0);
        tab.audible = true;
        assert_eq!(blocker(&policy, &tab, 10, false), Some(Blocker::Audio));
        assert_eq!(blocker(&policy, &tab, 10, true), None);
        tab.audible = false;
        tab.last_audible_ms = Some(0);
        assert_eq!(blocker(&policy, &tab, AUDIO_GRACE_MS - 1, false), Some(Blocker::Audio));
        assert_eq!(blocker(&policy, &tab, AUDIO_GRACE_MS + 1, false), None);
        tab.visible = true;
        assert_eq!(blocker(&policy, &tab, 0, true), Some(Blocker::Visible));
        let agent = TabFacts { agent: true, ..awake("t2", 0) };
        assert_eq!(blocker(&policy, &agent, 0, true), Some(Blocker::Agent));
        let pinned = TabFacts { pinned: true, ..awake("t3", 0) };
        assert_eq!(blocker(&TabPolicy { never_sleep_pinned: true, ..policy.clone() }, &pinned, 0, false), Some(Blocker::Pinned));
        assert_eq!(blocker(&policy, &pinned, 0, false), None);
    }
}
