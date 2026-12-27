use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{msg_send, sel};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSSet, NSString};
use objc2_web_kit::{WKUserContentController, WKWebpagePreferences};

use super::{class, file_url};
use crate::macos::dispatch::Pending;
use crate::macos::strings::{error_message, ns};
use crate::types::Reply;

const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);
const PREPARE_TIMEOUT: Duration = Duration::from_secs(180);
const SIGNAL_LIST: &str = "privacy-signal";
const SIGNAL_RULE: &str = r#"[{"trigger":{"url-filter":".*"},"action":{"type":"modify-headers","priority":1,"request-headers":[{"header":"Sec-GPC","operation":"set","value":"1"}]}}]"#;

thread_local! {
    static COMPILED: RefCell<HashMap<String, Retained<AnyObject>>> = RefCell::new(HashMap::new());
    static STORE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static GENERATIONS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
    static INSTALLED: RefCell<HashMap<usize, Vec<String>>> = RefCell::new(HashMap::new());
}

fn controller_key(controller: &WKUserContentController) -> usize {
    std::ptr::from_ref(controller) as usize
}

fn next_generation(controller: &WKUserContentController) -> u64 {
    GENERATIONS.with_borrow_mut(|generations| {
        let generation = generations.entry(controller_key(controller)).or_insert(0);
        *generation += 1;
        *generation
    })
}

fn is_latest(controller: &WKUserContentController, generation: u64) -> bool {
    GENERATIONS.with_borrow(|generations| generations.get(&controller_key(controller)) == Some(&generation))
}

fn rule_store() -> Option<Retained<AnyObject>> {
    if let Some(store) = STORE.with_borrow(Clone::clone) {
        return Some(store);
    }
    let class = class(c"WKContentRuleListStore")?;
    let dir = orbweave_sys::paths::data_dir().join("content-rules");
    std::fs::create_dir_all(&dir).ok()?;
    let url = file_url(&dir);
    let store: Option<Retained<AnyObject>> = unsafe { msg_send![class, storeWithURL: &*url] };
    let store = store?;
    STORE.set(Some(store.clone()));
    Some(store)
}

fn install(controller: &WKUserContentController, ids: &[String]) {
    let key = controller_key(controller);
    let previous = INSTALLED.with_borrow(|installed| installed.get(&key).cloned().unwrap_or_default());
    COMPILED.with_borrow(|compiled| {
        for id in previous.iter().filter(|id| !ids.contains(id)) {
            if let Some(list) = compiled.get(id) {
                unsafe {
                    let _: () = msg_send![controller, removeContentRuleList: &**list];
                }
            }
        }
        for id in ids.iter().filter(|id| !previous.contains(id)) {
            if let Some(list) = compiled.get(id) {
                unsafe {
                    let _: () = msg_send![controller, addContentRuleList: &**list];
                }
            }
        }
    });
    let kept: Vec<String> = ids.iter().filter(|id| COMPILED.with_borrow(|compiled| compiled.contains_key(*id))).cloned().collect();
    INSTALLED.with_borrow_mut(|installed| installed.insert(key, kept));
}

fn load(store: &AnyObject, id: String, json: String, done: impl FnOnce(Result<(), String>) + 'static) {
    let done = Rc::new(RefCell::new(Some(done)));
    let key = id.clone();
    let finish = {
        let done = Rc::clone(&done);
        move |result: Result<(), String>| {
            if let Some(done) = done.borrow_mut().take() {
                done(result);
            }
        }
    };
    let compile_json = json.clone();
    let compile_key = key.clone();
    let store_ref: Retained<AnyObject> = unsafe { Retained::retain(std::ptr::from_ref(store).cast_mut()) }.expect("the rule store");
    let compiled = {
        let finish = finish.clone();
        RcBlock::new(move |list: *mut AnyObject, error: *mut NSError| match (unsafe { list.as_ref() }, unsafe { error.as_ref() }) {
            (Some(list), _) => {
                if let Some(retained) = unsafe { Retained::retain(std::ptr::from_ref(list).cast_mut()) } {
                    COMPILED.with_borrow_mut(|compiled| compiled.insert(compile_key.clone(), retained));
                }
                finish(Ok(()));
            }
            (None, Some(error)) => finish(Err(error_message(error))),
            (None, None) => finish(Err("the rule list did not compile".to_string())),
        })
    };
    let looked_up = RcBlock::new(move |list: *mut AnyObject, _error: *mut NSError| {
        if let Some(list) = unsafe { list.as_ref() }
            && let Some(retained) = unsafe { Retained::retain(std::ptr::from_ref(list).cast_mut()) }
        {
            COMPILED.with_borrow_mut(|compiled| compiled.insert(key.clone(), retained));
            finish(Ok(()));
            return;
        }
        if compile_json.is_empty() {
            finish(Err(format!("the rule list {key} is not prepared")));
            return;
        }
        unsafe {
            let _: () = msg_send![
                &*store_ref,
                compileContentRuleListForIdentifier: &*ns(&key),
                encodedContentRuleList: &*ns(&compile_json),
                completionHandler: &*compiled
            ];
        }
    });
    unsafe {
        let _: () = msg_send![store, lookUpContentRuleListForIdentifier: &*ns(&id), completionHandler: &*looked_up];
    }
}

pub(crate) fn let_signal_change_requests(preferences: &WKWebpagePreferences) {
    let selector = sel!(_setActiveContentRuleListActionPatterns:);
    if preferences.respondsToSelector(selector) {
        let everywhere = NSSet::from_retained_slice(&[ns("*://*/*")]);
        let patterns = NSDictionary::from_retained_objects(&[&*ns(SIGNAL_LIST)], &[everywhere]);
        let _: () = unsafe { msg_send![preferences, _setActiveContentRuleListActionPatterns: &*patterns] };
    }
}

fn place_signal(controller: &WKUserContentController) {
    COMPILED.with_borrow(|compiled| {
        let Some(list) = compiled.get(SIGNAL_LIST) else { return };
        unsafe {
            if crate::protections().global_privacy_control {
                let _: () = msg_send![controller, addContentRuleList: &**list];
            } else {
                let _: () = msg_send![controller, removeContentRuleList: &**list];
            }
        }
    });
}

pub(crate) fn send_signal(controller: Retained<WKUserContentController>) {
    load_signal(move || place_signal(&controller));
}

pub(crate) fn load_signal(then: impl FnOnce() + 'static) {
    if COMPILED.with_borrow(|compiled| compiled.contains_key(SIGNAL_LIST)) {
        return then();
    }
    if let Some(store) = rule_store() {
        load(&store, SIGNAL_LIST.to_owned(), SIGNAL_RULE.to_owned(), move |result| match result {
            Ok(()) => then(),
            Err(message) => eprintln!("orbweave: Global Privacy Control is not sent: {message}"),
        });
    }
}

fn prune(store: &Retained<AnyObject>, wanted: Vec<String>) {
    let wanted = RefCell::new(wanted);
    let found = RcBlock::new({
        let store = store.clone();
        move |ids: *mut NSArray<NSString>| {
            let Some(ids) = (unsafe { ids.as_ref() }) else { return };
            let mut wanted = wanted.take();
            INSTALLED.with_borrow(|installed| wanted.extend(installed.values().flatten().cloned()));
            wanted.push(SIGNAL_LIST.to_owned());
            COMPILED.with_borrow_mut(|compiled| compiled.retain(|id, _| wanted.contains(id)));
            for id in ids.iter().filter(|id| !wanted.contains(&id.to_string())) {
                let ended = RcBlock::new(|_error: *mut NSError| {});
                let _: () = unsafe { msg_send![&*store, removeContentRuleListForIdentifier: &*id, completionHandler: &*ended] };
            }
        }
    });
    let _: () = unsafe { msg_send![&**store, getAvailableContentRuleListIdentifiers: &*found] };
}

pub(crate) fn prepare(mtm: MainThreadMarker, lists: Vec<(String, String)>, reply: Reply<()>) {
    let pending = Pending::new(mtm, reply, PREPARE_TIMEOUT);
    let wanted: Vec<String> = lists.iter().map(|(id, _)| id.clone()).collect();
    let missing: Vec<(String, String)> =
        COMPILED.with_borrow(|compiled| lists.into_iter().filter(|(id, _)| !compiled.contains_key(id)).collect());
    let Some(store) = rule_store() else {
        pending.settle(Err("content rule lists are not available".to_string()));
        return;
    };
    if missing.is_empty() {
        pending.settle(Ok(()));
        prune(&store, wanted);
        return;
    }
    let remaining = Rc::new(Cell::new(missing.len()));
    let failure: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    for (id, json) in missing {
        let pending = pending.clone();
        let remaining = Rc::clone(&remaining);
        let failure = Rc::clone(&failure);
        let (kept, wanted) = (store.clone(), wanted.clone());
        load(&store, id, json, move |result| {
            if let Err(message) = result {
                *failure.borrow_mut() = Some(message);
            }
            remaining.set(remaining.get().saturating_sub(1));
            if remaining.get() == 0 {
                if failure.borrow().is_none() {
                    prune(&kept, wanted);
                }
                match failure.borrow_mut().take() {
                    Some(message) => pending.settle(Err(message)),
                    None => pending.settle(Ok(())),
                }
            }
        });
    }
}

pub(crate) fn apply(mtm: MainThreadMarker, controller: Retained<WKUserContentController>, lists: Vec<(String, String)>, reply: Reply<()>) {
    let pending = Pending::new(mtm, reply, COMPILE_TIMEOUT);
    let generation = next_generation(&controller);
    let ids: Vec<String> = lists.iter().map(|(id, _)| id.clone()).collect();
    let missing: Vec<(String, String)> =
        COMPILED.with_borrow(|compiled| lists.into_iter().filter(|(id, _)| !compiled.contains_key(id)).collect());
    if missing.is_empty() {
        install(&controller, &ids);
        pending.settle(Ok(()));
        return;
    }
    let Some(store) = rule_store() else {
        pending.settle(Err("content rule lists are not available".to_string()));
        return;
    };
    let remaining = Rc::new(Cell::new(missing.len()));
    let failure: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let ids = Rc::new(ids);
    for (id, json) in missing {
        let pending = pending.clone();
        let remaining = Rc::clone(&remaining);
        let failure = Rc::clone(&failure);
        let controller = controller.clone();
        let ids = Rc::clone(&ids);
        load(&store, id, json, move |result| {
            if let Err(message) = result {
                *failure.borrow_mut() = Some(message);
            }
            remaining.set(remaining.get().saturating_sub(1));
            if remaining.get() == 0 {
                if is_latest(&controller, generation) {
                    install(&controller, &ids);
                }
                match failure.borrow_mut().take() {
                    Some(message) => pending.settle(Err(message)),
                    None => pending.settle(Ok(())),
                }
            }
        });
    }
}
