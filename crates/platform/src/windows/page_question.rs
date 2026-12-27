use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::types::{DialogKind, WebViewId};

pub(crate) type Answer = Box<dyn FnOnce(Option<String>)>;

const LONGEST: usize = 1000;

pub(crate) struct Question {
    pub kind: DialogKind,
    pub message: String,
    pub default: String,
    pub answer: Answer,
}

struct Asked {
    page: WebViewId,
    kind: DialogKind,
    message: String,
    default: String,
    answer: Weak<RefCell<Option<Answer>>>,
}

thread_local! {
    static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn ask(page: WebViewId, kind: DialogKind, message: &str, default: Option<&str>, answer: Answer) -> Answer {
    let held = Rc::new(RefCell::new(Some(answer)));
    ASKED.with_borrow_mut(|asked| {
        asked.retain(|asked| asked.answer.strong_count() > 0);
        asked.push(Asked {
            page,
            kind,
            message: message.chars().take(LONGEST).collect(),
            default: default.unwrap_or_default().to_string(),
            answer: Rc::downgrade(&held),
        });
    });
    Box::new(move |text| {
        let answer = held.borrow_mut().take();
        if let Some(answer) = answer {
            answer(text);
        }
    })
}

pub(crate) fn take(page: WebViewId) -> Option<Question> {
    let asked = ASKED.with_borrow_mut(|asked| {
        asked.retain(|asked| asked.answer.strong_count() > 0);
        let last = asked.iter().rposition(|asked| asked.page == page)?;
        Some(asked.remove(last))
    })?;
    let answer = asked.answer.upgrade()?.borrow_mut().take()?;
    Some(Question { kind: asked.kind, message: asked.message, default: asked.default, answer })
}

pub(crate) fn title(kind: DialogKind, url: &str) -> String {
    let authority = url.split_once("://").map_or("", |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    let site = authority.rsplit('@').next().unwrap_or_default();
    let site = if site.is_empty() { "This page" } else { site };
    match kind {
        DialogKind::BeforeUnload => format!("{site} asks if you want to leave"),
        _ => format!("{site} says"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: WebViewId = WebViewId(7);

    fn recorder() -> (Rc<RefCell<Vec<Option<String>>>>, Answer) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        (seen, Box::new(move |text| sink.borrow_mut().push(text)))
    }

    #[test]
    fn a_question_shown_over_the_page_is_answered_there() {
        let (seen, answer) = recorder();
        let reply = ask(PAGE, DialogKind::Prompt, "name?", Some("Ada"), answer);
        assert!(take(WebViewId(8)).is_none());
        let question = take(PAGE).unwrap_or_else(|| panic!("a question"));
        assert_eq!((question.kind, question.message.as_str(), question.default.as_str()), (DialogKind::Prompt, "name?", "Ada"));
        drop(reply);
        assert!(seen.borrow().is_empty());
        (question.answer)(Some("Grace".into()));
        assert_eq!(*seen.borrow(), [Some("Grace".to_string())]);
    }

    #[test]
    fn an_answered_question_is_gone() {
        let (seen, answer) = recorder();
        ask(PAGE, DialogKind::Alert, "hello", None, answer)(None);
        assert_eq!(*seen.borrow(), [None]);
        assert!(take(PAGE).is_none());
    }

    #[test]
    fn the_title_names_the_site() {
        assert_eq!(title(DialogKind::Alert, "https://shop.example.com:8443/cart?x=1"), "shop.example.com:8443 says");
        assert_eq!(title(DialogKind::BeforeUnload, "https://example.com"), "example.com asks if you want to leave");
        assert_eq!(title(DialogKind::Alert, "https://bank.example.com@other.test/pay"), "other.test says");
        assert_eq!(title(DialogKind::Confirm, "about:blank"), "This page says");
    }
}
