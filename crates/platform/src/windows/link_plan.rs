use std::time::{Duration, Instant};

use serde_json::{Value, json};

const BINDING: &str = "__orbweaveLinkPress";
const FRESH: Duration = Duration::from_secs(2);

pub(crate) const SCRIPT: &str = r#"(() => {
  const press = globalThis.__orbweaveLinkPress;
  if (typeof press !== "function") return;
  const note = (event) => {
    if (!event.isTrusted || event.shiftKey) return;
    if (event.button !== 1 && !(event.button === 0 && event.ctrlKey)) return;
    const link = event.composedPath().find((node) => typeof node.matches === "function" && node.matches("a[href], area[href]"));
    if (link && typeof link.href === "string") press(link.href);
  };
  for (const kind of ["mousedown", "click", "auxclick"]) addEventListener(kind, note, true);
})();"#;

pub(crate) fn binding_params(world: &str) -> Value {
    json!({ "name": BINDING, "executionContextName": world })
}

pub(crate) fn pressed_link(event: &str) -> Option<String> {
    let value: Value = serde_json::from_str(event).ok()?;
    let named = value["name"].as_str() == Some(BINDING);
    value["payload"].as_str().filter(|_| named).map(str::to_string)
}

fn page_of(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

pub(crate) struct Press {
    link: String,
    at: Instant,
}

impl Press {
    pub(crate) fn new(link: String, at: Instant) -> Self {
        Self { link, at }
    }

    pub(crate) fn opens(&self, url: &str, now: Instant, cleaning: bool) -> bool {
        if now.duration_since(self.at) > FRESH {
            return false;
        }
        let cleaned = || crate::clean_url(&self.link).unwrap_or_else(|| self.link.clone());
        self.link == url || cleaning && page_of(&cleaned()) == page_of(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://example.com/story?id=7&utm_source=letter";

    #[test]
    fn only_the_pressed_link_opens_behind() {
        let now = Instant::now();
        let press = Press::new(LINK.to_string(), now);
        assert!(press.opens(LINK, now, false));
        assert!(!press.opens("https://example.com/story?id=7", now, false));
        assert!(!press.opens("https://ads.test/", now, true));
        assert!(!press.opens(LINK, now + Duration::from_secs(3), false));
    }

    #[test]
    fn a_cleaned_link_is_still_the_pressed_link() {
        let now = Instant::now();
        assert!(Press::new(LINK.to_string(), now).opens("https://example.com/story?id=7", now, true));
        let wrapped = "https://www.google.com/url?q=https%3A%2F%2Fexample.com%2Fstory&sa=t";
        assert!(Press::new(wrapped.to_string(), now).opens("https://example.com/story", now, true));
    }

    #[test]
    fn presses_come_from_their_own_binding() {
        assert_eq!(
            pressed_link(r#"{"name":"__orbweaveLinkPress","payload":"https://example.com/"}"#).as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(pressed_link(r#"{"name":"__orbweaveAgentPost","payload":"https://example.com/"}"#), None);
        assert_eq!(binding_params("quiet world")["executionContextName"], "quiet world");
        assert!(SCRIPT.contains(&format!("globalThis.{BINDING};")));
        assert!(SCRIPT.contains("!event.isTrusted"));
    }
}
