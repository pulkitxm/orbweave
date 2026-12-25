use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSError;
use objc2_web_kit::WKUserContentController;

use super::{class, file_url};
use crate::macos::dispatch::Pending;
use crate::macos::strings::{error_message, ns};
use crate::types::Reply;

const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);

thread_local! {
    static COMPILED: RefCell<HashMap<String, Retained<AnyObject>>> = RefCell::new(HashMap::new());
    static STORE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static GENERATIONS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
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
    unsafe { controller.removeAllContentRuleLists() };
    COMPILED.with_borrow(|compiled| {
        for id in ids {
            if let Some(list) = compiled.get(id) {
                unsafe {
                    let _: () = msg_send![controller, addContentRuleList: &**list];
                }
            }
        }
    });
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
        let key = id.clone();
        let block = RcBlock::new(move |list: *mut AnyObject, error: *mut NSError| {
            match (unsafe { list.as_ref() }, unsafe { error.as_ref() }) {
                (Some(list), _) => {
                    let retained = unsafe { Retained::retain(std::ptr::from_ref(list).cast_mut()) };
                    if let Some(retained) = retained {
                        COMPILED.with_borrow_mut(|compiled| compiled.insert(key.clone(), retained));
                    }
                }
                (None, Some(error)) => *failure.borrow_mut() = Some(error_message(error)),
                (None, None) => *failure.borrow_mut() = Some("the rule list did not compile".to_string()),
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
        unsafe {
            let _: () = msg_send![
                &*store,
                compileContentRuleListForIdentifier: &*ns(&id),
                encodedContentRuleList: &*ns(&json),
                completionHandler: &*block
            ];
        }
    }
}
