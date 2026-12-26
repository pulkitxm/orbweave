use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;

use webview2_com::BasicAuthenticationRequestedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2_10, ICoreWebView2BasicAuthenticationRequestedEventArgs, ICoreWebView2Deferral,
};
use windows::core::Interface;

use super::app::App;
use super::dispatch;
use super::runtime;
use super::settle::Settle;
use super::strings::{hstring, read};
use crate::page_rules::{auth_method_and_realm, endpoint, sign_in_is_over};
use crate::slices::PageEvent;
use crate::slices::page::{AuthAnswer, AuthChallenge};
use crate::types::{Event, Parent, WebViewId};

const AUTH_TIMEOUT: Duration = Duration::from_secs(60);

type Site = (WebViewId, String, String);

struct Waiting {
    site: Site,
    settle: Settle<AuthAnswer>,
}

thread_local! {
    static CHALLENGES: RefCell<HashMap<u64, Waiting>> = RefCell::new(HashMap::new());
    static NEXT_CHALLENGE: Cell<u64> = const { Cell::new(0) };
    static ATTEMPTS: RefCell<HashMap<Site, u32>> = RefCell::new(HashMap::new());
}

fn respond(args: &ICoreWebView2BasicAuthenticationRequestedEventArgs, answer: AuthAnswer) -> windows::core::Result<()> {
    unsafe {
        match answer {
            AuthAnswer::Credential { user, password } => {
                let response = args.Response()?;
                response.SetUserName(&hstring(&user))?;
                response.SetPassword(&hstring(&password))
            }
            AuthAnswer::Default | AuthAnswer::Cancel | AuthAnswer::Ask { .. } => args.SetCancel(true),
        }
    }
}

fn person_can_answer(app: &App, id: WebViewId) -> bool {
    !crate::hidden::is_hidden() && app.webviews.get(&id).is_some_and(|entry| matches!(entry.parent, Parent::Window(_)))
}

fn challenge(webview: WebViewId, url: &str, header: &str) -> Option<AuthChallenge> {
    let (method, realm) = auth_method_and_realm(header)?;
    let site = endpoint(url)?;
    Some(AuthChallenge {
        id: 0,
        webview,
        scheme: site.scheme,
        host: site.host,
        port: site.port,
        realm,
        method: method.to_string(),
        failures: 0,
    })
}

fn decide(
    app: &App,
    id: WebViewId,
    args: ICoreWebView2BasicAuthenticationRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    challenge: Option<AuthChallenge>,
) {
    if person_can_answer(app, id) {
        let _ = unsafe { deferral.Complete() };
        return;
    }
    let settle = Settle::new(
        move |answer| unsafe {
            if respond(&args, answer).is_err() {
                let _ = args.SetCancel(true);
            }
            let _ = deferral.Complete();
        },
        AuthAnswer::Cancel,
    );
    let Some(mut challenge) = challenge else {
        settle.finish(AuthAnswer::Cancel);
        return;
    };
    let site = (id, challenge.origin(), challenge.realm.clone());
    let number = NEXT_CHALLENGE.get() + 1;
    NEXT_CHALLENGE.set(number);
    challenge.id = number;
    challenge.failures = ATTEMPTS.with_borrow(|attempts| attempts.get(&site).copied().unwrap_or(0));
    CHALLENGES.with_borrow_mut(|pending| pending.insert(number, Waiting { site, settle }));
    dispatch::after(AUTH_TIMEOUT, move || answer(number, AuthAnswer::Cancel));
    runtime::emit(Event::Page(PageEvent::HttpAuth(challenge)));
}

pub(crate) fn answer(number: u64, answer: AuthAnswer) {
    let Some(Waiting { site, settle }) = CHALLENGES.with_borrow_mut(|pending| pending.remove(&number)) else {
        return;
    };
    ATTEMPTS.with_borrow_mut(|attempts| {
        if matches!(answer, AuthAnswer::Credential { .. }) {
            *attempts.entry(site).or_default() += 1;
        } else {
            attempts.remove(&site);
        }
    });
    settle.finish(answer);
}

pub(crate) fn attach(id: WebViewId, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    let handler = BasicAuthenticationRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        crate::https_upgrade::upgrades(|upgrades| upgrades.answered(id));
        let url = read(|value| unsafe { args.Uri(value) }).unwrap_or_default();
        let header = read(|value| unsafe { args.Challenge(value) }).unwrap_or_default();
        let deferral = unsafe { args.GetDeferral()? };
        let challenge = challenge(id, &url, &header);
        runtime::schedule(move |app| decide(app, id, args, deferral, challenge));
        Ok(())
    }));
    unsafe { webview.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(&handler, token) }
}

pub(crate) fn navigation_settled(id: WebViewId, success: bool, status: i32) {
    if sign_in_is_over(success, status) {
        ATTEMPTS.with_borrow_mut(|attempts| attempts.retain(|(webview, _, _), _| *webview != id));
    }
}

pub(crate) fn forget(id: WebViewId) {
    ATTEMPTS.with_borrow_mut(|attempts| attempts.retain(|(webview, _, _), _| *webview != id));
    let abandoned: Vec<Waiting> =
        CHALLENGES.with_borrow_mut(|pending| pending.extract_if(|_, waiting| waiting.site.0 == id).map(|(_, waiting)| waiting).collect());
    drop(abandoned);
}
