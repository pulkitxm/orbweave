use serde_json::Value;

const VARIABLE: &str = "ORBWEAVE_TEST_NETWORK";

fn plan() -> Value {
    let value = std::env::var(VARIABLE).ok().filter(|_| cfg!(debug_assertions));
    value.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default()
}

pub(crate) fn arguments() -> String {
    let plan = plan();
    let argument = |key: &str, switch: &str| plan[key].as_str().map(|value| format!(" --{switch}={value}")).unwrap_or_default();
    argument("proxy", "proxy-server") + &argument("trusted_key", "ignore-certificate-errors-spki-list")
}

pub(crate) fn trusts(address: &str) -> bool {
    let host = address.strip_prefix("https://").and_then(|rest| rest.split(['/', ':']).next()).unwrap_or_default();
    plan()["trust"].get(host).is_some()
}
