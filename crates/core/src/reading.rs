use serde::{Deserialize, Serialize};

use crate::state::{Space, State};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedPage {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    pub added_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_ms: Option<i64>,
}

impl State {
    pub fn save_page(&mut self, space_id: &str, url: &str, title: &str, now: i64) -> Option<SavedPage> {
        let fresh = self.next_short_id("r");
        let reading = &mut self.space_mut(space_id)?.reading;
        let known = reading.iter().position(|page| page.url == url).map(|index| reading.remove(index));
        let mut page =
            known.unwrap_or_else(|| SavedPage { id: fresh, url: url.to_owned(), title: String::new(), added_ms: now, read_ms: None });
        if !title.is_empty() {
            page.title = title.to_owned();
        }
        page.added_ms = now;
        page.read_ms = None;
        reading.push(page.clone());
        Some(page)
    }

    pub fn saved_page(&self, id: &str) -> Option<(&Space, &SavedPage)> {
        self.spaces.iter().find_map(|space| space.reading.iter().find(|page| page.id == id).map(|page| (space, page)))
    }

    pub fn mark_saved_page(&mut self, id: &str, read_ms: Option<i64>) -> Option<SavedPage> {
        let page = self.spaces.iter_mut().flat_map(|space| space.reading.iter_mut()).find(|page| page.id == id)?;
        page.read_ms = read_ms;
        Some(page.clone())
    }

    pub fn remove_saved_page(&mut self, id: &str) -> Option<SavedPage> {
        self.spaces.iter_mut().find_map(|space| {
            let index = space.reading.iter().position(|page| page.id == id)?;
            Some(space.reading.remove(index))
        })
    }

    pub fn search_reading(&self, query: &str) -> Vec<(&Space, &SavedPage)> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<(&Space, &SavedPage)> = self
            .spaces
            .iter()
            .flat_map(|space| space.reading.iter().rev().map(move |page| (space, page)))
            .filter(|(_, page)| {
                let haystack = format!("{} {}", page.title, page.url).to_lowercase();
                words.iter().all(|word| haystack.contains(word.as_str()))
            })
            .collect();
        found.sort_by_key(|(_, page)| (page.read_ms.is_some(), std::cmp::Reverse(page.added_ms)));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(state: &State, query: &str) -> Vec<String> {
        state.search_reading(query).into_iter().map(|(_, page)| page.title.clone()).collect()
    }

    #[test]
    fn unread_pages_come_first_and_the_newest_lead() {
        let mut state = State::default();
        let space = state.active_space.clone();
        let old = state.save_page(&space, "https://a.test/", "Old", 1).unwrap();
        state.save_page(&space, "https://b.test/", "Middle", 2).unwrap();
        let new = state.save_page(&space, "https://c.test/", "New", 3).unwrap();
        assert_eq!((old.id.as_str(), new.id.as_str()), ("r1", "r3"));
        assert_eq!(titles(&state, ""), ["New", "Middle", "Old"]);
        state.mark_saved_page(&new.id, Some(9)).unwrap();
        assert_eq!(titles(&state, ""), ["Middle", "Old", "New"]);
        assert_eq!(titles(&state, "B.TEST mid"), ["Middle"]);
    }

    #[test]
    fn pages_saved_in_the_same_moment_still_list_the_last_one_first() {
        let mut state = State::default();
        let space = state.active_space.clone();
        for name in ["First", "Second", "Third"] {
            state.save_page(&space, &format!("https://{name}.test/"), name, 7).unwrap();
        }
        assert_eq!(titles(&state, ""), ["Third", "Second", "First"]);
    }

    #[test]
    fn saving_a_page_again_keeps_its_id_and_makes_it_unread() {
        let mut state = State::default();
        let space = state.active_space.clone();
        let first = state.save_page(&space, "https://a.test/", "Page", 1).unwrap();
        state.mark_saved_page(&first.id, Some(2)).unwrap();
        let again = state.save_page(&space, "https://a.test/", "", 5).unwrap();
        assert_eq!(again, SavedPage { added_ms: 5, ..first });
        assert_eq!(state.search_reading("").len(), 1);
    }

    #[test]
    fn each_space_keeps_its_own_list_and_it_survives_a_save() {
        let mut state = State::default();
        let (one, two) = (state.spaces[0].id.clone(), state.spaces[1].id.clone());
        let a = state.save_page(&one, "https://a.test/", "A", 1).unwrap();
        let b = state.save_page(&two, "https://a.test/", "A", 1).unwrap();
        assert_ne!(a.id, b.id);
        let mut state: State = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(state.saved_page(&b.id).map(|(space, _)| space.id.clone()), Some(two));
        assert_eq!(state.remove_saved_page(&b.id), Some(b.clone()));
        assert!(state.saved_page(&b.id).is_none() && state.saved_page(&a.id).is_some());
        assert!(state.save_page("missing", "https://a.test/", "", 1).is_none());
    }
}
