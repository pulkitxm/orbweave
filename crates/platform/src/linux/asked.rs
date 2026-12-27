use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::ffi::{
    Ptr, borrowed, cstring, g_object_ref, g_object_unref, webkit_back_forward_list_get_current_item, webkit_back_forward_list_item_get_uri,
    webkit_uri_request_get_uri, webkit_web_view_get_back_forward_list, webkit_web_view_go_to_back_forward_list_item,
    webkit_web_view_load_uri,
};
use super::ffi_page::{webkit_uri_request_new, webkit_web_view_load_request};
use super::registry;
use super::runtime;
use crate::types::{Event, WebViewId};

type Step = Rc<dyn Fn(Ptr)>;

struct Shared(Ptr);

impl Shared {
    fn of(object: Ptr) -> Self {
        Self(unsafe { g_object_ref(object) })
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0) };
    }
}

struct Asked {
    address: String,
    step: Step,
    decided: bool,
    overtaken: bool,
    repeated: bool,
    finished: Option<String>,
}

#[derive(Default)]
struct Requests(HashMap<WebViewId, Asked>);

fn same_page(one: &str, other: &str) -> bool {
    let page = |address: &str| address.split('#').next().unwrap_or_default().to_owned();
    page(one) == page(other)
}

impl Requests {
    fn ask(&mut self, webview: WebViewId, address: String, step: Step) {
        self.0.insert(webview, Asked { address, step, decided: false, overtaken: false, repeated: false, finished: None });
    }

    fn decided(&mut self, webview: WebViewId, url: &str, redirected: bool) {
        let Some(asked) = self.0.get_mut(&webview) else {
            return;
        };
        if same_page(&asked.address, url) || (redirected && asked.decided) {
            asked.address = url.to_owned();
            asked.decided = true;
            asked.overtaken = false;
            asked.finished = None;
        } else if asked.decided && !asked.overtaken {
            self.0.remove(&webview);
        }
    }

    fn answered(&mut self, webview: WebViewId, url: &str) {
        if self.0.get(&webview).is_some_and(|asked| same_page(&asked.address, url)) {
            self.0.remove(&webview);
        }
    }

    fn arrived(&mut self, webview: WebViewId, url: &str) {
        self.answered(webview, url);
        if self.0.get(&webview).is_some_and(|asked| asked.repeated) {
            self.0.remove(&webview);
        }
        if let Some(asked) = self.0.get_mut(&webview) {
            asked.overtaken = true;
            asked.finished = None;
        }
    }

    fn holds_finish(&mut self, webview: WebViewId, url: &str) -> bool {
        let Some(asked) = self.0.get_mut(&webview).filter(|asked| asked.overtaken) else {
            return false;
        };
        asked.finished = Some(url.to_owned());
        true
    }

    fn lost(&mut self, webview: WebViewId) -> Option<Step> {
        let asked = self.0.get_mut(&webview).filter(|asked| asked.overtaken)?;
        (asked.decided, asked.overtaken, asked.repeated, asked.finished) = (false, false, true, None);
        Some(asked.step.clone())
    }

    fn dropped(&mut self, webview: WebViewId) -> Option<String> {
        self.0.remove(&webview)?.finished
    }
}

thread_local! {
    static REQUESTS: RefCell<Requests> = RefCell::new(Requests::default());
}

fn requests<T>(run: impl FnOnce(&mut Requests) -> T) -> T {
    REQUESTS.with_borrow_mut(run)
}

fn ask(view: Ptr, address: String, step: impl Fn(Ptr) + 'static) {
    let step: Step = Rc::new(step);
    if let Some(webview) = registry::id_for(view).filter(|webview| !registry::is_chrome(*webview)) {
        requests(|requests| requests.ask(webview, address, step.clone()));
    }
    step(view);
}

pub(crate) fn load_request(view: Ptr, request: Ptr) {
    let request = Shared::of(request);
    ask(view, borrowed(unsafe { webkit_uri_request_get_uri(request.0) }), move |view| unsafe {
        webkit_web_view_load_request(view, request.0);
    });
}

pub(crate) fn load(view: Ptr, address: &str) {
    let address = cstring(address);
    let request = Shared(unsafe { webkit_uri_request_new(address.as_ptr()) });
    ask(view, borrowed(unsafe { webkit_uri_request_get_uri(request.0) }), move |view| unsafe {
        webkit_web_view_load_uri(view, address.as_ptr());
    });
}

pub(crate) fn go_to(view: Ptr, item: Ptr) {
    if item.is_null() {
        return;
    }
    let item = Shared::of(item);
    ask(view, borrowed(unsafe { webkit_back_forward_list_item_get_uri(item.0) }), move |view| unsafe {
        webkit_web_view_go_to_back_forward_list_item(view, item.0);
    });
}

fn shown(view: Ptr) -> Ptr {
    unsafe { webkit_back_forward_list_get_current_item(webkit_web_view_get_back_forward_list(view)) }
}

pub(crate) fn go_to_shown(view: Ptr) -> bool {
    let item = shown(view);
    go_to(view, item);
    !item.is_null()
}

pub(crate) fn shown_address(view: Ptr) -> String {
    let item = shown(view);
    if item.is_null() { String::new() } else { borrowed(unsafe { webkit_back_forward_list_item_get_uri(item) }) }
}

pub(crate) fn reload(view: Ptr, reload: unsafe fn(Ptr)) {
    ask(view, shown_address(view), move |view| unsafe { reload(view) });
}

pub(crate) fn decided(webview: WebViewId, url: &str, redirected: bool) {
    requests(|requests| requests.decided(webview, url, redirected));
}

pub(crate) fn answered(webview: WebViewId, url: &str) {
    requests(|requests| requests.answered(webview, url));
}

pub(crate) fn arrived(view: Ptr, webview: WebViewId) {
    requests(|requests| requests.arrived(webview, &shown_address(view)));
}

pub(crate) fn holds_finish(webview: WebViewId, url: &str) -> bool {
    requests(|requests| requests.holds_finish(webview, url))
}

pub(crate) fn forget(webview: WebViewId) {
    requests(|requests| requests.0.remove(&webview));
}

pub(crate) fn page_answers(view: Ptr, webview: WebViewId, alive: bool) {
    if alive {
        if let Some(step) = requests(|requests| requests.lost(webview)) {
            step(view);
        }
    } else if let Some(url) = requests(|requests| requests.dropped(webview)) {
        runtime::emit(Event::LoadFinished { webview, url });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: WebViewId = WebViewId(1);
    const WANTED: &str = "https://wanted.test/";
    const OTHER: &str = "https://other.test/";

    fn asked() -> Requests {
        let mut requests = Requests::default();
        requests.ask(PAGE, WANTED.to_owned(), Rc::new(|_| ()));
        requests
    }

    #[test]
    fn a_request_the_engine_dropped_is_asked_once_more() {
        let mut requests = asked();
        requests.decided(PAGE, WANTED, false);
        requests.answered(PAGE, OTHER);
        requests.arrived(PAGE, OTHER);
        assert!(requests.holds_finish(PAGE, OTHER));
        assert!(requests.lost(PAGE).is_some());
        assert!(requests.lost(PAGE).is_none());
        requests.arrived(PAGE, OTHER);
        assert!(!requests.holds_finish(PAGE, OTHER));
        assert!(requests.lost(PAGE).is_none());
    }

    #[test]
    fn a_request_still_on_its_way_is_not_asked_again() {
        let mut requests = asked();
        requests.arrived(PAGE, OTHER);
        requests.decided(PAGE, WANTED, false);
        assert!(!requests.holds_finish(PAGE, OTHER));
        assert!(requests.lost(PAGE).is_none());
    }

    #[test]
    fn a_page_that_arrived_even_after_a_redirect_is_not_asked_for_again() {
        for (steps, shown) in [(vec![WANTED], WANTED), (vec![WANTED, OTHER], OTHER)] {
            let mut requests = asked();
            for (step, url) in steps.into_iter().enumerate() {
                requests.decided(PAGE, url, step > 0);
            }
            requests.arrived(PAGE, shown);
            assert!(!requests.holds_finish(PAGE, shown));
            assert!(requests.lost(PAGE).is_none());
        }
    }

    #[test]
    fn a_page_that_moves_on_after_the_request_keeps_its_own_way() {
        let mut requests = asked();
        requests.decided(PAGE, WANTED, false);
        requests.decided(PAGE, OTHER, false);
        requests.arrived(PAGE, OTHER);
        assert!(requests.lost(PAGE).is_none());
    }

    #[test]
    fn a_page_that_ends_gives_back_the_finish_held_for_it() {
        let mut requests = asked();
        requests.arrived(PAGE, OTHER);
        assert!(requests.holds_finish(PAGE, OTHER));
        assert_eq!(requests.dropped(PAGE).as_deref(), Some(OTHER));
        assert!(requests.lost(PAGE).is_none());
    }
}
