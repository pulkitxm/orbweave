use std::collections::HashMap;

use crate::types::{WebViewId, WindowId};

#[derive(Default)]
struct Place {
    last: Option<WebViewId>,
    holder: Option<WebViewId>,
    page: Option<WebViewId>,
}

#[derive(Default)]
pub(crate) struct Keyboard {
    windows: HashMap<WindowId, Place>,
    sent_to: Option<WebViewId>,
}

impl Keyboard {
    pub(crate) fn arrived(&mut self, window: WindowId, webview: WebViewId, chrome: bool) {
        let place = self.windows.entry(window).or_default();
        place.last = Some(webview);
        place.holder = Some(webview);
        if !chrome {
            place.page = Some(webview);
        }
    }

    pub(crate) fn sent_to(&mut self, webview: WebViewId) {
        self.sent_to = Some(webview);
    }

    pub(crate) fn is_current(&mut self, webview: WebViewId) -> bool {
        self.sent_to.take().is_none_or(|wanted| wanted == webview)
    }

    pub(crate) fn left(&mut self, window: WindowId, webview: WebViewId, window_is_active: bool) {
        if let Some(place) = self.windows.get_mut(&window).filter(|place| window_is_active && place.holder == Some(webview)) {
            place.holder = None;
        }
    }

    pub(crate) fn holds(&self, webview: WebViewId) -> bool {
        self.windows.values().any(|place| place.holder == Some(webview))
    }

    pub(crate) fn last(&self, window: WindowId) -> Option<WebViewId> {
        self.windows.get(&window)?.last
    }

    pub(crate) fn last_page(&self, window: WindowId) -> Option<WebViewId> {
        self.windows.get(&window)?.page
    }

    pub(crate) fn forget(&mut self, webview: WebViewId) {
        self.sent_to.take_if(|wanted| *wanted == webview);
        for place in self.windows.values_mut() {
            for held in [&mut place.last, &mut place.holder, &mut place.page] {
                held.take_if(|held| *held == webview);
            }
        }
    }

    pub(crate) fn close(&mut self, window: WindowId) {
        self.windows.remove(&window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: WindowId = WindowId(1);
    const CHROME: WebViewId = WebViewId(2);
    const PAGE: WebViewId = WebViewId(3);
    const OTHER: WebViewId = WebViewId(4);

    fn at_the_page() -> Keyboard {
        let mut keyboard = Keyboard::default();
        keyboard.arrived(WINDOW, PAGE, false);
        keyboard
    }

    #[test]
    fn the_last_page_stays_known_while_the_sidebar_has_the_keyboard() {
        let mut keyboard = at_the_page();
        keyboard.left(WINDOW, PAGE, true);
        assert!(!keyboard.holds(PAGE));
        keyboard.arrived(WINDOW, CHROME, true);
        assert!(keyboard.holds(CHROME));
        assert_eq!((keyboard.last(WINDOW), keyboard.last_page(WINDOW)), (Some(CHROME), Some(PAGE)));
    }

    #[test]
    fn a_late_word_about_the_old_place_changes_nothing() {
        let mut keyboard = at_the_page();
        keyboard.arrived(WINDOW, CHROME, true);
        keyboard.left(WINDOW, PAGE, true);
        assert!(keyboard.holds(CHROME));
    }

    #[test]
    fn a_late_word_about_an_older_move_is_not_a_choice_of_the_person() {
        let mut keyboard = at_the_page();
        assert!(keyboard.is_current(OTHER), "a click");
        keyboard.sent_to(PAGE);
        keyboard.sent_to(OTHER);
        assert!(!keyboard.is_current(PAGE));
        assert!(keyboard.is_current(OTHER));
        keyboard.sent_to(OTHER);
        keyboard.forget(OTHER);
        assert!(keyboard.is_current(PAGE));
    }

    #[test]
    fn a_window_keeps_its_place_while_another_program_is_used() {
        let mut keyboard = at_the_page();
        keyboard.left(WINDOW, PAGE, false);
        assert!(keyboard.holds(PAGE));
        assert_eq!(keyboard.last(WINDOW), Some(PAGE));
    }

    #[test]
    fn closed_pages_and_windows_are_forgotten() {
        let mut keyboard = at_the_page();
        keyboard.arrived(WindowId(9), OTHER, false);
        keyboard.forget(PAGE);
        assert!(!keyboard.holds(PAGE));
        assert_eq!((keyboard.last(WINDOW), keyboard.last_page(WINDOW)), (None, None));
        assert_eq!(keyboard.last_page(WindowId(9)), Some(OTHER));
        keyboard.close(WindowId(9));
        assert_eq!(keyboard.last_page(WindowId(9)), None);
    }
}
