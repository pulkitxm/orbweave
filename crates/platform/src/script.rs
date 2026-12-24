use std::fmt::Write;

pub const CHROME_HANDLER: &str = "chrome";
pub const AGENT_HANDLER: &str = "agent";
pub const AGENT_WORLD: &str = "agent";

pub fn js_string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn eval_body(js: &str) -> String {
    format!(
        "const __orbweaveValue = await (async () => {{\n{js}\n}})();\nreturn typeof __orbweaveValue === \"string\" ? __orbweaveValue : (JSON.stringify(__orbweaveValue) ?? \"null\");"
    )
}

pub fn chrome_receive(json: &str) -> String {
    format!(
        "(() => {{ const receiver = window.orbweave && window.orbweave.receive; if (typeof receiver === \"function\") {{ receiver.call(window.orbweave, JSON.parse({})); }} }})(); void 0;",
        js_string_literal(json)
    )
}

pub fn single_array_element(json: &str) -> Option<&str> {
    let inner = json.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    (!inner.is_empty()).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_literals_escape_quotes_controls_and_separators() {
        assert_eq!(js_string_literal("a\"b"), "\"a\\\"b\"");
        assert_eq!(js_string_literal("x\\y\n"), "\"x\\\\y\\n\"");
        assert_eq!(js_string_literal("\u{1}"), "\"\\u0001\"");
        assert_eq!(js_string_literal("</script>"), "\"\\u003c/script>\"");
        assert_eq!(js_string_literal("\u{2028}"), "\"\\u2028\"");
    }

    #[test]
    fn eval_body_awaits_and_serializes_non_strings() {
        let body = eval_body("return 1 + 1;");
        assert!(body.contains("await (async () => {\nreturn 1 + 1;\n})()"));
        assert!(body.contains("JSON.stringify(__orbweaveValue)"));
        assert!(body.ends_with("?? \"null\");"));
    }

    #[test]
    fn single_array_elements_are_unwrapped() {
        assert_eq!(single_array_element("[1]"), Some("1"));
        assert_eq!(single_array_element("[{\"a\":[1,2]}]"), Some("{\"a\":[1,2]}"));
        assert_eq!(single_array_element("[\"x\"]"), Some("\"x\""));
        assert_eq!(single_array_element("[]"), None);
        assert_eq!(single_array_element("1"), None);
    }

    #[test]
    fn chrome_receive_parses_an_escaped_literal() {
        let script = chrome_receive("{\"type\":\"toast\"}");
        assert!(script.contains("JSON.parse(\"{\\\"type\\\":\\\"toast\\\"}\")"));
        assert!(script.ends_with("void 0;"));
    }
}
