use serde_json::{Value, json};

use super::util::js_literal;

pub const PAGE: &str = include_str!("js/page.js");
pub const AGENT: &str = include_str!("js/agent.js");
pub const OPS: &str = include_str!("js/ops.js");

pub fn installer(source: &str, config: &Value) -> String {
    format!("{}({});\n", source.trim_end(), js_literal(config))
}

pub fn page_script(channel: &str) -> String {
    installer(PAGE, &json!({ "channel": channel }))
}

pub fn agent_script(channel: &str, handler: &str) -> String {
    installer(AGENT, &json!({ "channel": channel, "handler": handler }))
}

pub fn configure_script(channel: &str, config: &Value) -> String {
    format!(
        "(function () {{ const configure = window[{}]; if (typeof configure === \"function\") configure({}); }})();\n",
        js_literal(&json!(channel)),
        js_literal(config)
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
        let page = page_script("ow-env-1");
        assert!(page.ends_with("})({\"channel\":\"ow-env-1\"});\n"));
    }

    #[test]
    fn configure_scripts_call_the_channel_function() {
        let script = configure_script("ow-env-1", &json!({ "bodies": true }));
        assert!(script.contains("window[\"ow-env-1\"]"));
        assert!(script.contains("configure({\"bodies\":true})"));
    }
}
