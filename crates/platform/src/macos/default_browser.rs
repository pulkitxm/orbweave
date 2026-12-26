use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSBundle, NSError, NSURL};

use super::strings::{ns, parse_url};
use crate::default_browser::{APP_ID, Chosen, Handler, Status};

const SCHEMES: [(&str, &str); 2] = [("http", "http://example.com"), ("https", "https://example.com")];
const ANSWER_TIME: Duration = Duration::from_secs(120);

fn own_app() -> Option<Retained<NSURL>> {
    NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&ns(APP_ID))
}

fn app_for(address: &str) -> Option<String> {
    let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&*parse_url(address)?)?;
    let identifier = NSBundle::bundleWithURL(&app).and_then(|bundle| bundle.bundleIdentifier());
    identifier.or_else(|| app.path()).map(|name| name.to_string())
}

fn handler((kind, address): (&'static str, &str)) -> Handler {
    let app = app_for(address);
    Handler { kind, ours: app.as_deref() == Some(APP_ID), app }
}

pub fn status() -> Result<Status, String> {
    Ok(Status { registered: own_app().is_some(), handlers: SCHEMES.map(handler).into() })
}

pub fn choose() -> Result<Chosen, String> {
    let app = own_app().ok_or("macOS knows no installed Orbweave app; move Orbweave to Applications and open it once")?;
    for (scheme, address) in SCHEMES {
        if handler((scheme, address)).ours {
            continue;
        }
        let (answered, answer) = mpsc::channel();
        let done = RcBlock::new(move |error: *mut NSError| {
            let _ = answered.send(error.is_null());
        });
        NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(&app, &ns(scheme), Some(&done));
        if answer.recv_timeout(ANSWER_TIME) != Ok(true) {
            break;
        }
    }
    Ok(Chosen::Applied)
}

pub fn refresh() -> Result<bool, String> {
    Ok(false)
}

pub fn remove() -> Result<bool, String> {
    Ok(false)
}
