use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::store::{Source, previous_path, set_aside, trouble};

pub const HISTORY_FILE: &str = "history.jsonl";
pub const VISIT_LIMIT: usize = 100_000;
const DAY_MS: f64 = 86_400_000.0;
const COPY_EVERY_MS: i64 = 86_400_000;
const SAME_LOAD_MS: u64 = 2_000;
const MAX_WORDS: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Visit {
    pub url: String,
    #[serde(default)]
    pub title: String,
    pub space: String,
    pub at_ms: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub space: String,
    pub last_ms: i64,
    pub visits: u32,
    pub score: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query<'a> {
    pub text: &'a str,
    pub spaces: Option<&'a [String]>,
    pub since_ms: Option<i64>,
    pub limit: usize,
}

#[derive(Debug, Default)]
pub struct History {
    path: Option<PathBuf>,
    visits: Vec<Visit>,
    unwritten: Vec<String>,
    disk: Arc<OnDisk>,
}

#[derive(Debug, Default)]
struct OnDisk {
    unsynced: AtomicBool,
    copied_ms: Mutex<i64>,
}

impl OnDisk {
    fn copied_ms(&self) -> MutexGuard<'_, i64> {
        self.copied_ms.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
pub struct Settling {
    path: PathBuf,
    disk: Arc<OnDisk>,
    now_ms: i64,
}

impl Settling {
    pub fn run(self) -> std::io::Result<()> {
        if self.disk.unsynced.swap(false, Ordering::SeqCst) {
            let synced = std::fs::OpenOptions::new().append(true).open(&self.path).and_then(|file| file.sync_data());
            if synced.is_err() {
                self.disk.unsynced.store(true, Ordering::SeqCst);
            }
            synced?;
        }
        let _ = copy(&self.path, &mut self.disk.copied_ms(), self.now_ms);
        Ok(())
    }
}

fn copy(path: &Path, copied_ms: &mut i64, now_ms: i64) -> std::io::Result<()> {
    if now_ms - *copied_ms >= COPY_EVERY_MS {
        orbweave_sys::paths::write_atomic(&previous_path(path), &std::fs::read(path)?)?;
        *copied_ms = now_ms;
    }
    Ok(())
}

fn push(visits: &mut Vec<Visit>, visit: Visit) -> bool {
    match visits.last_mut() {
        Some(last) if last.url == visit.url && last.space == visit.space && visit.at_ms.abs_diff(last.at_ms) < SAME_LOAD_MS => {
            last.title = visit.title;
            false
        }
        _ => {
            visits.push(visit);
            true
        }
    }
}

fn parse(bytes: &[u8]) -> (Vec<Visit>, bool) {
    let mut visits = Vec::new();
    let mut damaged = false;
    for line in bytes.split(|byte| *byte == b'\n').filter(|line| !line.is_empty()) {
        match serde_json::from_slice(line) {
            Ok(visit) => {
                push(&mut visits, visit);
            }
            Err(_) => damaged = true,
        }
    }
    (visits, damaged)
}

fn size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|meta| meta.len())
}

fn modified_ms(path: &Path) -> i64 {
    let since = std::fs::metadata(path).and_then(|meta| meta.modified()).ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    since.and_then(|since| i64::try_from(since.as_millis()).ok()).unwrap_or(0)
}

fn body(visits: &[Visit]) -> std::io::Result<Vec<u8>> {
    let mut body = Vec::new();
    for visit in visits {
        serde_json::to_writer(&mut body, visit).map_err(std::io::Error::other)?;
        body.push(b'\n');
    }
    Ok(body)
}

pub fn recordable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")) && !lower.trim().is_empty()
}

fn word_score(word: &str, title: &str, url: &str) -> Option<f64> {
    let title_words = title.split(|c: char| !c.is_alphanumeric());
    let mut best: Option<f64> = None;
    let mut consider = |score: f64| best = Some(best.map_or(score, |b: f64| b.max(score)));
    for candidate in title_words {
        if candidate == word {
            consider(4.0);
        } else if candidate.starts_with(word) {
            consider(3.0);
        }
    }
    if title.contains(word) {
        consider(2.0);
    }
    let host = url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or_default();
    if host.trim_start_matches("www.").starts_with(word) {
        consider(2.5);
    } else if url.contains(word) {
        consider(1.0);
    }
    best
}

fn words_of(query: &str) -> Vec<String> {
    query.split_whitespace().take(MAX_WORDS).map(str::to_lowercase).collect()
}

fn words_score(words: &[String], title: &str, url: &str) -> Option<f64> {
    let title = title.to_lowercase();
    let url = url.to_lowercase();
    let total = words.iter().map(|word| word_score(word, &title, &url)).sum::<Option<f64>>()?;
    (!words.is_empty()).then_some(total)
}

pub fn match_score(query: &str, title: &str, url: &str) -> Option<f64> {
    words_score(&words_of(query), title, url)
}

impl History {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn open(path: PathBuf) -> (Self, Option<String>) {
        let _ = orbweave_sys::paths::mend_last_line(&path, |line| serde_json::from_slice::<Visit>(line).is_ok());
        let previous = previous_path(&path);
        let copied = size(&previous);
        let read = std::fs::read(&path);
        let (mut visits, broken) = read.as_deref().map(parse).unwrap_or_default();
        let unreadable = read.as_ref().is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound);
        let shrunk = copied.is_some_and(|copied| copied > read.as_ref().map_or(0, |bytes| bytes.len() as u64));
        let mut told = None;
        if broken || unreadable || shrunk {
            let kept = set_aside(&path, "corrupt");
            let (mut older, _) = std::fs::read(&previous).as_deref().map(parse).unwrap_or_default();
            let source = if older.is_empty() && visits.is_empty() { Source::Nothing } else { Source::LastGood };
            let last_copied = older.last().map_or(i64::MIN, |visit| visit.at_ms);
            let known: std::collections::HashSet<(String, i64)> = older.iter().map(|visit| (visit.url.clone(), visit.at_ms)).collect();
            visits.retain(|visit| visit.at_ms > last_copied || !known.contains(&(visit.url.clone(), visit.at_ms)));
            older.append(&mut visits);
            older.sort_by_key(|visit| visit.at_ms);
            visits = older;
            told = Some(trouble("history", kept.as_deref(), source));
        }
        let full = visits.len() > VISIT_LIMIT;
        if full {
            visits.drain(..visits.len() - VISIT_LIMIT);
        }
        let disk = OnDisk { copied_ms: Mutex::new(copied.map_or(0, |_| modified_ms(&previous))), ..OnDisk::default() };
        let mut history = Self { disk: Arc::new(disk), path: Some(path), visits, ..Self::default() };
        let written = match told {
            Some(_) => history.write_all().and_then(|()| history.rewrite()),
            None if full => history.rewrite(),
            None => history.flush(),
        };
        if let Err(error) = written {
            eprintln!("orbweave: writing history failed: {error}");
        }
        (history, told)
    }

    pub fn len(&self) -> usize {
        self.visits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.visits.is_empty()
    }

    pub fn visits(&self) -> &[Visit] {
        &self.visits
    }

    pub fn record(&mut self, visit: Visit) -> std::io::Result<bool> {
        if !recordable(&visit.url) {
            return Ok(false);
        }
        let line = serde_json::to_string(&visit).map_err(std::io::Error::other)?;
        let same_title = self.visits.last().is_some_and(|last| last.title == visit.title);
        let added = push(&mut self.visits, visit);
        if self.visits.len() > VISIT_LIMIT {
            self.visits.drain(..self.visits.len() - VISIT_LIMIT);
        }
        if self.path.is_some() && (added || !same_title) {
            self.unwritten.push(line);
            self.write_lines()?;
        }
        Ok(added)
    }

    fn write_lines(&mut self) -> std::io::Result<()> {
        let Some(path) = self.path.as_deref().filter(|_| !self.unwritten.is_empty()) else {
            return Ok(());
        };
        orbweave_sys::paths::append_line(path, &self.unwritten.join("\n"))?;
        self.unwritten.clear();
        self.disk.unsynced.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn settling(&mut self) -> std::io::Result<Option<Settling>> {
        self.write_lines()?;
        let path = self.path.clone().filter(|_| !self.visits.is_empty());
        Ok(path.map(|path| Settling { path, disk: self.disk.clone(), now_ms: orbweave_sys::now_ms() }))
    }

    pub fn flush(&mut self) -> std::io::Result<()> {
        self.settling()?.map_or(Ok(()), Settling::run)
    }

    pub fn search(&self, query: &Query<'_>, now_ms: i64) -> Vec<Hit> {
        let words = words_of(query.text);
        let mut grouped: HashMap<(&str, &str), Hit> = HashMap::new();
        for visit in &self.visits {
            if query.spaces.is_some_and(|spaces| !spaces.contains(&visit.space)) {
                continue;
            }
            if query.since_ms.is_some_and(|since| visit.at_ms < since) {
                continue;
            }
            let entry = grouped.entry((visit.url.as_str(), visit.space.as_str())).or_insert_with(|| Hit {
                url: visit.url.clone(),
                title: visit.title.clone(),
                space: visit.space.clone(),
                last_ms: visit.at_ms,
                visits: 0,
                score: 0.0,
            });
            entry.visits += 1;
            if visit.at_ms >= entry.last_ms {
                entry.last_ms = visit.at_ms;
                if !visit.title.is_empty() {
                    entry.title = visit.title.clone();
                }
            }
        }
        let mut hits: Vec<Hit> = grouped
            .into_values()
            .filter_map(|mut hit| {
                let matched = if words.is_empty() { 0.0 } else { words_score(&words, &hit.title, &hit.url)? };
                let age_days = (now_ms.saturating_sub(hit.last_ms).max(0) as f64) / DAY_MS;
                hit.score = matched + 1.5 * f64::from(hit.visits).ln_1p() + 2.0 * (-age_days / 14.0).exp();
                Some(hit)
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.last_ms.cmp(&a.last_ms)));
        hits.truncate(if query.limit == 0 { 20 } else { query.limit });
        hits
    }

    pub fn clear(&mut self, spaces: Option<&[String]>, since_ms: Option<i64>, url: Option<&str>) -> std::io::Result<usize> {
        let forgotten = |visit: &Visit| {
            spaces.is_none_or(|spaces| spaces.contains(&visit.space))
                && since_ms.is_none_or(|since| visit.at_ms >= since)
                && url.is_none_or(|url| visit.url == url)
        };
        let kept: Vec<Visit> = self.visits.iter().filter(|visit| !forgotten(visit)).cloned().collect();
        let removed = self.visits.len() - kept.len();
        if removed > 0 {
            let before = std::mem::replace(&mut self.visits, kept);
            if let Err(error) = self.rewrite() {
                self.visits = before;
                return Err(error);
            }
        }
        Ok(removed)
    }

    pub fn merge(&mut self, visits: impl IntoIterator<Item = Visit>) -> std::io::Result<usize> {
        let mut known: HashSet<(String, String, i64)> =
            self.visits.iter().map(|visit| (visit.url.clone(), visit.space.clone(), visit.at_ms)).collect();
        let fresh: Vec<Visit> = visits
            .into_iter()
            .filter(|visit| recordable(&visit.url) && known.insert((visit.url.clone(), visit.space.clone(), visit.at_ms)))
            .collect();
        let added = fresh.len();
        if added > 0 {
            self.visits.extend(fresh);
            self.visits.sort_by_key(|visit| visit.at_ms);
            self.visits.drain(..self.visits.len().saturating_sub(VISIT_LIMIT));
            self.rewrite()?;
        }
        Ok(added)
    }

    fn write_all(&self) -> std::io::Result<()> {
        self.path.as_ref().map_or(Ok(()), |path| orbweave_sys::paths::write_atomic(path, &body(&self.visits)?))
    }

    fn rewrite(&mut self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let body = body(&self.visits)?;
        let mut copied_ms = self.disk.copied_ms();
        let previous = previous_path(path);
        match std::fs::remove_file(&previous) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        orbweave_sys::paths::write_atomic(path, &body)?;
        self.unwritten.clear();
        self.disk.unsynced.store(false, Ordering::SeqCst);
        *copied_ms = 0;
        if !self.visits.is_empty() {
            let _ = copy(path, &mut copied_ms, orbweave_sys::now_ms());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(url: &str, title: &str, space: &str, at_ms: i64) -> Visit {
        Visit { url: url.into(), title: title.into(), space: space.into(), at_ms }
    }

    fn temp_path(label: &str) -> PathBuf {
        let mut raw = [0u8; 6];
        orbweave_sys::random_bytes(&mut raw);
        std::env::temp_dir().join(format!("ow-history-{label}-{}", orbweave_sys::hash::hex(&raw))).join(HISTORY_FILE)
    }

    #[test]
    fn merged_visits_are_added_once_and_kept_in_order() {
        let path = temp_path("merge");
        let mut history = History::open(path.clone()).0;
        history.record(visit("https://b.test/", "B", "work", 20_000)).unwrap();
        let saved = [visit("https://a.test/", "A", "work", 10_000), visit("https://b.test/", "B", "work", 20_000)];
        assert_eq!(history.merge(saved.clone()).unwrap(), 1);
        assert_eq!(history.merge(saved).unwrap(), 0);
        assert_eq!(history.merge([visit("about:blank", "", "work", 1)]).unwrap(), 0);
        let urls: Vec<String> = History::open(path).0.visits().iter().map(|visit| visit.url.clone()).collect();
        assert_eq!(urls, ["https://a.test/", "https://b.test/"]);
    }

    #[test]
    fn only_web_pages_are_recorded() {
        assert!(recordable("https://a.test/"));
        assert!(recordable("http://127.0.0.1:8080/x"));
        assert!(!recordable("about:blank"));
        assert!(!recordable("orbweave://settings"));
        assert!(!recordable("data:text/html,hi"));
    }

    #[test]
    fn every_word_must_match_in_any_order() {
        assert!(match_score("iss acme", "Issues · acme/app", "https://tracker.test/acme").is_some());
        assert!(match_score("acme iss", "Issues · acme/app", "https://tracker.test/acme").is_some());
        assert!(match_score("iss zebra", "Issues · acme/app", "https://tracker.test/acme").is_none());
        let title = match_score("notes", "Release notes", "https://x.test/").unwrap();
        let url = match_score("notes", "Something", "https://x.test/notes").unwrap();
        assert!(title > url);
    }

    #[test]
    fn search_groups_visits_ranks_by_frequency_and_filters_space_and_time() {
        let mut history = History::in_memory();
        let now = 100 * 86_400_000;
        history.record(visit("https://a.test/docs", "Docs", "s1", now - 10_000)).unwrap();
        history.record(visit("https://b.test/docs", "Docs too", "s1", now - 30_000)).unwrap();
        history.record(visit("https://b.test/docs", "Docs too", "s1", now - 20_000)).unwrap();
        history.record(visit("https://c.test/docs", "Docs", "s2", now - 5_000)).unwrap();
        let spaces = vec!["s1".to_string()];
        let hits = history.search(&Query { text: "docs", spaces: Some(&spaces), since_ms: None, limit: 10 }, now);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].url, "https://b.test/docs");
        assert_eq!(hits[0].visits, 2);
        let recent = history.search(&Query { text: "docs", spaces: None, since_ms: Some(now - 15_000), limit: 10 }, now);
        assert_eq!(recent.len(), 2);
        assert!(recent.iter().all(|hit| hit.url != "https://b.test/docs"));
    }

    #[test]
    fn repeated_loads_of_the_same_page_collapse_into_one_visit() {
        let mut history = History::in_memory();
        assert!(history.record(visit("https://a.test/", "", "s1", 1_000)).unwrap());
        assert!(!history.record(visit("https://a.test/", "Home", "s1", 1_500)).unwrap());
        assert_eq!(history.len(), 1);
        assert_eq!(history.visits()[0].title, "Home");
    }

    #[test]
    fn visits_persist_and_clearing_rewrites_the_file() {
        let path = temp_path("persist");
        let mut history = History::open(path.clone()).0;
        history.record(visit("https://a.test/", "A", "s1", 10)).unwrap();
        history.record(visit("https://b.test/", "B", "s2", 20_000)).unwrap();
        history.record(visit("https://c.test/", "C", "s1", 40_000)).unwrap();
        assert_eq!(History::open(path.clone()).0.len(), 3);
        let spaces = vec!["s1".to_string()];
        assert_eq!(history.clear(Some(&spaces), Some(30_000), None).unwrap(), 1);
        assert_eq!(history.clear(None, None, Some("https://b.test/")).unwrap(), 1);
        let reloaded = History::open(path.clone()).0;
        assert_eq!(reloaded.visits().iter().map(|v| v.url.as_str()).collect::<Vec<_>>(), vec!["https://a.test/"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn urls(history: &History) -> Vec<&str> {
        history.visits().iter().map(|visit| visit.url.as_str()).collect()
    }

    fn filled(label: &str, count: i64) -> PathBuf {
        let path = temp_path(label);
        let mut history = History::open(path.clone()).0;
        for n in 0..count {
            history.record(visit(&format!("https://a.test/{n}"), "A", "s1", n * 10_000)).unwrap();
        }
        history.flush().unwrap();
        path
    }

    fn set_aside_files(path: &Path) -> usize {
        let names = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|entry| entry.unwrap().file_name());
        names.filter(|name| name.to_string_lossy().contains("corrupt")).count()
    }

    #[test]
    fn a_line_cut_short_by_a_dying_process_costs_nothing_else() {
        let path = filled("torn", 2);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(b"{\"url\":\"https://a.te");
        std::fs::write(&path, bytes).unwrap();
        let (mut history, told) = History::open(path.clone());
        assert_eq!(told, None);
        history.record(visit("https://a.test/next", "A", "s1", 90_000)).unwrap();
        drop(history);
        assert_eq!(urls(&History::open(path.clone()).0), ["https://a.test/0", "https://a.test/1", "https://a.test/next"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn damaged_bytes_in_the_middle_lose_no_other_visit() {
        let path = filled("middle", 3);
        let mut lines: Vec<Vec<u8>> = std::fs::read(&path).unwrap().split(|byte| *byte == b'\n').map(<[u8]>::to_vec).collect();
        lines[1] = vec![0xff, 0xfe, 0x00];
        std::fs::write(&path, lines.join(&b'\n')).unwrap();
        let _ = std::fs::remove_file(previous_path(&path));
        let (history, told) = History::open(path.clone());
        assert_eq!(urls(&history), ["https://a.test/0", "https://a.test/2"]);
        assert!(told.is_some());
        assert_eq!(set_aside_files(&path), 1);
        assert_eq!(History::open(path.clone()).1, None);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_emptied_or_shortened_file_comes_back_from_the_last_good_copy() {
        for keep in [0, 1] {
            let path = filled("short", 3);
            let _ = std::fs::remove_file(previous_path(&path));
            assert_eq!(History::open(path.clone()).0.len(), 3);
            let bytes = std::fs::read(&path).unwrap();
            let end = bytes.iter().position(|byte| *byte == b'\n').unwrap() + 1;
            std::fs::write(&path, &bytes[..end * keep]).unwrap();
            let (history, told) = History::open(path.clone());
            assert_eq!(urls(&history), ["https://a.test/0", "https://a.test/1", "https://a.test/2"]);
            assert!(told.unwrap().contains("last good copy"));
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    #[test]
    fn a_recovery_always_leaves_a_copy_on_disk() {
        let path = temp_path("always");
        let previous = previous_path(&path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let visits: Vec<Visit> = (0..20_000).map(|at| visit(&format!("https://a.test/{at}"), "A", "s1", at)).collect();
        std::fs::write(&previous, body(&visits).unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        let gaps = std::thread::scope(|scope| {
            let watching = scope.spawn(|| {
                let mut gaps = 0;
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    let missing = |path: &std::path::Path| std::fs::metadata(path).map_or(true, |found| found.len() == 0);
                    gaps += usize::from(missing(&previous) && missing(&path) && missing(&previous));
                }
                gaps
            });
            assert_eq!(History::open(path.clone()).0.len(), visits.len());
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            watching.join().unwrap()
        });
        assert_eq!(gaps, 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn cleared_history_does_not_come_back() {
        let path = filled("cleared", 3);
        let mut history = History::open(path.clone()).0;
        assert_eq!(history.clear(None, None, None).unwrap(), 3);
        drop(history);
        let (history, told) = History::open(path.clone());
        assert!(history.is_empty() && told.is_none());
        assert!(!previous_path(&path).exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn visits_that_could_not_be_written_are_written_later() {
        let path = temp_path("later");
        let folder = path.parent().unwrap().to_path_buf();
        std::fs::write(&folder, b"in the way").unwrap();
        let mut history = History::open(path.clone()).0;
        assert!(history.record(visit("https://a.test/", "A", "s1", 10)).is_err());
        assert!(history.flush().is_err());
        std::fs::remove_file(&folder).unwrap();
        history.flush().unwrap();
        assert_eq!(urls(&History::open(path.clone()).0), ["https://a.test/"]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_last_title_of_a_page_is_written() {
        let path = temp_path("title");
        let mut history = History::open(path.clone()).0;
        history.record(visit("https://a.test/", "", "s1", 1_000)).unwrap();
        history.record(visit("https://a.test/", "Home", "s1", 1_500)).unwrap();
        let reloaded = History::open(path.clone()).0;
        assert_eq!((reloaded.len(), reloaded.visits()[0].title.as_str()), (1, "Home"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn merging_visits_adds_only_the_missing_ones() {
        let path = filled("merge", 2);
        let mut history = History::open(path.clone()).0;
        let others = vec![visit("https://a.test/0", "A", "s1", 0), visit("https://b.test/", "B", "s1", 5_000)];
        assert_eq!(history.merge(others).unwrap(), 1);
        assert_eq!(urls(&History::open(path.clone()).0), ["https://a.test/0", "https://b.test/", "https://a.test/1"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
