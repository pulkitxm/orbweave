pub(crate) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub(crate) fn failure_html(url: &str, message: &str) -> String {
    let site = url.split_once("://").map_or(url, |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(rest));
    let title = escape_markup(if site.is_empty() { url } else { site });
    let (url, message) = (escape_markup(url), escape_markup(message));
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"light dark\"><title>{title}</title>\
         <style>body{{font:15px/1.5 system-ui,sans-serif;max-width:34em;margin:18vh auto 0;padding:0 24px;overflow-wrap:anywhere}}\
         h1{{font-size:22px}}</style><h1>This page did not open</h1><p>{url}</p><p>{message}</p><p>Reload to try again.</p></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_carries_no_markup() {
        assert_eq!(escape_markup("a & <b>bold</b>"), "a &amp; &lt;b&gt;bold&lt;/b&gt;");
        assert_eq!(escape_markup("plain"), "plain");
    }

    #[test]
    fn a_failure_page_names_the_site_the_address_and_the_reason() {
        let page = failure_html("https://shop.test/a?b=<script>", "It is <closed>");
        assert!(page.contains("<title>shop.test</title>") && page.contains("<p>It is &lt;closed&gt;</p>"), "{page}");
        assert!(page.contains("<p>https://shop.test/a?b=&lt;script&gt;</p>") && !page.contains("<script>"), "{page}");
    }
}
