use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSError, NSJSONSerialization, NSJSONWritingOptions, NSString, NSURL, ns_string};

use crate::script::single_array_element;

pub(crate) fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

pub(crate) fn url_string(url: Option<Retained<NSURL>>) -> String {
    url.and_then(|url| url.absoluteString()).map(|text| text.to_string()).unwrap_or_default()
}

pub(crate) fn parse_url(text: &str) -> Option<Retained<NSURL>> {
    NSURL::URLWithString(&ns(text))
}

pub(crate) fn error_message(error: &NSError) -> String {
    let info = error.userInfo();
    let exception = info
        .objectForKey(ns_string!("WKJavaScriptExceptionMessage"))
        .and_then(|value| value.downcast::<NSString>().ok())
        .map(|text| text.to_string());
    let description = error.localizedDescription().to_string();
    match exception {
        Some(exception) if !exception.is_empty() => exception,
        _ => format!("{description} ({} {})", error.domain(), error.code()),
    }
}

pub(crate) fn object_to_json(object: Option<&AnyObject>) -> String {
    let Some(object) = object else {
        return "null".to_string();
    };
    if let Some(text) = object.downcast_ref::<NSString>() {
        return text.to_string();
    }
    let wrapped = NSArray::from_slice(&[object]);
    if !unsafe { NSJSONSerialization::isValidJSONObject(&wrapped) } {
        return "null".to_string();
    }
    let data = unsafe { NSJSONSerialization::dataWithJSONObject_options_error(&wrapped, NSJSONWritingOptions::empty()) };
    data.ok()
        .and_then(|data| String::from_utf8(data.to_vec()).ok())
        .and_then(|text| single_array_element(&text).map(str::to_string))
        .unwrap_or_else(|| "null".to_string())
}
