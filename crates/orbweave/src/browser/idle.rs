use std::time::{Duration, Instant};

use orbweave_core::lifecycle::{AUDIO_GRACE_MS, TabFacts};
use orbweave_core::{Settings, State, TabPolicy};
use orbweave_platform::App;

use super::Browser;
use super::timers::{TimerId, Timers};
use crate::commands::{browse::lifecycle, surfaces::leases};

const LONGEST_WAIT: Duration = Duration::from_secs(3600);
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

#[derive(Debug, Default)]
pub struct Alarm {
    armed: Option<(TimerId, Instant)>,
}

impl Alarm {
    fn ring_within(&mut self, timers: &mut Timers, delay: Duration, job: fn(&mut Browser, &mut App)) {
        let at = Instant::now() + delay;
        if self.armed.is_some_and(|(_, armed)| armed <= at) {
            return;
        }
        if let Some((id, _)) = self.armed.take() {
            timers.cancel(id);
        }
        self.armed = Some((timers.after(delay, Box::new(job)), at));
    }
}

#[derive(Debug, Default)]
pub struct Idle {
    stirred: bool,
    sweep: Alarm,
    tick: Alarm,
}

impl Idle {
    pub fn stir(&mut self) {
        self.stirred = true;
    }

    pub fn settle(&mut self) {
        self.stirred = false;
    }

    fn arm(&mut self, timers: &mut Timers) {
        if std::mem::take(&mut self.stirred) {
            self.sweep.ring_within(timers, leases::SWEEP, sweep);
            self.tick.ring_within(timers, tick_interval(), tick);
        }
    }
}

pub fn watch(browser: &mut Browser, app: &mut App, job: impl FnOnce(&mut Browser, &mut App)) {
    browser.idle.stir();
    job(browser, app);
    browser.idle.arm(&mut browser.timers);
}

fn tick_interval() -> Duration {
    lifecycle::tick_interval(crate::bench::tab_sleep_after_s())
}

fn until(due_ms: i64, now_ms: i64) -> Duration {
    Duration::from_millis(u64::try_from(due_ms.saturating_sub(now_ms)).unwrap_or(0))
}

fn sweep(browser: &mut Browser, app: &mut App) {
    browser.idle.settle();
    browser.idle.sweep.armed = None;
    leases::sweep(browser, app);
    if let Some(due) = browser.agents.leases.iter().map(|lease| lease.expires_ms).min() {
        let delay = until(due, orbweave_sys::now_ms()).min(LONGEST_WAIT);
        browser.idle.sweep.ring_within(&mut browser.timers, delay, sweep);
    }
}

fn tick(browser: &mut Browser, app: &mut App) {
    browser.idle.settle();
    browser.idle.tick.armed = None;
    let now = orbweave_sys::now_ms();
    lifecycle::tick(browser, app, now);
    let shown = browser.windows.visible_tabs();
    let awake: Vec<TabFacts> = browser.tabs.live_ids().iter().filter_map(|tab| lifecycle::facts(browser, tab)).collect();
    let timeout_ms = lifecycle::sleep_timeout_ms(&browser.settings.tabs, crate::bench::tab_sleep_after_s());
    let sleep = next_sleep(&browser.settings.tabs, &awake, now, timeout_ms);
    if let Some(due) = [sleep, next_archive(&browser.state, &browser.settings, &shown)].into_iter().flatten().min() {
        let delay = until(due, now).clamp(tick_interval(), LONGEST_WAIT);
        browser.idle.tick.ring_within(&mut browser.timers, delay, tick);
    }
}

fn next_sleep(policy: &TabPolicy, awake: &[TabFacts], now_ms: i64, timeout_ms: i64) -> Option<i64> {
    if !policy.sleep_enabled {
        return None;
    }
    let crowded = awake.len() > policy.max_awake_tabs.max(1) as usize;
    awake
        .iter()
        .filter(|tab| !(tab.visible || tab.agent || tab.ephemeral || tab.keep_awake || (policy.never_sleep_pinned && tab.pinned)))
        .map(|tab| {
            if crowded || tab.loading || tab.audible {
                return now_ms;
            }
            let quiet = tab.last_audible_ms.filter(|_| policy.never_sleep_audible).map_or(0, |at| at + AUDIO_GRACE_MS);
            tab.hidden_since_ms.saturating_add(timeout_ms).max(quiet)
        })
        .min()
}

fn next_archive(state: &State, settings: &Settings, shown: &[String]) -> Option<i64> {
    let policy = &settings.tabs;
    let stale = state.spaces.iter().filter(|_| policy.archive_enabled).flat_map(|space| {
        let hours = i64::from(space.archive_after_hours.unwrap_or(policy.archive_after_hours));
        space
            .tabs()
            .into_iter()
            .filter(move |tab| hours > 0 && tab.is_user_tab() && !tab.keep_awake && !space.is_pinned(&tab.id))
            .filter(|tab| space.active_tab.as_ref() != Some(&tab.id) && !shown.contains(&tab.id) && space.split_of(&tab.id).is_none())
            .map(move |tab| tab.last_active_ms.saturating_add(hours * HOUR_MS + 1))
    });
    let expired = state.archive.iter().map(|entry| entry.archived_ms.saturating_add(i64::from(policy.archive_keep_days) * DAY_MS + 1));
    stale.chain(expired).min()
}

#[cfg(test)]
mod tests {
    use orbweave_core::{Section, Tab};

    use super::*;

    const NOW: i64 = 1_000_000_000;
    const TIMEOUT: i64 = 900_000;

    fn hidden(id: &str) -> TabFacts {
        TabFacts { id: id.into(), awake: true, hidden_since_ms: NOW, ..TabFacts::default() }
    }

    fn visible(id: &str) -> TabFacts {
        TabFacts { visible: true, ..hidden(id) }
    }

    #[test]
    fn an_idle_browser_schedules_no_repeating_timer() {
        let (mut idle, mut timers) = (Idle::default(), Timers::default());
        idle.arm(&mut timers);
        assert_eq!(timers.pending(), 0);
        idle.stir();
        idle.arm(&mut timers);
        assert_eq!(timers.pending(), 2);
        for _ in 0..100 {
            idle.stir();
            idle.arm(&mut timers);
        }
        assert_eq!(timers.pending(), 2);
        idle.stir();
        idle.settle();
        (idle.sweep, idle.tick, timers) = (Alarm::default(), Alarm::default(), Timers::default());
        idle.arm(&mut timers);
        assert_eq!(timers.pending(), 0);
    }

    #[test]
    fn an_alarm_moves_only_to_an_earlier_time() {
        let (mut alarm, mut timers) = (Alarm::default(), Timers::default());
        alarm.ring_within(&mut timers, Duration::from_secs(1000), tick);
        let first = alarm.armed;
        alarm.ring_within(&mut timers, Duration::from_secs(2000), tick);
        assert_eq!(alarm.armed, first);
        alarm.ring_within(&mut timers, Duration::from_secs(10), tick);
        assert_ne!(alarm.armed, first);
        assert_eq!(timers.pending(), 1);
    }

    #[test]
    fn a_browser_with_only_a_visible_tab_has_no_deadline() {
        let settings = Settings::default();
        let mut state = State::default();
        let space = state.spaces[0].id.clone();
        let tab = state.open_tab(&space, Tab::new("https://a.test/"), Section::Today, None, None).unwrap();
        state.spaces[0].active_tab = Some(tab.clone());
        assert_eq!(next_archive(&state, &settings, &[tab]), None);
        assert_eq!(next_sleep(&settings.tabs, &[visible("t1")], NOW, TIMEOUT), None);
    }

    #[test]
    fn the_next_sleep_is_the_earliest_hidden_tab_that_may_sleep() {
        let policy = TabPolicy::default();
        let earlier = TabFacts { hidden_since_ms: NOW - 1000, ..hidden("t2") };
        let agent = TabFacts { agent: true, hidden_since_ms: 0, ..hidden("t3") };
        let tabs = [visible("t1"), hidden("t4"), earlier.clone(), agent];
        assert_eq!(next_sleep(&policy, &tabs, NOW, TIMEOUT), Some(NOW - 1000 + TIMEOUT));
        let off = TabPolicy { sleep_enabled: false, ..policy.clone() };
        assert_eq!(next_sleep(&off, &tabs, NOW, TIMEOUT), None);
        let one = TabPolicy { max_awake_tabs: 1, ..policy.clone() };
        assert_eq!(next_sleep(&one, &tabs, NOW, TIMEOUT), Some(NOW));
        let busy = [TabFacts { loading: true, ..earlier }];
        assert_eq!(next_sleep(&policy, &busy, NOW, TIMEOUT), Some(NOW));
        let quiet = [TabFacts { last_audible_ms: Some(NOW + TIMEOUT), ..hidden("t5") }];
        assert_eq!(next_sleep(&policy, &quiet, NOW, TIMEOUT), Some(NOW + TIMEOUT + AUDIO_GRACE_MS));
    }

    #[test]
    fn the_next_archive_run_matches_when_tabs_go_stale() {
        let mut settings = Settings::default();
        settings.tabs.archive_after_hours = 1;
        let mut state = State::default();
        let space = state.spaces[0].id.clone();
        for (url, section) in [("https://a.test/", Section::Today), ("https://b.test/", Section::Pinned)] {
            let tab = Tab { last_active_ms: NOW, ..Tab::new(url) };
            state.open_tab(&space, tab, section, None, None).unwrap();
        }
        state.spaces[0].active_tab = None;
        let due = next_archive(&state, &settings, &[]).unwrap();
        assert!(state.stale_tabs(1, due - 1, &[]).is_empty());
        let stale = state.stale_tabs(1, due, &[]);
        assert_eq!(stale.len(), 1);
        state.archive_tab(&stale[0], due).unwrap();
        let pruned = next_archive(&state, &settings, &[]).unwrap();
        let keep_ms = i64::from(settings.tabs.archive_keep_days) * DAY_MS;
        state.prune_archive(keep_ms, pruned - 1);
        assert_eq!(state.archive.len(), 1);
        state.prune_archive(keep_ms, pruned);
        assert!(state.archive.is_empty());
        assert_eq!(next_archive(&state, &settings, &[]), None);
    }
}
