use std::path::PathBuf;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2CustomSchemeRegistration, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions,
};
use webview2_com::{CoreWebView2CustomSchemeRegistration, CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler};
use windows::core::PCWSTR;

use super::strings::{error_text, hstring};
use crate::chrome_url::CHROME_SCHEME;

pub(crate) const BROWSER_ARGUMENTS: &str = "--disable-features=CalculateNativeWinOcclusion,msSmartScreenProtection,msWebOOUI,msPdfOOUI --disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows";

pub(crate) fn user_data_folder() -> PathBuf {
    orbweave_sys::paths::data_dir().join("webview2")
}

fn options() -> ICoreWebView2EnvironmentOptions {
    let options = CoreWebView2EnvironmentOptions::default();
    let scheme = CoreWebView2CustomSchemeRegistration::new(CHROME_SCHEME.to_string());
    unsafe {
        options.set_additional_browser_arguments(BROWSER_ARGUMENTS.to_string());
        options.set_exclusive_user_data_folder_access(false);
        scheme.set_treat_as_secure(true);
        scheme.set_has_authority_component(true);
        options.set_scheme_registrations(vec![Some(ICoreWebView2CustomSchemeRegistration::from(scheme))]);
    }
    ICoreWebView2EnvironmentOptions::from(options)
}

pub(crate) fn create(done: impl FnOnce(Result<ICoreWebView2Environment, String>) + 'static) {
    let folder = user_data_folder();
    if let Err(error) = std::fs::create_dir_all(&folder) {
        done(Err(format!("could not create {}: {error}", folder.display())));
        return;
    }
    let folder = hstring(&folder.to_string_lossy());
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(Box::new(done) as Box<dyn FnOnce(Result<ICoreWebView2Environment, String>)>)));
    let callback_slot = std::rc::Rc::clone(&slot);
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        let outcome = match (result, environment) {
            (Ok(()), Some(environment)) => Ok(environment),
            (Err(error), _) => Err(format!("WebView2 runtime unavailable: {}", error_text(&error))),
            (Ok(()), None) => Err("WebView2 returned no environment".to_string()),
        };
        if let Some(done) = callback_slot.borrow_mut().take() {
            done(outcome);
        }
        Ok(())
    }));
    let started = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, &options(), &handler) };
    if let Err(error) = started
        && let Some(done) = slot.borrow_mut().take()
    {
        done(Err(format!("WebView2 runtime unavailable: {}", error_text(&error))));
    }
}
