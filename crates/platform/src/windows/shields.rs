use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SERVICE_WORKER, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SHARED_WORKER,
    ICoreWebView2, ICoreWebView2_22, ICoreWebView2Environment, ICoreWebView2HttpRequestHeaders, ICoreWebView2WebResourceRequestedEventArgs,
    ICoreWebView2WebResourceRequestedEventArgs2,
};
use webview2_com::{NavigationStartingEventHandler, WebResourceRequestedEventHandler};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::Interface;

use super::cdp;
use super::dispatch::{Pending, Proxy, fail_later};
use super::scripting::{self, Group};
use super::strings::{hstring, read};
use super::webview::Setup;
use crate::content_rules::{Kinds, Page, Request, RuleList, bare_address, decide, host_of, https_address, style_script};
use crate::protections::trimmed_referrer;
use crate::types::{Reply, UserScript, WebViewId, World};

const APPLY_TIMEOUT: Duration = Duration::from_secs(30);
const PREPARE_TIMEOUT: Duration = Duration::from_secs(180);
const STYLE_TIMEOUT: Duration = Duration::from_secs(10);
const BLOCKED_STATUS: i32 = 403;

type Lists = Rc<Vec<Arc<RuleList>>>;
type Compiled = Vec<(String, Result<RuleList, String>)>;
type CompileDone = Box<dyn FnOnce(Compiled)>;

#[derive(Default)]
struct Attached {
    ids: Vec<String>,
    lists: Lists,
    generation: u64,
    address: String,
    frames: HashSet<String>,
    framed: HashSet<String>,
    page: Option<Rc<Page>>,
    page_source: String,
    page_script: Option<String>,
    shared: Option<String>,
}

thread_local! {
    static COMPILED: RefCell<HashMap<String, Arc<RuleList>>> = RefCell::new(HashMap::new());
    static ATTACHED: RefCell<HashMap<WebViewId, Attached>> = RefCell::new(HashMap::new());
    static COMPILING: RefCell<HashMap<u64, CompileDone>> = RefCell::new(HashMap::new());
    static NEXT_COMPILE: Cell<u64> = const { Cell::new(0) };
}

fn with_attached<R>(id: WebViewId, act: impl FnOnce(&mut Attached) -> R) -> Option<R> {
    ATTACHED.with_borrow_mut(|attached| attached.get_mut(&id).map(act))
}

fn next_generation(id: WebViewId) -> u64 {
    ATTACHED.with_borrow_mut(|attached| {
        let entry = attached.entry(id).or_default();
        entry.generation += 1;
        entry.generation
    })
}

fn compile(lists: Vec<(String, String)>, done: impl FnOnce(Result<(), String>) + 'static) {
    let missing: Vec<(String, String)> =
        COMPILED.with_borrow(|compiled| lists.into_iter().filter(|(id, _)| !compiled.contains_key(id)).collect());
    if missing.is_empty() {
        return done(Ok(()));
    }
    let key = NEXT_COMPILE.get() + 1;
    NEXT_COMPILE.set(key);
    let finish = move |compiled: Compiled| {
        let mut outcome = Ok(());
        for (id, result) in compiled {
            match result {
                Ok(list) => {
                    COMPILED.with_borrow_mut(|known| known.insert(id, Arc::new(list)));
                }
                Err(error) => outcome = Err(error),
            }
        }
        done(outcome);
    };
    COMPILING.with_borrow_mut(|compiling| compiling.insert(key, Box::new(finish)));
    let proxy = Proxy::new();
    std::thread::spawn(move || {
        let parse = |id: &str, json: &str| {
            if json.is_empty() { Err(format!("the rule list {id} is not prepared")) } else { RuleList::parse(json) }
        };
        let compiled: Compiled = missing
            .into_iter()
            .map(|(id, json)| {
                let result = parse(&id, &json);
                (id, result)
            })
            .collect();
        proxy.send(Box::new(move |_| {
            let finish = COMPILING.with_borrow_mut(|compiling| compiling.remove(&key));
            if let Some(finish) = finish {
                finish(compiled);
            }
        }));
    });
}

fn prune(wanted: &[String]) {
    let attached: HashSet<String> =
        ATTACHED.with_borrow(|attached| attached.values().flat_map(|entry| entry.ids.iter().cloned()).collect());
    COMPILED.with_borrow_mut(|compiled| compiled.retain(|id, _| wanted.contains(id) || attached.contains(id)));
}

fn install(webview: WebViewId, generation: u64, ids: &[String]) {
    let (ready, lists): (Vec<String>, Vec<Arc<RuleList>>) =
        COMPILED.with_borrow(|compiled| ids.iter().filter_map(|id| Some((id.clone(), Arc::clone(compiled.get(id)?)))).unzip());
    let changed = ATTACHED.with_borrow_mut(|attached| {
        let entry = attached.get_mut(&webview).filter(|entry| entry.generation == generation && entry.ids != ready)?;
        entry.lists = Rc::new(lists);
        entry.ids = ready;
        Some(entry.address.clone())
    });
    if let Some(address) = changed {
        update_page_style(webview, &address);
    }
}

fn agent_script(source: String) -> UserScript {
    UserScript { source, world: World::Agent, all_frames: true }
}

fn update_page_style(webview: WebViewId, address: &str) {
    let Some(lists) = with_attached(webview, |entry| Rc::clone(&entry.lists)) else {
        return;
    };
    let page = Page::new(address);
    let shared: String = lists.iter().map(|list| list.shared_css(&page)).collect();
    let known = with_attached(webview, |entry| entry.shared.as_deref().unwrap_or_default() == shared);
    if known == Some(false) {
        let scripts = if shared.is_empty() { Vec::new() } else { vec![agent_script(style_script("shared", None, &shared))] };
        with_attached(webview, |entry| entry.shared = Some(shared));
        scripting::replace(webview, Group::SharedStyle, scripts);
    }
    let mut css = String::new();
    lists.iter().for_each(|list| list.page_css(&page, &mut css));
    let changed = with_attached(webview, |entry| {
        let script = (!css.is_empty() || entry.page_script.is_some())
            .then(|| style_script("page", Some(&host_of(address).unwrap_or_default()), &css));
        let changed = entry.page_script != script;
        entry.page_script.clone_from(&script);
        changed.then_some(script)
    });
    if let Some(script) = changed.flatten() {
        scripting::replace(webview, Group::PageStyle, script.map(agent_script).into_iter().collect());
    }
}

pub(crate) fn navigation_starting(webview: WebViewId, address: &str) {
    with_attached(webview, |entry| {
        entry.frames.clear();
        entry.framed.clear();
        entry.address = address.to_string();
    });
    update_page_style(webview, address);
}

pub(crate) fn navigation_committed(id: WebViewId, webview: &ICoreWebView2) {
    let script = with_attached(id, |entry| entry.page_script.clone()).flatten();
    if let (Some(script), Some(world)) = (script, scripting::world_name(id)) {
        scripting::evaluate(webview, World::Agent, &world, &script, Pending::new(Box::new(|_, _| {}), STYLE_TIMEOUT));
    }
}

fn header(headers: &ICoreWebView2HttpRequestHeaders, name: &str) -> Option<String> {
    read(|value| unsafe { headers.GetHeader(&hstring(name), value) }).filter(|value| !value.is_empty())
}

fn from_worker(args: &ICoreWebView2WebResourceRequestedEventArgs) -> bool {
    let mut kind = COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS::default();
    let known = args.cast::<ICoreWebView2WebResourceRequestedEventArgs2>().and_then(|args| unsafe { args.RequestedSourceKind(&mut kind) });
    known.is_ok()
        && (kind == COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SERVICE_WORKER
            || kind == COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SHARED_WORKER)
}

fn current_page(id: WebViewId, webview: &ICoreWebView2) -> Rc<Page> {
    let source = read(|value| unsafe { webview.Source(value) }).unwrap_or_default();
    let known = with_attached(id, |entry| entry.page.clone().filter(|_| entry.page_source == source)).flatten();
    known.unwrap_or_else(|| {
        let page = Rc::new(Page::new(&source));
        with_attached(id, |entry| {
            entry.page_source = source;
            entry.page = Some(Rc::clone(&page));
        });
        page
    })
}

fn source_page(id: WebViewId, webview: &ICoreWebView2, referrer: Option<&str>) -> Rc<Page> {
    let framed = referrer.filter(|referrer| {
        host_of(referrer).is_some_and(|host| with_attached(id, |entry| entry.framed.contains(&host)).unwrap_or_default())
    });
    let page = current_page(id, webview);
    match framed {
        Some(frame) if host_of(frame).as_deref() != page.host() => Rc::new(page.framing(frame)),
        _ => page,
    }
}

fn requested(
    id: WebViewId,
    environment: &ICoreWebView2Environment,
    webview: &ICoreWebView2,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> windows::core::Result<()> {
    let request = unsafe { args.Request()? };
    let url = read(|value| unsafe { request.Uri(value) }).unwrap_or_default();
    if host_of(&url).is_none() {
        return Ok(());
    }
    let headers = unsafe { request.Headers()? };
    let referrer = header(&headers, "Referer");
    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
    unsafe { args.ResourceContext(&mut context)? };
    let document = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT;
    let state = with_attached(id, |entry| (Rc::clone(&entry.lists), document && entry.frames.remove(bare_address(&url))));
    let Some((lists, frame)) = state else {
        return Ok(());
    };
    let kinds = Kinds::of_context(context.0, frame);
    let page = if kinds == Kinds::PAGE { Rc::new(Page::new(&url)) } else { source_page(id, webview, referrer.as_deref()) };
    let foreign = from_worker(args) && referrer.as_deref().and_then(host_of).as_deref() != page.host();
    if !lists.is_empty() && !foreign {
        let verdict = decide(&lists, &Request::new(&url, kinds, &page));
        if let Some(neutral) = verdict.neutral.filter(|_| verdict.block) {
            let (mime, body) = neutral.file();
            let headers = format!("Content-Type: {mime}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}", body.len());
            let stream = unsafe { SHCreateMemStream(Some(body)) };
            let response = unsafe { environment.CreateWebResourceResponse(stream.as_ref(), 200, &hstring("OK"), &hstring(&headers))? };
            return unsafe { args.SetResponse(&response) };
        }
        if verdict.block {
            let response = unsafe { environment.CreateWebResourceResponse(None, BLOCKED_STATUS, &hstring("Blocked"), &hstring(""))? };
            return unsafe { args.SetResponse(&response) };
        }
        if let Some(secure) = https_address(&url).filter(|_| verdict.https) {
            unsafe { request.SetUri(&hstring(&secure))? };
        }
    }
    let protections = crate::protections();
    if protections.global_privacy_control {
        let _ = unsafe { headers.SetHeader(&hstring("Sec-GPC"), &hstring("1")) };
    }
    let trimmed = referrer.filter(|_| protections.trim_referrer).and_then(|referrer| trimmed_referrer(&referrer, &url));
    if let Some(trimmed) = trimmed {
        unsafe { headers.SetHeader(&hstring("Referer"), &hstring(&trimmed))? };
    }
    Ok(())
}

pub(crate) fn popup_blocked(id: WebViewId, webview: &ICoreWebView2, url: &str) -> bool {
    let lists = with_attached(id, |entry| Rc::clone(&entry.lists)).unwrap_or_default();
    !lists.is_empty() && decide(&lists, &Request::new(url, Kinds::POPUP, &current_page(id, webview))).block
}

fn add_filter(webview: &ICoreWebView2) -> windows::core::Result<()> {
    let every = hstring("*");
    match webview.cast::<ICoreWebView2_22>() {
        Ok(webview) => unsafe {
            webview.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &every,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )
        },
        Err(_) => unsafe { webview.AddWebResourceRequestedFilter(&every, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL) },
    }
}

pub(crate) fn attach(setup: &Setup, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    let id = setup.id;
    next_generation(id);
    let environment = setup.environment.clone();
    add_filter(webview)?;
    unsafe {
        webview.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| match (sender, args) {
                (Some(sender), Some(args)) => requested(id, &environment, &sender, &args),
                _ => Ok(()),
            })),
            token,
        )?;
        webview.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let url = args.and_then(|args| read(|value| args.Uri(value)));
                if let Some((host, url)) = url.and_then(|url| Some((host_of(&url)?, url))) {
                    with_attached(id, |entry| {
                        entry.frames.insert(bare_address(&url).to_string());
                        entry.framed.insert(host);
                    });
                }
                Ok(())
            })),
            token,
        )?;
    }
    protect(webview);
    Ok(())
}

fn protect(webview: &ICoreWebView2) {
    let block = crate::protections().block_third_party_cookies;
    let controls = json!({
        "enableThirdPartyCookieRestriction": block,
        "disableThirdPartyCookieMetadata": false,
        "disableThirdPartyCookieHeuristics": false,
    });
    cdp::fire(webview, "Network.enable", &json!({ "maxTotalBufferSize": 0, "maxResourceBufferSize": 0 }));
    cdp::fire(webview, "Network.setCookieControls", &controls);
}

pub(crate) fn forget(id: WebViewId) {
    let entry = ATTACHED.with_borrow_mut(|attached| attached.remove(&id));
    drop(entry);
}

impl super::App {
    pub fn env_replace_scripts(&mut self, webview: WebViewId, scripts: Vec<UserScript>) {
        if self.webviews.contains_key(&webview) {
            scripting::replace(webview, Group::User, scripts);
        }
    }

    pub fn env_prepare_rules(&mut self, lists: Vec<(String, String)>, reply: Reply<()>) {
        let pending = Pending::new(reply, PREPARE_TIMEOUT);
        let ids: Vec<String> = lists.iter().map(|(id, _)| id.clone()).collect();
        compile(lists, move |result| {
            if result.is_ok() {
                prune(&ids);
            }
            pending.settle(result);
        });
    }

    pub fn env_apply_rules(&mut self, webview: WebViewId, lists: Vec<(String, String)>, reply: Reply<()>) {
        if !self.webviews.contains_key(&webview) {
            return fail_later(reply, "unknown web view");
        }
        let generation = next_generation(webview);
        let pending = Pending::new(reply, APPLY_TIMEOUT);
        let ids: Vec<String> = lists.iter().map(|(id, _)| id.clone()).collect();
        install(webview, generation, &ids);
        compile(lists, move |result| {
            install(webview, generation, &ids);
            pending.settle(result);
        });
    }

    pub fn env_protect(&mut self, webview: WebViewId) {
        if let Some(webview) = scripting::webview(webview) {
            protect(&webview);
        }
    }
}
