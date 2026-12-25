use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{AddScriptToExecuteOnDocumentCreatedCompletedHandler, ExecuteScriptCompletedHandler};

use super::cdp::{self, Countdown};
use super::dispatch::Pending;
use super::strings::hstring;
use crate::devtools::{
    evaluate_params, evaluate_result, execution_context_id, frame_guard, isolated_world_params, main_frame_id, new_document_script,
};
use crate::types::{UserScript, WebViewId, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    User,
    SharedStyle,
    PageStyle,
}

const GROUPS: [Group; 3] = [Group::User, Group::SharedStyle, Group::PageStyle];

enum Installed {
    Page(String),
    Agent(String),
}

#[derive(Default)]
struct Slot {
    generation: u64,
    installed: Vec<Installed>,
    waiting: Option<Vec<UserScript>>,
}

#[derive(Clone)]
struct Target {
    webview: ICoreWebView2,
    world: String,
}

#[derive(Default)]
struct Scripts {
    target: Option<Target>,
    slots: [Slot; GROUPS.len()],
}

thread_local! {
    static SCRIPTS: RefCell<HashMap<WebViewId, Scripts>> = RefCell::new(HashMap::new());
}

fn uninstall(webview: &ICoreWebView2, script: Installed) {
    match script {
        Installed::Page(id) => {
            let _ = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(&hstring(&id)) };
        }
        Installed::Agent(id) => cdp::fire(webview, "Page.removeScriptToEvaluateOnNewDocument", &json!({ "identifier": id })),
    }
}

fn keep(id: WebViewId, group: Group, generation: u64, script: Installed) {
    let stale = SCRIPTS.with_borrow_mut(|scripts| {
        let entry = scripts.get_mut(&id)?;
        let slot = &mut entry.slots[group as usize];
        if slot.generation == generation {
            slot.installed.push(script);
            return None;
        }
        entry.target.clone().map(|target| (target.webview, script))
    });
    if let Some((webview, script)) = stale {
        uninstall(&webview, script);
    }
}

fn identifier(response: &str) -> Option<String> {
    let value: Value = serde_json::from_str(response).ok()?;
    value["identifier"].as_str().map(str::to_string)
}

fn install(target: &Target, script: &UserScript, done: impl FnOnce(Option<Installed>) + 'static) {
    let source = frame_guard(&script.source, script.all_frames);
    if script.world == World::Agent {
        let params = new_document_script(&source, Some(&target.world));
        cdp::call(&target.webview, "Page.addScriptToEvaluateOnNewDocument", &params, move |response| {
            done(response.ok().and_then(|json| identifier(&json)).map(Installed::Agent));
        });
        return;
    }
    let slot = Rc::new(RefCell::new(Some(done)));
    let callback_slot = Rc::clone(&slot);
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, id| {
        let done = callback_slot.borrow_mut().take();
        if let Some(done) = done {
            done(result.is_ok().then_some(Installed::Page(id)));
        }
        Ok(())
    }));
    if unsafe { target.webview.AddScriptToExecuteOnDocumentCreated(&hstring(&source), &handler) }.is_err() {
        let done = slot.borrow_mut().take();
        if let Some(done) = done {
            done(None);
        }
    }
}

fn install_all(id: WebViewId, group: Group, generation: u64, target: &Target, scripts: &[UserScript], countdown: Option<&Rc<Countdown>>) {
    for script in scripts {
        let countdown = countdown.cloned();
        if let Some(countdown) = &countdown {
            countdown.add();
        }
        install(target, script, move |installed| {
            if let Some(installed) = installed {
                keep(id, group, generation, installed);
            }
            if let Some(countdown) = countdown {
                countdown.tick();
            }
        });
    }
}

pub(crate) fn attach(id: WebViewId, webview: &ICoreWebView2, world: &str, user_scripts: &[UserScript], countdown: &Rc<Countdown>) {
    let target = Target { webview: webview.clone(), world: world.to_string() };
    let waiting = SCRIPTS.with_borrow_mut(|scripts| {
        let entry = scripts.entry(id).or_default();
        entry.target = Some(target.clone());
        GROUPS.map(|group| {
            let slot = &mut entry.slots[group as usize];
            (group, slot.generation, slot.waiting.take())
        })
    });
    for (group, generation, scripts) in waiting {
        let scripts = scripts.as_deref().unwrap_or(if group == Group::User { user_scripts } else { &[] });
        install_all(id, group, generation, &target, scripts, Some(countdown));
    }
}

pub(crate) fn replace(id: WebViewId, group: Group, scripts: Vec<UserScript>) {
    let ready = SCRIPTS.with_borrow_mut(|entries| {
        let entry = entries.entry(id).or_default();
        let slot = &mut entry.slots[group as usize];
        slot.generation += 1;
        match &entry.target {
            Some(target) => Some((target.clone(), slot.generation, std::mem::take(&mut slot.installed), scripts)),
            None => {
                slot.waiting = Some(scripts);
                None
            }
        }
    });
    if let Some((target, generation, old, scripts)) = ready {
        for script in old {
            uninstall(&target.webview, script);
        }
        install_all(id, group, generation, &target, &scripts, None);
    }
}

pub(crate) fn add(id: WebViewId, script: &UserScript) {
    let ready = SCRIPTS.with_borrow(|entries| {
        let entry = entries.get(&id)?;
        Some((entry.target.clone()?, entry.slots[Group::User as usize].generation))
    });
    if let Some((target, generation)) = ready {
        install_all(id, Group::User, generation, &target, std::slice::from_ref(script), None);
    }
}

pub(crate) fn webview(id: WebViewId) -> Option<ICoreWebView2> {
    SCRIPTS.with_borrow(|scripts| scripts.get(&id)?.target.as_ref().map(|target| target.webview.clone()))
}

pub(crate) fn world_name(id: WebViewId) -> Option<String> {
    SCRIPTS.with_borrow(|scripts| scripts.get(&id)?.target.as_ref().map(|target| target.world.clone()))
}

pub(crate) fn forget(id: WebViewId) {
    let entry = SCRIPTS.with_borrow_mut(|scripts| scripts.remove(&id));
    drop(entry);
}

fn run(webview: &ICoreWebView2, js: &str, context: Option<i64>, pending: Pending<String>) {
    cdp::call(webview, "Runtime.evaluate", &evaluate_params(js, context), move |response| {
        pending.settle(response.and_then(|json| evaluate_result(&json)));
    });
}

pub(crate) fn evaluate(webview: &ICoreWebView2, world: World, world_name: &str, js: &str, pending: Pending<String>) {
    if world == World::Page {
        run(webview, js, None, pending);
        return;
    }
    let target = webview.clone();
    let world_name = world_name.to_string();
    let js = js.to_string();
    cdp::call(webview, "Page.getFrameTree", &json!({}), move |response| {
        let frame = match response.map(|json| main_frame_id(&json)) {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                pending.settle(Err("page has no main frame".to_string()));
                return;
            }
            Err(error) => {
                pending.settle(Err(error));
                return;
            }
        };
        let evaluator = target.clone();
        cdp::call(&target, "Page.createIsolatedWorld", &isolated_world_params(&frame, &world_name), move |response| {
            match response.map(|json| execution_context_id(&json)) {
                Ok(Some(context)) => run(&evaluator, &js, Some(context), pending),
                Ok(None) => pending.settle(Err("agent world is unavailable".to_string())),
                Err(error) => pending.settle(Err(error)),
            }
        });
    });
}

pub(crate) fn execute(webview: &ICoreWebView2, script: &str) {
    let handler = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe { webview.ExecuteScript(&hstring(script), &handler) };
}
