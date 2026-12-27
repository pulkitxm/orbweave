use serde_json::{Value, json};

use super::util::js_literal;

pub const PAGE: &str = include_str!("js/page.js");
pub const AGENT: &str = include_str!("js/agent.js");
const CAPTURE: &str = include_str!("js/capture.js");
pub const OPS: &str = include_str!("js/ops.js");

pub fn installer(source: &str, config: &Value) -> String {
    format!("{}({});\n", source.trim_end(), js_literal(config))
}

pub fn page_script(channel: &str, settings: &Value) -> String {
    installer(PAGE, &json!({ "channel": channel, "settings": settings }))
}

#[derive(Clone, Copy)]
pub struct PageMenu {
    pub pointer: bool,
    pub key: bool,
}

pub fn agent_script(channel: &str, handler: &str, inputs: bool, menu: PageMenu) -> String {
    let script = installer(AGENT, &json!({ "channel": channel, "handler": handler, "menu": menu.pointer, "menuKey": menu.key }));
    if inputs { script + &format!("(() => {{ {} }})();\n", configure(channel, true, menu, &Value::Null)) } else { script }
}

fn configure(channel: &str, inputs: bool, menu: PageMenu, settings: &Value) -> String {
    format!(
        "const apply = window[{}]; if (typeof apply === \"function\") apply({{ ...{}, capture: {} }});",
        js_literal(&json!(format!("{channel}:agent"))),
        js_literal(&json!({ "inputs": inputs, "menu": menu.pointer, "menuKey": menu.key, "settings": settings })),
        if inputs { CAPTURE.trim_end() } else { "null" }
    )
}

pub fn live_script(channel: &str, inputs: bool, menu: PageMenu, settings: &Value) -> String {
    format!("{} return true;", configure(channel, inputs, menu, settings))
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
        for source in [PAGE, AGENT, CAPTURE, OPS] {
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
        let menu = PageMenu { pointer: true, key: false };
        let quiet = agent_script("ow-env-1", "agent", false, menu);
        assert!(quiet.contains("\"menu\":true,\"menuKey\":false") && !quiet.contains(CAPTURE.trim_end()));
        assert!(agent_script("ow-env-1", "agent", true, menu).contains(CAPTURE.trim_end()));
    }

    #[test]
    fn live_scripts_call_the_agent_world_hook() {
        let script = live_script("ow-env-1", true, PageMenu { pointer: false, key: true }, &json!({ "bodies": true }));
        assert!(script.contains("window[\"ow-env-1:agent\"]"));
        assert!(script.contains("...{\"inputs\":true,\"menu\":false,\"menuKey\":true,\"settings\":{\"bodies\":true}}"));
        assert!(script.contains(CAPTURE.trim_end()));
        assert!(live_script("ow-env-1", false, PageMenu { pointer: false, key: false }, &json!({})).contains("capture: null"));
    }
}
