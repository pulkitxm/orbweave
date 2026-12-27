use std::path::PathBuf;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY, CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString,
    ICoreWebView2CustomSchemeRegistration, ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
};
use webview2_com::{
    CoreWebView2CustomSchemeRegistration, CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler,
    NewBrowserVersionAvailableEventHandler,
};
use windows::core::PCWSTR;

use super::runtime;
use super::strings::{error_text, hstring, read};
use super::test_network;
use crate::chrome_url::CHROME_SCHEME;
use crate::formats::major_version;
use crate::protections::browser_arguments;
use crate::types::Event;

pub(crate) const BROWSER_ARGUMENTS: &str = "--disable-features=CalculateNativeWinOcclusion,msSmartScreenProtection,msWebOOUI,msPdfOOUI,HttpsUpgrades,HttpsFirstBalancedMode --disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows --no-pings";

pub(crate) const MINIMUM_RUNTIME_MAJOR: u32 = 120;

pub(crate) fn user_data_folder() -> PathBuf {
    orbweave_sys::paths::data_dir().join("webview2")
}

fn options() -> ICoreWebView2EnvironmentOptions {
    let options = CoreWebView2EnvironmentOptions::default();
    let scheme = CoreWebView2CustomSchemeRegistration::new(CHROME_SCHEME.to_string());
    unsafe {
        options.set_additional_browser_arguments(browser_arguments(BROWSER_ARGUMENTS, crate::protections()) + &test_network::arguments());
        options.set_exclusive_user_data_folder_access(false);
        options.set_enable_tracking_prevention(false);
        options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
        scheme.set_treat_as_secure(true);
        scheme.set_has_authority_component(true);
        options.set_scheme_registrations(vec![Some(ICoreWebView2CustomSchemeRegistration::from(scheme))]);
    }
    ICoreWebView2EnvironmentOptions::from(options)
}

pub(crate) fn runtime_version() -> Option<String> {
    read(|value| unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), value) }).filter(|version| !version.is_empty())
}

pub(crate) fn outdated(version: &str) -> Option<String> {
    let major = major_version(version)?;
    (major < MINIMUM_RUNTIME_MAJOR).then(|| {
        format!("WebView2 runtime {version} is older than the minimum version {MINIMUM_RUNTIME_MAJOR}; update the Microsoft Edge WebView2 Runtime")
    })
}

pub(crate) fn watch_updates(environment: &ICoreWebView2Environment) {
    let handler = NewBrowserVersionAvailableEventHandler::create(Box::new(|_, _| {
        if let Some(version) = runtime_version() {
            runtime::emit(Event::RuntimeUpdateAvailable { version });
        }
        Ok(())
    }));
    let mut token = 0i64;
    if let Err(error) = unsafe { environment.add_NewBrowserVersionAvailable(&handler, &mut token) } {
        eprintln!("orbweave-platform: runtime updates are not reported: {}", error_text(&error));
    }
}

pub(crate) fn create(done: impl FnOnce(Result<ICoreWebView2Environment, String>) + 'static) {
    if let Some(error) = runtime_version().as_deref().and_then(outdated) {
        done(Err(error));
        return;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtimes_below_the_floor_are_refused() {
        assert!(outdated("119.0.2151.97").is_some_and(|error| error.contains("119.0.2151.97")));
        assert_eq!(outdated("120.0.2210.55"), None);
        assert_eq!(outdated("143.0.3650.75"), None);
        assert_eq!(outdated("unknown"), None);
    }
}
