use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const HISTORY_FILE: &str = "history.jsonl";
pub const VISIT_LIMIT: usize = 100_000;
const DAY_MS: f64 = 86_400_000.0;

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

pub fn match_score(query: &str, title: &str, url: &str) -> Option<f64> {
    let title = title.to_lowercase();
    let url = url.to_lowercase();
    let mut total = 0.0;
    let mut any = false;
    for word in query.split_whitespace() {
        any = true;
        total += word_score(&word.to_lowercase(), &title, &url)?;
    }
    any.then_some(total)
}

impl History {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn open(path: PathBuf) -> Self {
        let mut visits = Vec::new();
        if let Ok(file) = std::fs::File::open(&path) {
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                if let Ok(visit) = serde_json::from_str::<Visit>(&line) {
                    visits.push(visit);
                }
            }
        }
        if visits.len() > VISIT_LIMIT {
            visits.drain(..visits.len() - VISIT_LIMIT);
        }
        Self { path: Some(path), visits }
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
        if let Some(last) = self.visits.last_mut()
            && last.url == visit.url
            && last.space == visit.space
            && (visit.at_ms - last.at_ms).abs() < 2_000
        {
            last.title = visit.title;
            return Ok(false);
        }
        let line = serde_json::to_string(&visit).map_err(std::io::Error::other)?;
        self.visits.push(visit);
        if self.visits.len() > VISIT_LIMIT {
            self.visits.drain(..self.visits.len() - VISIT_LIMIT);
            self.rewrite()?;
            return Ok(true);
        }
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut file = OpenOptions::new().create(true).append(true).open(path)?;
            writeln!(file, "{line}")?;
        }
        Ok(true)
    }

    pub fn search(&self, query: &Query<'_>, now_ms: i64) -> Vec<Hit> {
        let mut grouped: HashMap<(&str, &str), Hit> = HashMap::new();
        for visit in &self.visits {
            if query.spaces.is_some_and(|spaces| !spaces.iter().any(|space| *space == visit.space)) {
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
                let matched = if query.text.trim().is_empty() { 0.0 } else { match_score(query.text, &hit.title, &hit.url)? };
                let age_days = ((now_ms - hit.last_ms).max(0) as f64) / DAY_MS;
                hit.score = matched + 1.5 * f64::from(hit.visits).ln_1p() + 2.0 * (-age_days / 14.0).exp();
                Some(hit)
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.last_ms.cmp(&a.last_ms)));
        hits.truncate(if query.limit == 0 { 20 } else { query.limit });
        hits
    }

    pub fn clear(&mut self, spaces: Option<&[String]>, since_ms: Option<i64>, url: Option<&str>) -> std::io::Result<usize> {
        let before = self.visits.len();
        self.visits.retain(|visit| {
            let in_space = spaces.is_none_or(|spaces| spaces.iter().any(|space| *space == visit.space));
            let in_range = since_ms.is_none_or(|since| visit.at_ms >= since);
            let same_url = url.is_none_or(|url| visit.url == url);
            !(in_space && in_range && same_url)
        });
        let removed = before - self.visits.len();
        if removed > 0 {
            self.rewrite()?;
        }
        Ok(removed)
    }

    fn rewrite(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut body = String::new();
        for visit in &self.visits {
            body.push_str(&serde_json::to_string(visit).map_err(std::io::Error::other)?);
            body.push('\n');
        }
        let temporary = path.with_extension("jsonl.tmp");
        std::fs::write(&temporary, body)?;
        std::fs::rename(temporary, path)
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
        let mut history = History::open(path.clone());
        history.record(visit("https://a.test/", "A", "s1", 10)).unwrap();
        history.record(visit("https://b.test/", "B", "s2", 20_000)).unwrap();
        history.record(visit("https://c.test/", "C", "s1", 40_000)).unwrap();
        assert_eq!(History::open(path.clone()).len(), 3);
        let spaces = vec!["s1".to_string()];
        assert_eq!(history.clear(Some(&spaces), Some(30_000), None).unwrap(), 1);
        assert_eq!(history.clear(None, None, Some("https://b.test/")).unwrap(), 1);
        let reloaded = History::open(path.clone());
        assert_eq!(reloaded.visits().iter().map(|v| v.url.as_str()).collect::<Vec<_>>(), vec!["https://a.test/"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
