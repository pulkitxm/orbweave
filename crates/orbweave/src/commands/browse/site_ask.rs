use orbweave_core::{Space, kinds_of, secure_origin};
use orbweave_platform::{App, WebViewId, World};
use serde_json::json;

use super::prompts;
use crate::browser::Browser;

const FRAMES: &str = include_str!("js/frames.js");
const NAMES_THE_FRAME: bool = cfg!(not(target_os = "linux"));

pub type Reply = Box<dyn FnOnce(bool)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    Page,
    Frame,
    PageOrFrame,
}

impl Asker {
    pub fn as_str(self) -> &'static str {
        match self {
            Asker::Page => "page",
            Asker::Frame => "frame",
            Asker::PageOrFrame => "page_or_frame",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Answer(bool),
    Ask { keeps: bool },
}

pub fn same_origin(page: &str, asking: &str) -> bool {
    match (secure_origin(page), secure_origin(asking)) {
        (Some(page), Some(asking)) => page == asking,
        (None, None) => prompts::origin_of(page).eq_ignore_ascii_case(&prompts::origin_of(asking)),
        _ => false,
    }
}

pub fn decide(space: &Space, origin: &str, kind: &str, asker: Asker, agent_here: bool) -> Verdict {
    if asker != Asker::Page || agent_here {
        return Verdict::Ask { keeps: false };
    }
    match space.site_permission(origin, kind) {
        Some(allow) => Verdict::Answer(allow),
        None => Verdict::Ask { keeps: space.keeps_answers(origin, kind) },
    }
}

fn features(kind: &str) -> Vec<&str> {
    kinds_of(kind)
        .into_iter()
        .filter_map(|kind| match kind {
            "camera" | "microphone" | "geolocation" => Some(kind),
            "screen" => Some("display-capture"),
            _ => None,
        })
        .collect()
}

fn frames_script(kind: &str) -> String {
    format!("const features = {};\n{FRAMES}", json!(features(kind)))
}

pub fn permission(browser: &mut Browser, app: &mut App, webview: WebViewId, origin: &str, kind: &str, reply: Reply) {
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return reply(false);
    };
    let (origin, kind) = (origin.to_owned(), kind.to_owned());
    if NAMES_THE_FRAME {
        let asker = if same_origin(&browser.tab_url(&tab), &origin) { Asker::Page } else { Asker::Frame };
        return settle(browser, &tab, origin, kind, asker, reply);
    }
    app.eval(
        webview,
        World::Agent,
        &frames_script(&kind),
        Box::new(move |app, strangers| {
            let asker = if strangers.is_ok_and(|found| found == "false") { Asker::Page } else { Asker::PageOrFrame };
            crate::browser::with(app, move |browser, app| {
                let there = browser.tabs.tab_of(webview) == Some(tab.as_str());
                let current = app.url(webview).unwrap_or_default();
                if there && same_origin(&current, &origin) { settle(browser, &tab, origin, kind, asker, reply) } else { reply(false) }
            });
        }),
    );
}

fn settle(browser: &mut Browser, tab: &str, origin: String, kind: String, asker: Asker, reply: Reply) {
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return reply(false);
    };
    if entry.owner.is_some() || entry.background {
        return reply(false);
    }
    let agent_here = browser.agents.leases.iter().any(|lease| lease.tab == tab);
    match decide(space, &origin, &kind, asker, agent_here) {
        Verdict::Answer(allow) => reply(allow),
        Verdict::Ask { keeps } => prompts::ask_for_site(browser, tab, origin, kind, prompts::Question { asker, keeps }, reply),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEET: &str = "https://meet.test";

    fn space(allow: bool) -> Space {
        let mut space = Space::new("Work", "");
        space.remember_permission(MEET, "camera", allow);
        space
    }

    #[test]
    fn a_kept_answer_serves_only_the_page_it_was_given_to() {
        assert_eq!(decide(&space(true), MEET, "camera", Asker::Page, false), Verdict::Answer(true));
        assert_eq!(decide(&space(false), MEET, "camera", Asker::Page, false), Verdict::Answer(false));
        for asker in [Asker::Frame, Asker::PageOrFrame] {
            assert_eq!(decide(&space(true), MEET, "camera", asker, false), Verdict::Ask { keeps: false });
        }
    }

    #[test]
    fn a_tab_an_agent_holds_asks_the_person_each_time() {
        assert_eq!(decide(&space(true), MEET, "camera", Asker::Page, true), Verdict::Ask { keeps: false });
    }

    #[test]
    fn an_answer_is_kept_only_where_the_next_visit_may_use_it() {
        let mut space = space(true);
        let ask = |space: &Space, origin: &str, kind: &str| decide(space, origin, kind, Asker::Page, false);
        assert_eq!(ask(&space, MEET, "microphone"), Verdict::Ask { keeps: true });
        assert_eq!(ask(&space, "http://meet.test", "camera"), Verdict::Ask { keeps: false });
        assert_eq!(ask(&space, MEET, "screen"), Verdict::Ask { keeps: false });
        space.ephemeral = true;
        assert_eq!(ask(&space, MEET, "camera"), Verdict::Ask { keeps: false });
    }

    #[test]
    fn origins_are_compared_whole() {
        assert!(same_origin("https://meet.test/room", "https://meet.test:443"));
        assert!(same_origin("http://meet.test/room", "http://meet.test"));
        assert!(!same_origin("https://meet.test/room", "https://ads.test"));
        assert!(!same_origin("https://meet.test/room", "http://meet.test"));
        assert!(!same_origin("http://127.0.0.1:81/", "http://127.0.0.1:82/"));
    }

    #[test]
    fn the_frames_are_looked_at_for_the_feature_that_was_asked_for() {
        assert_eq!(features("camera_and_microphone"), ["camera", "microphone"]);
        assert_eq!(features("screen"), ["display-capture"]);
        assert!(features("notifications").is_empty());
        assert!(frames_script("geolocation").starts_with("const features = [\"geolocation\"];\n"));
    }
}
