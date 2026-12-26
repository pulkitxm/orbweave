use serde_json::Value;

const VARIABLE: &str = "ORBWEAVE_TEST_NETWORK";

fn plan() -> Value {
    let value = std::env::var(VARIABLE).ok().filter(|_| cfg!(debug_assertions));
    value.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default()
}

pub(crate) fn arguments() -> String {
    plan()["proxy"].as_str().map(|proxy| format!(" --proxy-server={proxy}")).unwrap_or_default()
}

pub(crate) fn trusts(address: &str) -> bool {
    let host = address.strip_prefix("https://").and_then(|rest| rest.split(['/', ':']).next()).unwrap_or_default();
    plan()["trust"].get(host).is_some()
}
