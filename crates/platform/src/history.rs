use serde_json::{Value, json};

pub const RESTORE_LIMIT: usize = 20;
const FORMAT: &str = "orbweave-history-1";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub index: usize,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub url: String,
    pub title: String,
}

fn restorable(url: &str) -> bool {
    !url.is_empty() && !url.eq_ignore_ascii_case("about:blank")
}

impl History {
    pub fn from_devtools(response: &str) -> Option<History> {
        let value: Value = serde_json::from_str(response).ok()?;
        let current = usize::try_from(value["currentIndex"].as_i64()?).ok()?;
        let mut index = 0;
        let mut entries = Vec::new();
        for (position, entry) in value["entries"].as_array()?.iter().enumerate() {
            let url = entry["url"].as_str().unwrap_or_default().to_string();
            if !restorable(&url) {
                continue;
            }
            if position <= current {
                index = entries.len();
            }
            entries.push(Entry { url, title: entry["title"].as_str().unwrap_or_default().to_string() });
        }
        (!entries.is_empty()).then_some(History { index, entries })
    }

    pub fn encode(&self) -> Vec<u8> {
        let entries: Vec<Value> = self.entries.iter().map(|entry| json!({ "url": entry.url, "title": entry.title })).collect();
        json!({ "format": FORMAT, "index": self.index, "entries": entries }).to_string().into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Option<History> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        if value["format"].as_str() != Some(FORMAT) {
            return None;
        }
        let entries: Vec<Entry> = value["entries"]
            .as_array()?
            .iter()
            .filter_map(|entry| {
                let url = entry["url"].as_str()?.to_string();
                restorable(&url).then(|| Entry { url, title: entry["title"].as_str().unwrap_or_default().to_string() })
            })
            .collect();
        if entries.is_empty() {
            return None;
        }
        let index = usize::try_from(value["index"].as_u64()?).ok()?.min(entries.len() - 1);
        Some(History { index, entries })
    }

    pub fn restore_plan(&self) -> Vec<String> {
        let end = self.index + 1;
        let start = end.saturating_sub(RESTORE_LIMIT);
        self.entries[start..end].iter().map(|entry| entry.url.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HISTORY: &str = r#"{"currentIndex":2,"entries":[
        {"id":1,"url":"about:blank","title":""},
        {"id":2,"url":"https://a.test/","title":"A"},
        {"id":3,"url":"https://b.test/","title":"B"},
        {"id":4,"url":"https://c.test/","title":"C"}]}"#;

    #[test]
    fn devtools_history_skips_blank_entries_and_keeps_the_current_index() {
        let history = History::from_devtools(HISTORY).unwrap_or_else(|| panic!("history"));
        assert_eq!(history.entries.len(), 3);
        assert_eq!(history.index, 1);
        assert_eq!(history.entries[1].title, "B");
        assert_eq!(History::from_devtools(r#"{"currentIndex":0,"entries":[{"url":"about:blank"}]}"#), None);
        assert_eq!(History::from_devtools("x"), None);
    }

    #[test]
    fn encoded_history_round_trips() {
        let history = History::from_devtools(HISTORY).unwrap_or_else(|| panic!("history"));
        assert_eq!(History::decode(&history.encode()), Some(history));
        assert_eq!(History::decode(b"{\"format\":\"other\"}"), None);
        assert_eq!(History::decode(b"junk"), None);
    }

    #[test]
    fn restore_plans_replay_back_history_up_to_the_limit() {
        let history = History::from_devtools(HISTORY).unwrap_or_else(|| panic!("history"));
        assert_eq!(history.restore_plan(), vec!["https://a.test/".to_string(), "https://b.test/".to_string()]);
        let long =
            History { index: 30, entries: (0..40).map(|n| Entry { url: format!("https://x.test/{n}"), title: String::new() }).collect() };
        let plan = long.restore_plan();
        assert_eq!(plan.len(), RESTORE_LIMIT);
        assert_eq!(plan.last().map(String::as_str), Some("https://x.test/30"));
    }
}
