use serde_json::{Value, json};

use super::util::js_literal;

pub const PAGE: &str = include_str!("js/page.js");
pub const AGENT: &str = include_str!("js/agent.js");
pub const OPS: &str = include_str!("js/ops.js");

pub fn installer(source: &str, config: &Value) -> String {
    format!("{}({});\n", source.trim_end(), js_literal(config))
}

pub fn page_script(channel: &str, settings: &Value) -> String {
    installer(PAGE, &json!({ "channel": channel, "settings": settings }))
}

pub fn agent_script(channel: &str, handler: &str, inputs: bool, menu: bool) -> String {
    installer(AGENT, &json!({ "channel": channel, "handler": handler, "inputs": inputs, "menu": menu }))
}

pub fn live_script(channel: &str, inputs: bool, menu: bool, settings: &Value) -> String {
    format!(
        "const apply = window[{}]; if (typeof apply === \"function\") apply({}); return true;",
        js_literal(&json!(format!("{channel}:agent"))),
        js_literal(&json!({ "inputs": inputs, "menu": menu, "settings": settings }))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_installers_without_comments() {
        for source in [PAGE, AGENT] {
            assert!(source.starts_with("(function (config) {"));
            assert!(source.trim_end().ends_with("})"));
        }
        for source in [PAGE, AGENT, OPS] {
            assert!(!source.lines().any(|line| line.trim_start().starts_with("//")), "scripts carry no comments");
            assert!(!source.contains("/*"));
            assert!(!source.contains('\u{2014}'));
        }
        let page = page_script("ow-env-1", &json!({ "bodies": false }));
        assert!(page.ends_with("})({\"channel\":\"ow-env-1\",\"settings\":{\"bodies\":false}});\n"));
        assert!(!PAGE.contains("define(win, channel"), "the page world never sees the channel as a global");
    }

    #[test]
    fn the_agent_world_forwards_only_network_records_from_the_page() {
        assert!(AGENT.contains("if (!FORWARDED[record.k]) return;"));
        assert!(!AGENT.contains("input: true"));
        assert!(agent_script("ow-env-1", "agent", false, true).contains("\"inputs\":false,\"menu\":true"));
    }

    #[test]
    fn live_scripts_call_the_agent_world_hook() {
        let script = live_script("ow-env-1", true, false, &json!({ "bodies": true }));
        assert!(script.contains("window[\"ow-env-1:agent\"]"));
        assert!(script.contains("apply({\"inputs\":true,\"menu\":false,\"settings\":{\"bodies\":true}})"));
    }
}
