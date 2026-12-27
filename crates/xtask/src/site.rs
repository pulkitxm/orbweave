use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub const ORIGIN: &str = "https://orbweave.pulkit.page";
pub const REPO: &str = "https://github.com/pulkitxm/orbweave";
const TAGLINE: &str = "The tiny, agent-first browser with Spaces";
const TITLE_RANGE: std::ops::RangeInclusive<usize> = 18..=60;
const DESCRIPTION_RANGE: std::ops::RangeInclusive<usize> = 70..=160;
const ANALYTICS: [&str; 2] = ["https://static.cloudflareinsights.com", "https://cloudflareinsights.com"];
const SOCIAL_IMAGE: &str = "/og.png";
const SOCIAL_IMAGE_SIZE: (u32, u32) = (1200, 630);
const VAGUE_LINK_TEXTS: [&str; 10] =
    ["here", "click here", "this", "this page", "link", "more", "read more", "learn more", "see more", "details"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Home,
    Docs,
    Plain,
    NotFound,
}

#[derive(Debug, Clone)]
pub struct Heading {
    pub level: u8,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Page {
    pub key: String,
    pub url: String,
    pub title: String,
    pub search_title: Option<String>,
    pub description: String,
    pub modified: Option<String>,
    pub status: Option<String>,
    pub kind: Kind,
    pub source: String,
    pub file: String,
    pub body: String,
    pub headings: Vec<Heading>,
}

#[derive(Debug, Clone)]
pub struct Section {
    pub title: String,
    pub pages: Vec<String>,
}

pub struct Site {
    pub pages: Vec<Page>,
    pub sections: Vec<Section>,
    pub css: String,
    pub js: String,
    pub js_path: String,
}

pub fn key_for(relative: &Path) -> String {
    let text = relative.to_string_lossy().replace('\\', "/");
    let stem = text.strip_suffix(".html").unwrap_or(&text);
    if stem == "index" {
        return String::new();
    }
    stem.strip_suffix("/index").unwrap_or(stem).to_string()
}

pub fn url_for(key: &str) -> String {
    match key {
        "" => "/".into(),
        "404" => "/404.html".into(),
        k => format!("/{k}/"),
    }
}

fn kind_for(key: &str) -> Kind {
    match key {
        "" => Kind::Home,
        "404" => Kind::NotFound,
        k if k == "docs" || k.starts_with("docs/") => Kind::Docs,
        _ => Kind::Plain,
    }
}

pub fn parse_page(key: &str, src: &str) -> Result<Page, String> {
    let src = src.replace("\r\n", "\n");
    let (head, body) = src.split_once("\n---\n").ok_or_else(|| format!("{key}: missing front matter terminated by ---"))?;
    let mut meta = BTreeMap::new();
    for line in head.lines().filter(|l| !l.trim().is_empty()) {
        let (k, v) = line.split_once(':').ok_or_else(|| format!("{key}: bad front matter line `{line}`"))?;
        meta.insert(k.trim().to_string(), v.trim().to_string());
    }
    let title = meta.remove("title").ok_or_else(|| format!("{key}: missing title"))?;
    let description = meta.remove("description").ok_or_else(|| format!("{key}: missing description"))?;
    let search_title = meta.remove("search_title");
    let status = meta.remove("status");
    if let Some(extra) = meta.keys().next() {
        return Err(format!("{key}: unknown front matter key `{extra}`"));
    }
    let kind = kind_for(key);
    let (body, headings) = if kind == Kind::Home { (body.to_string(), Vec::new()) } else { anchor_headings(body) };
    Ok(Page {
        key: key.to_string(),
        url: url_for(key),
        title,
        search_title,
        description,
        modified: None,
        status,
        kind,
        file: format!("{}.html", if key.is_empty() { "index" } else { key }),
        source: src.split_once("\n---\n").map(|(_, b)| b.to_string()).unwrap_or_default(),
        body: label_callouts(&highlight_shell(&wrap_tables(&body))),
        headings,
    })
}

pub fn slugify(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

pub fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&rarr;", "->")
        .replace("&amp;", "&")
}

pub fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    collapse(&decode_entities(&out))
}

fn collapse(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" .", ".")
        .replace(" ,", ",")
        .replace(" :", ":")
        .replace("( ", "(")
        .replace(" )", ")")
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

pub fn anchor_headings(body: &str) -> (String, Vec<Heading>) {
    let mut out = String::with_capacity(body.len() + 512);
    let mut headings = Vec::new();
    let mut used = HashSet::new();
    let mut rest = body;
    loop {
        let next = ["<h2", "<h3"]
            .iter()
            .filter_map(|t| rest.find(t).map(|i| (i, *t)))
            .filter(|(i, _)| matches!(rest.as_bytes().get(i + 3), Some(b'>') | Some(b' ')))
            .min();
        let Some((start, tag)) = next else {
            out.push_str(rest);
            break;
        };
        let level = if tag == "<h2" { 2 } else { 3 };
        let Some(open_end) = rest[start..].find('>').map(|n| start + n) else {
            out.push_str(rest);
            break;
        };
        let close = format!("</h{level}>");
        let Some(close_at) = rest[open_end..].find(&close).map(|n| open_end + n) else {
            out.push_str(rest);
            break;
        };
        let open = &rest[start..open_end];
        let inner = &rest[open_end + 1..close_at];
        let text = strip_tags(inner);
        let mut id = attribute(open, "id").unwrap_or_else(|| slugify(&text));
        if id.is_empty() {
            id = "section".into();
        }
        let base = id.clone();
        let mut n = 2;
        while !used.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let class = attribute(open, "class").map(|c| format!(" class=\"{c}\"")).unwrap_or_default();
        out.push_str(&rest[..start]);
        let _ = write!(
            out,
            "<h{level} id=\"{id}\"{class}>{inner}<a class=\"anchor\" href=\"#{id}\" aria-label=\"Link to {}\">#</a></h{level}>",
            escape(&text)
        );
        headings.push(Heading { level, id, text });
        rest = &rest[close_at + close.len()..];
    }
    (out, headings)
}

fn highlight_shell(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 512);
    let mut rest = body;
    while let Some(start) = rest.find("<pre") {
        let Some(open_end) = rest[start..].find('>').map(|n| start + n + 1) else { break };
        let Some(close) = rest[open_end..].find("</pre>").map(|n| open_end + n) else { break };
        out.push_str(&rest[..open_end]);
        let inner = &rest[open_end..close];
        if attribute(&rest[start..open_end], "data-lang").as_deref() == Some("sh") {
            out.push_str(&inner.split('\n').map(shell_line).collect::<Vec<_>>().join("\n"));
        } else {
            out.push_str(inner);
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}

fn shell_line(line: &str) -> String {
    let (lead, text) = match line.strip_prefix("<code").and_then(|t| t.find('>').map(|n| n + 6)) {
        Some(n) => line.split_at(n),
        None => ("", line),
    };
    let (text, tail) = text.strip_suffix("</code>").map_or((text, ""), |t| (t, "</code>"));
    let body = if text.trim_start().starts_with('#') {
        format!("<span class=\"tok-c\">{text}</span>")
    } else if let Some(command) = text.strip_prefix("$ ") {
        format!("<span class=\"tok-p\">$ </span>{command}")
    } else {
        text.to_string()
    };
    format!("{lead}{body}{tail}")
}

fn label_callouts(body: &str) -> String {
    [("callout warn", "Warning"), ("callout tip", "Tip"), ("callout", "Note")].iter().fold(body.to_string(), |out, (class, label)| {
        out.replace(
            &format!("<div class=\"{class}\">"),
            &format!("<div class=\"{class}\" role=\"note\"><span class=\"vh\">{label}: </span>"),
        )
    })
}

fn wrap_tables(body: &str) -> String {
    body.replace("<table", "<div class=\"table\"><table").replace("</table>", "</table></div>")
}

pub fn to_text(html: &str) -> String {
    let mut s = html.to_string();
    for (from, to) in [
        ("<h2", "\n\n## <h2"),
        ("<h3", "\n\n### <h3"),
        ("<li", "\n- <li"),
        ("<p", "\n\n<p"),
        ("<tr", "\n<tr"),
        ("<td", " | <td"),
        ("<th", " | <th"),
        ("<pre", "\n\n```\n<pre"),
        ("</pre>", "</pre>\n```\n"),
        ("<br>", "\n"),
    ] {
        s = s.replace(from, to);
    }
    let mut out = String::new();
    let mut in_pre = false;
    for line in s.split('\n') {
        if line.trim() == "```" {
            in_pre = !in_pre;
            out.push_str("```\n");
            continue;
        }
        if in_pre {
            let mut plain = String::new();
            let mut in_tag = false;
            for c in line.chars() {
                match c {
                    '<' => in_tag = true,
                    '>' if in_tag => in_tag = false,
                    _ if !in_tag => plain.push(c),
                    _ => {}
                }
            }
            out.push_str(&decode_entities(&plain));
            out.push('\n');
        } else {
            let text = strip_tags(line);
            if !text.is_empty() || !out.ends_with("\n\n") {
                out.push_str(&text);
                out.push('\n');
            }
        }
    }
    out.trim().to_string()
}

pub fn load(root: &Path) -> Result<Site, Vec<String>> {
    let site = root.join("site");
    let mut problems = Vec::new();
    let mut pages = Vec::new();
    let mut files = Vec::new();
    collect_html(&site.join("pages"), &mut files);
    files.sort();
    let dates = commit_dates(root);
    for file in files {
        let relative = file.strip_prefix(site.join("pages")).unwrap_or(&file);
        let key = key_for(relative);
        match std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display())).and_then(|src| parse_page(&key, &src)) {
            Ok(mut page) => {
                page.file = relative.to_string_lossy().replace('\\', "/");
                page.modified = dates.get(&page.file).cloned();
                pages.push(page);
            }
            Err(e) => problems.push(e),
        }
    }
    let sections = match std::fs::read_to_string(site.join("nav.json")).map_err(|e| e.to_string()).and_then(|s| parse_nav(&s)) {
        Ok(s) => s,
        Err(e) => {
            problems.push(format!("site/nav.json: {e}"));
            Vec::new()
        }
    };
    let css = std::fs::read_to_string(site.join("assets/site.css")).unwrap_or_else(|e| {
        problems.push(format!("site/assets/site.css: {e}"));
        String::new()
    });
    let js = std::fs::read_to_string(site.join("assets/site.js")).unwrap_or_else(|e| {
        problems.push(format!("site/assets/site.js: {e}"));
        String::new()
    });
    if !problems.is_empty() {
        return Err(problems);
    }
    let hash = orbweave_sys::hash::hex(&orbweave_sys::sha256(js.as_bytes()));
    Ok(Site { pages, sections, css: minify_css(&css), js, js_path: format!("/assets/site.{}.js", &hash[..10]) })
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn commit_dates(root: &Path) -> HashMap<String, String> {
    let complete = git(root, &["rev-parse", "--is-shallow-repository"]).is_some_and(|answer| answer.trim() == "false");
    let log = if complete { git(root, &["log", "--format=date %cs", "--name-only", "--", "site/pages"]) } else { None };
    if log.is_none() {
        println!("site: no complete git history, so the pages carry no dates");
    }
    newest_dates(&log.unwrap_or_default())
}

pub fn newest_dates(log: &str) -> HashMap<String, String> {
    let mut dates = HashMap::new();
    let mut date = "";
    for line in log.lines() {
        if let Some(next) = line.strip_prefix("date ") {
            date = next;
        } else if let Some(file) = line.strip_prefix("site/pages/") {
            dates.entry(file.to_string()).or_insert_with(|| date.to_string());
        }
    }
    dates
}

fn collect_html(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_html(&path, out);
        } else if path.extension().is_some_and(|e| e == "html") {
            out.push(path);
        }
    }
}

pub fn parse_nav(src: &str) -> Result<Vec<Section>, String> {
    let value: Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
    let sections = value.as_array().ok_or("expected an array of sections")?;
    sections
        .iter()
        .map(|s| {
            let title = s["title"].as_str().ok_or("section without title")?.to_string();
            let pages = s["pages"]
                .as_array()
                .ok_or("section without pages")?
                .iter()
                .map(|p| p.as_str().map(str::to_owned).ok_or("page key must be a string"))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Section { title, pages })
        })
        .collect()
}

pub fn minify_css(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    for line in css.lines() {
        let line = line.trim();
        if !line.is_empty() {
            out.push_str(line);
        }
    }
    for (from, to) in [(": ", ":"), (" {", "{"), ("{ ", "{"), ("; ", ";"), (", ", ","), (";}", "}")] {
        out = out.replace(from, to);
    }
    out
}

pub fn validate(site: &Site) -> Vec<String> {
    let mut problems = Vec::new();
    let keys: HashSet<&str> = site.pages.iter().map(|p| p.key.as_str()).collect();
    let mut seen_titles = HashMap::new();
    let mut seen_descriptions = HashMap::new();
    for page in &site.pages {
        if page.kind == Kind::NotFound {
            continue;
        }
        let title = full_title(page);
        let t = title.chars().count();
        if !TITLE_RANGE.contains(&t) {
            problems.push(format!(
                "{}: the title `{title}` is {t} characters, keep it between {} and {}",
                page.key,
                TITLE_RANGE.start(),
                TITLE_RANGE.end()
            ));
        }
        let d = page.description.chars().count();
        if !DESCRIPTION_RANGE.contains(&d) {
            problems.push(format!(
                "{}: description is {d} characters, keep it between {} and {}",
                page.key,
                DESCRIPTION_RANGE.start(),
                DESCRIPTION_RANGE.end()
            ));
        }
        if let Some(other) = seen_titles.insert(title, page.key.clone()) {
            problems.push(format!("{}: title duplicates {other}", page.key));
        }
        if let Some(other) = seen_descriptions.insert(page.description.clone(), page.key.clone()) {
            problems.push(format!("{}: description duplicates {other}", page.key));
        }
        if page.kind != Kind::Home && page.body.contains("<h1") {
            problems.push(format!("{}: the layout renders the only h1, use h2 and h3", page.key));
        }
        if let Some(status) = &page.status
            && !matches!(status.as_str(), "planned" | "building" | "shipped")
        {
            problems.push(format!("{}: status must be planned, building or shipped", page.key));
        }
        if page.kind == Kind::Docs && !site.sections.iter().any(|s| s.pages.contains(&page.key)) {
            problems.push(format!("{}: docs page is not listed in site/nav.json", page.key));
        }
        for img in page.body.match_indices("<img").map(|(i, _)| &page.body[i..page.body[i..].find('>').map_or(page.body.len(), |n| i + n)])
        {
            for name in ["alt", "width", "height"] {
                if attribute(img, name).is_none() {
                    problems.push(format!("{}: image without {name}", page.key));
                }
            }
        }
    }
    for section in &site.sections {
        for key in &section.pages {
            if !keys.contains(key.as_str()) {
                problems.push(format!("site/nav.json: `{key}` has no page in site/pages"));
            }
        }
    }
    problems
}

fn heading_levels(html: &str) -> Vec<u8> {
    html.match_indices("<h")
        .filter_map(|(i, _)| match html.as_bytes().get(i + 2..i + 4) {
            Some([level @ b'1'..=b'6', b'>' | b' ']) => Some(level - b'0'),
            _ => None,
        })
        .collect()
}

pub fn check_headings(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (url, html) in rendered {
        let levels = heading_levels(html);
        let titles = levels.iter().filter(|l| **l == 1).count();
        if titles != 1 {
            problems.push(format!("{url}: {titles} h1 headings, expected exactly one"));
        }
        if levels.first().is_some_and(|l| *l != 1) {
            problems.push(format!("{url}: the first heading is not the h1"));
        }
        for pair in levels.windows(2).filter(|p| p[1] > p[0] + 1) {
            problems.push(format!("{url}: heading order jumps from h{} to h{}", pair[0], pair[1]));
        }
    }
    problems
}

fn docs_order(site: &Site) -> Vec<(&str, &Section)> {
    site.sections.iter().flat_map(|s| s.pages.iter().map(move |p| (p.as_str(), s))).collect()
}

fn page<'a>(site: &'a Site, key: &str) -> Option<&'a Page> {
    site.pages.iter().find(|p| p.key == key)
}

fn full_title(page: &Page) -> String {
    if let Some(title) = &page.search_title {
        return title.clone();
    }
    match page.kind {
        Kind::Docs => format!("{} · orbweave docs", page.title),
        _ => format!("{} · orbweave", page.title),
    }
}

fn json_ld(page: &Page) -> Value {
    let home = format!("{ORIGIN}/");
    let url = format!("{ORIGIN}{}", page.url);
    let image = format!("{ORIGIN}{SOCIAL_IMAGE}");
    let software_id = format!("{home}#software");
    let website = json!({ "@type": "WebSite", "@id": format!("{home}#website"), "name": "orbweave", "url": home, "description": TAGLINE });
    if page.kind == Kind::Home {
        return json!({
            "@context": "https://schema.org",
            "@graph": [
                {
                    "@type": "SoftwareApplication",
                    "@id": software_id,
                    "name": "orbweave",
                    "description": page.description,
                    "url": home,
                    "image": image,
                    "installUrl": format!("{ORIGIN}{}", INSTALL.1),
                    "applicationCategory": "BrowserApplication",
                    "operatingSystem": "macOS 26, Windows 11, Linux",
                    "license": "https://opensource.org/license/mit",
                    "isAccessibleForFree": true,
                    "offers": { "@type": "Offer", "price": "0", "priceCurrency": "USD" },
                    "sameAs": [REPO]
                },
                website,
                {
                    "@type": "SoftwareSourceCode",
                    "name": "orbweave",
                    "codeRepository": REPO,
                    "programmingLanguage": ["Rust", "JavaScript"],
                    "license": "https://opensource.org/license/mit"
                }
            ]
        });
    }
    let mut crumbs = vec![json!({ "@type": "ListItem", "position": 1, "name": "orbweave", "item": home })];
    if page.kind == Kind::Docs && page.key != "docs" {
        crumbs.push(json!({ "@type": "ListItem", "position": 2, "name": "Docs", "item": format!("{ORIGIN}/docs/") }));
    }
    crumbs.push(json!({ "@type": "ListItem", "position": crumbs.len() + 1, "name": page.title, "item": url }));
    let mut article = json!({
        "@type": if page.kind == Kind::Docs { "TechArticle" } else { "WebPage" },
        "headline": page.title,
        "description": page.description,
        "url": url,
        "image": image,
        "inLanguage": "en",
        "author": { "@type": "Organization", "name": "orbweave contributors", "url": REPO },
        "isPartOf": website,
        "about": { "@type": "Thing", "@id": software_id, "name": "orbweave", "url": home }
    });
    if let Some(date) = &page.modified {
        article["dateModified"] = json!(date);
    }
    let mut graph = vec![article, json!({ "@type": "BreadcrumbList", "itemListElement": crumbs })];
    let faq = faq_entries(&page.source);
    if !faq.is_empty() {
        graph.push(json!({
            "@type": "FAQPage",
            "mainEntity": faq.iter().map(|(q, a)| json!({ "@type": "Question", "name": q, "acceptedAnswer": { "@type": "Answer", "text": a } })).collect::<Vec<_>>()
        }));
    }
    json!({ "@context": "https://schema.org", "@graph": graph })
}

pub fn faq_entries(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<details") {
        let Some(end) = rest[start..].find("</details>").map(|n| start + n) else { break };
        let block = &rest[start..end];
        if let (Some(s), Some(e)) = (block.find("<summary>"), block.find("</summary>")) {
            let question = strip_tags(&block[s + 9..e]);
            let answer = strip_tags(&block[e + 10..]);
            if !question.is_empty() && !answer.is_empty() {
                out.push((question, answer));
            }
        }
        rest = &rest[end + 10..];
    }
    out
}

const LOGO: &str = r##"<svg class="logo" viewBox="0 0 32 32" aria-hidden="true" focusable="false"><defs><linearGradient id="lg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#9b8cff"/><stop offset=".5" stop-color="#f27fb2"/><stop offset="1" stop-color="#5fb4ff"/></linearGradient></defs><g fill="none" stroke="url(#lg)" stroke-width="1.6" stroke-linejoin="round"><path d="M16 2.5 25.5 6.5 29.5 16 25.5 25.5 16 29.5 6.5 25.5 2.5 16 6.5 6.5Z"/><path d="M16 8.5 21.3 10.7 23.5 16 21.3 21.3 16 23.5 10.7 21.3 8.5 16 10.7 10.7Z" opacity=".8"/><path d="M16 2.5V29.5M2.5 16H29.5M6.5 6.5 25.5 25.5M25.5 6.5 6.5 25.5" opacity=".55"/></g><circle cx="16" cy="16" r="2.6" fill="url(#lg)"/></svg>"##;

const ICON_SEARCH: &str = r#"<svg class="i" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M7 12A5 5 0 1 0 7 2a5 5 0 0 0 0 10ZM10.6 10.6 14 14"/></svg>"#;

const ICON_MENU: &str =
    r#"<svg class="i" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M2.5 4.5h11M2.5 8h11M2.5 11.5h11"/></svg>"#;

const ICON_THEMES: &str = r#"<svg class="i system" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><circle cx="8" cy="8" r="5.5"/><path d="M8 2.5a5.5 5.5 0 0 1 0 11Z" fill="currentColor"/></svg><svg class="i sun" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><circle cx="8" cy="8" r="2.75"/><path d="M8 1.5V3M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M3.4 12.6l1.1-1.1M11.5 4.5l1.1-1.1"/></svg><svg class="i moon" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M13.5 9.6A5.5 5.5 0 1 1 6.4 2.5a4.5 4.5 0 0 0 7.1 7.1Z"/></svg>"#;

pub const THEME_SCRIPT: &str =
    r#"try{var t=localStorage.getItem("orbweave-theme");if(t==="light"||t==="dark")document.documentElement.dataset.theme=t}catch(e){}"#;

const INSTALL: (&str, &str) = ("Install", "/docs/install/");

const MAIN_NAV: [(&str, &str); 5] =
    [("Docs", "/docs/"), ("Agents", "/docs/agents/"), ("Compare", "/compare/"), ("Benchmarks", "/benchmarks/"), ("Roadmap", "/roadmap/")];

fn nav_current(page: &Page, href: &str) -> &'static str {
    let section = match href {
        "/docs/" => page.kind == Kind::Docs && !page.key.starts_with("docs/agents"),
        "/docs/agents/" => page.key.starts_with("docs/agents"),
        _ => false,
    };
    if page.url == href {
        " aria-current=\"page\""
    } else if section {
        " aria-current=\"true\""
    } else {
        ""
    }
}

fn nav_links(page: &Page) -> String {
    let mut nav = String::new();
    for (label, href) in MAIN_NAV {
        let aria = nav_current(page, href);
        let _ = write!(nav, "<a href=\"{href}\"{aria}>{label}</a>");
    }
    nav
}

fn header(page: &Page) -> String {
    let nav = nav_links(page);
    let (install, install_href) = INSTALL;
    format!(
        r##"<a class="skip" href="#main">Skip to content</a><header class="top" data-top><div class="bar"><a class="brand" href="/" aria-label="orbweave home">{LOGO}<span>orbweave</span></a><nav class="mainnav" aria-label="Main">{nav}</nav><div class="tools"><button class="search" type="button" data-search aria-label="Search the docs" aria-keyshortcuts="/ Meta+K Control+K">{ICON_SEARCH}<span>Search</span><kbd>/</kbd></button><button class="icon theme" type="button" data-theme-toggle aria-label="Change appearance" title="Change appearance">{ICON_THEMES}</button><a class="btn primary get" href="{install_href}">{install}</a><button class="icon menu" type="button" data-menu aria-label="Open menu" aria-expanded="false" aria-controls="drawer" title="Open menu">{ICON_MENU}</button></div></div></header><div class="notice" role="note"><span class="dot" aria-hidden="true"></span><span>orbweave is in active development and not ready for daily use yet. These docs follow the current code, which can be ahead of the latest release.</span></div><div class="scrim" data-scrim></div>"##
    )
}

fn site_group(page: &Page) -> String {
    let mut links = String::new();
    for (label, href) in MAIN_NAV {
        let aria = nav_current(page, href);
        let _ = write!(links, "<li><a href=\"{href}\"{aria}>{label}</a></li>");
    }
    let (install, install_href) = INSTALL;
    format!(
        "<div class=\"group site\"><p class=\"group-title\">orbweave</p><ul>{links}</ul><a class=\"btn primary\" href=\"{install_href}\">{install}</a></div>"
    )
}

fn drawer(page: &Page) -> String {
    format!("<nav class=\"sidebar solo\" id=\"drawer\" aria-label=\"Menu\" data-sidebar>{}</nav>", site_group(page))
}

fn sidebar(site: &Site, page: &Page) -> String {
    let mut out = format!("<nav class=\"sidebar\" id=\"drawer\" aria-label=\"Documentation\" data-sidebar>{}", site_group(page));
    for section in &site.sections {
        let _ = write!(out, "<div class=\"group\"><p class=\"group-title\">{}</p><ul>", escape(&section.title));
        for key in &section.pages {
            let Some(p) = self::page(site, key) else { continue };
            let current = if p.key == page.key { " aria-current=\"page\"" } else { "" };
            let mark = match p.status.as_deref() {
                Some("building") => "<span class=\"mark building\" aria-hidden=\"true\"></span><span class=\"vh\">, in progress</span>",
                Some("shipped") => "<span class=\"mark shipped\" aria-hidden=\"true\"></span><span class=\"vh\">, shipped</span>",
                _ => "",
            };
            let _ = write!(out, "<li><a href=\"{}\"{current}><span class=\"label\">{}</span>{mark}</a></li>", p.url, escape(&p.title));
        }
        out.push_str("</ul></div>");
    }
    out.push_str("</nav>");
    out
}

fn toc(page: &Page) -> String {
    let items: Vec<&Heading> = page.headings.iter().collect();
    if items.len() < 2 {
        return "<aside class=\"toc\" aria-hidden=\"true\"></aside>".into();
    }
    let mut out = String::from(r#"<aside class="toc"><nav aria-label="On this page"><p class="toc-title">On this page</p><ul>"#);
    for h in items {
        let _ = write!(out, "<li class=\"l{}\"><a href=\"#{}\">{}</a></li>", h.level, h.id, escape(&h.text));
    }
    out.push_str("</ul></nav></aside>");
    out
}

fn status_badge(status: Option<&str>) -> String {
    match status {
        Some("planned") => r#"<span class="badge planned">Planned</span>"#.into(),
        Some("building") => r#"<span class="badge building">In progress</span>"#.into(),
        Some("shipped") => r#"<span class="badge shipped">Shipped</span>"#.into(),
        _ => String::new(),
    }
}

fn prev_next(site: &Site, page: &Page) -> String {
    let order = docs_order(site);
    let Some(i) = order.iter().position(|(k, _)| *k == page.key) else { return String::new() };
    let link = |idx: usize, label: &str, class: &str| {
        order.get(idx).and_then(|(k, _)| self::page(site, k)).map_or(String::new(), |p| {
            format!("<a class=\"{class}\" href=\"{}\" rel=\"{class}\"><span>{label}</span>{}</a>", p.url, escape(&p.title))
        })
    };
    let prev = if i > 0 { link(i - 1, "Previous", "prev") } else { String::new() };
    let next = link(i + 1, "Next", "next");
    format!("<nav class=\"pager\" aria-label=\"Pagination\">{prev}{next}</nav>")
}

fn footer(site: &Site) -> String {
    let mut docs = String::new();
    for section in site.sections.iter().take(4) {
        if let Some(p) = section.pages.first().and_then(|k| page(site, k)) {
            let _ = write!(docs, "<li><a href=\"{}\">{}</a></li>", p.url, escape(&section.title));
        }
    }
    format!(
        r#"<footer class="foot"><div class="foot-in"><div class="foot-brand"><a class="brand" href="/">orbweave</a><p>{TAGLINE}. Open source under the MIT license.</p></div><nav class="foot-links" aria-label="Footer"><div><p class="foot-title">Product</p><ul><li><a href="/docs/">Docs home</a></li><li><a href="/docs/agents/">For agents</a></li><li><a href="/compare/">Compare</a></li><li><a href="/move-from-arc/">Move from Arc</a></li><li><a href="/benchmarks/">Benchmarks</a></li><li><a href="/roadmap/">Roadmap</a></li><li><a href="/faq/">FAQ</a></li></ul></div><div><p class="foot-title">Docs</p><ul>{docs}</ul></div><div><p class="foot-title">Project</p><ul><li><a href="{REPO}" target="_blank" rel="noopener noreferrer">GitHub</a></li><li><a href="{REPO}/issues" target="_blank" rel="noopener noreferrer">Issues</a></li><li><a href="{REPO}/blob/main/LICENSE" target="_blank" rel="noopener noreferrer">MIT license</a></li><li><a href="/llms.txt">llms.txt</a></li></ul></div></nav></div><p class="legal">© 2026 orbweave contributors</p></footer>"#
    )
}

fn head(site: &Site, page: &Page) -> String {
    let title = escape(&full_title(page));
    let description = escape(&page.description);
    let canonical = format!("{ORIGIN}{}", page.url);
    let robots = if page.kind == Kind::NotFound { "noindex" } else { "index,follow,max-image-preview:large" };
    let og_type = if page.kind == Kind::Docs { "article" } else { "website" };
    let ld = match page.kind {
        Kind::NotFound => String::new(),
        _ => format!("<script type=\"application/ld+json\">{}</script>", json_ld(page).to_string().replace("</", "<\\/")),
    };
    let modified = match &page.modified {
        Some(date) if page.kind == Kind::Docs => format!("<meta property=\"article:modified_time\" content=\"{date}\">"),
        _ => String::new(),
    };
    let (image_width, image_height) = SOCIAL_IMAGE_SIZE;
    let canonical_tag = if page.kind == Kind::NotFound { String::new() } else { format!("<link rel=\"canonical\" href=\"{canonical}\">") };
    format!(
        r##"<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title><meta name="description" content="{description}"><meta name="robots" content="{robots}">{canonical_tag}<meta name="color-scheme" content="light dark"><meta name="theme-color" media="(prefers-color-scheme: light)" content="#ffffff"><meta name="theme-color" media="(prefers-color-scheme: dark)" content="#111113"><script>{THEME_SCRIPT}</script><link rel="icon" href="/favicon.svg" type="image/svg+xml"><link rel="icon" href="/favicon-32.png" sizes="32x32" type="image/png"><link rel="apple-touch-icon" href="/apple-touch-icon.png"><link rel="manifest" href="/site.webmanifest"><link rel="alternate" type="text/plain" href="/llms.txt" title="orbweave docs for language models"><meta property="og:type" content="{og_type}">{modified}<meta property="og:site_name" content="orbweave"><meta property="og:title" content="{title}"><meta property="og:description" content="{description}"><meta property="og:url" content="{canonical}"><meta property="og:image" content="{ORIGIN}{SOCIAL_IMAGE}"><meta property="og:image:width" content="{image_width}"><meta property="og:image:height" content="{image_height}"><meta property="og:image:alt" content="orbweave, the tiny agent-first browser with Spaces"><meta name="twitter:card" content="summary_large_image"><meta name="twitter:title" content="{title}"><meta name="twitter:description" content="{description}"><meta name="twitter:image" content="{ORIGIN}{SOCIAL_IMAGE}"><style>{css}</style>{ld}<script src="{js}" defer></script></head>"##,
        css = site.css,
        js = site.js_path,
    )
}

pub fn render(site: &Site, page: &Page) -> String {
    let main = match page.kind {
        Kind::Home => format!("{}<main id=\"main\" class=\"home\">{}</main>", drawer(page), page.body),
        Kind::NotFound => format!(
            "{}<main id=\"main\" class=\"lost\"><p class=\"eyebrow\">404</p><h1>{}</h1><p class=\"lead\">{}</p>{}</main>",
            drawer(page),
            escape(&page.title),
            escape(&page.description),
            page.body
        ),
        Kind::Docs | Kind::Plain => {
            let crumbs = if page.kind == Kind::Docs {
                let section = site.sections.iter().find(|s| s.pages.contains(&page.key)).map(|s| s.title.as_str()).unwrap_or("Docs");
                format!("<p class=\"eyebrow\"><a href=\"/docs/\">Docs</a><span aria-hidden=\"true\">/</span>{}</p>", escape(section))
            } else {
                String::new()
            };
            let edit = format!(
                "<p class=\"edit\"><a href=\"{REPO}/edit/main/site/pages/{}\" target=\"_blank\" rel=\"noopener noreferrer\">Edit this page on GitHub</a></p>",
                page.file
            );
            let pager = if page.kind == Kind::Docs { prev_next(site, page) } else { String::new() };
            let side = if page.kind == Kind::Docs { sidebar(site, page) } else { drawer(page) };
            let layout = if page.kind == Kind::Docs { "docs" } else { "plain" };
            format!(
                "<div class=\"layout {layout}\">{side}<main id=\"main\" class=\"article\"><div class=\"article-in\">{crumbs}<div class=\"title\"><h1>{}</h1>{}</div><p class=\"lead\">{}</p><div class=\"prose\">{}</div>{edit}{pager}</div></main>{}</div>",
                escape(&page.title),
                status_badge(page.status.as_deref()),
                escape(&page.description),
                page.body,
                toc(page)
            )
        }
    };
    format!(
        "<!doctype html><html lang=\"en\">{}<body>{}{main}{}<div class=\"palette\" data-palette hidden></div></body></html>\n",
        head(site, page),
        header(page),
        footer(site)
    )
}

pub fn sitemap(site: &Site) -> String {
    let mut out =
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    for page in site.pages.iter().filter(|p| p.kind != Kind::NotFound) {
        let priority = match page.kind {
            Kind::Home => "1.0",
            Kind::Plain => "0.8",
            _ if page.key == "docs" || page.key == "docs/agents" => "0.9",
            _ => "0.7",
        };
        let modified = page.modified.as_ref().map(|date| format!("<lastmod>{date}</lastmod>")).unwrap_or_default();
        let _ = writeln!(out, "  <url><loc>{ORIGIN}{}</loc>{modified}<priority>{priority}</priority></url>", page.url);
    }
    out.push_str("</urlset>\n");
    out
}

pub fn robots() -> String {
    format!("User-agent: *\nAllow: /\n\nSitemap: {ORIGIN}/sitemap.xml\n")
}

pub fn llms(site: &Site) -> String {
    let mut out = format!(
        "# orbweave\n\n> {TAGLINE}. A Rust browser on the operating system's own web engine (WebKit, WebView2, WebKitGTK) where every action a person can take is also a CLI command, an MCP tool and a documented skill for agents. In active development.\n\nFull text of every page: {ORIGIN}/llms-full.txt\nSource: {REPO}\n"
    );
    let home_plain: Vec<&Page> = site.pages.iter().filter(|p| p.kind == Kind::Plain).collect();
    for section in &site.sections {
        let _ = write!(out, "\n## {}\n\n", section.title);
        for key in &section.pages {
            if let Some(p) = page(site, key) {
                let _ = writeln!(out, "- [{}]({ORIGIN}{}): {}", p.title, p.url, p.description);
            }
        }
    }
    out.push_str("\n## More\n\n");
    for p in home_plain {
        let _ = writeln!(out, "- [{}]({ORIGIN}{}): {}", p.title, p.url, p.description);
    }
    out
}

pub fn llms_full(site: &Site) -> String {
    let mut out = format!("# orbweave documentation\n\n{TAGLINE}. Source: {REPO}\n");
    let order: Vec<&str> = docs_order(site).into_iter().map(|(k, _)| k).collect();
    let rest = site.pages.iter().filter(|p| p.kind == Kind::Plain).map(|p| p.key.as_str());
    for key in order.into_iter().chain(rest) {
        if let Some(p) = page(site, key) {
            let _ = write!(out, "\n\n---\n\n# {}\n\nURL: {ORIGIN}{}\n\n{}\n\n{}\n", p.title, p.url, p.description, to_text(&p.source));
        }
    }
    out
}

pub fn search_index(site: &Site) -> String {
    let entries: Vec<Value> = site
        .pages
        .iter()
        .filter(|p| p.kind != Kind::NotFound)
        .map(|p| {
            let section = site.sections.iter().find(|s| s.pages.contains(&p.key)).map_or("", |s| s.title.as_str());
            let text: String = strip_tags(&p.source).chars().take(1600).collect();
            json!({
                "t": p.title,
                "u": p.url,
                "s": section,
                "d": p.description,
                "h": p.headings.iter().map(|h| json!([h.text, h.id])).collect::<Vec<_>>(),
                "x": text,
            })
        })
        .collect();
    serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into())
}

pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn theme_script_hash() -> String {
    format!("sha256-{}", base64(&orbweave_sys::sha256(THEME_SCRIPT.as_bytes())))
}

pub fn headers() -> String {
    "/*\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  X-Frame-Options: DENY\n  Cross-Origin-Opener-Policy: same-origin\n  Permissions-Policy: camera=(), microphone=(), geolocation=(), interest-cohort=()\n  Strict-Transport-Security: max-age=63072000; includeSubDomains; preload\n  Content-Security-Policy: default-src 'self'; script-src 'self' '{theme}' https://static.cloudflareinsights.com; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' https://cloudflareinsights.com; font-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; upgrade-insecure-requests\n\n/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n\n/*.png\n  Cache-Control: public, max-age=604800\n\n/*.svg\n  Cache-Control: public, max-age=604800\n\n/search.json\n  Cache-Control: public, max-age=300\n  X-Robots-Tag: noindex\n\n/llms-full.txt\n  X-Robots-Tag: noindex\n\n/*.txt\n  Content-Type: text/plain; charset=utf-8\n  Cache-Control: public, max-age=300\n".replace("{theme}", &theme_script_hash())
}

fn attribute_values<'a>(html: &'a str, needle: &'a str) -> impl Iterator<Item = &'a str> {
    html.match_indices(needle).filter_map(move |(i, _)| html[i + needle.len()..].split('"').next())
}

pub fn check_links(files: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    let mut ids: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (url, html) in files {
        let set = ids.entry(url).or_default();
        for id in attribute_values(html, " id=\"") {
            if !set.insert(id) {
                problems.push(format!("{url}: duplicate id `{id}`"));
            }
        }
    }
    for (url, html) in files {
        for link in attribute_values(html, " href=\"").chain(attribute_values(html, " src=\"")) {
            let href = match link.strip_prefix(ORIGIN) {
                Some("") => "/",
                Some(local) => local,
                None => link,
            };
            if href.starts_with("http") || href.starts_with("mailto:") || href.starts_with("//") {
                continue;
            }
            let (path, fragment) = href.split_once('#').map_or((href, None), |(p, f)| (p, Some(f)));
            let target = if path.is_empty() { url.as_str() } else { path };
            if !target.starts_with('/') {
                problems.push(format!("{url}: relative link `{link}`, use a root-relative path"));
                continue;
            }
            let Some(anchors) = ids.get(target) else {
                let slash_missing = !target.ends_with('/') && ids.contains_key(format!("{target}/").as_str());
                let problem = if slash_missing { "is missing its trailing slash" } else { "is broken" };
                problems.push(format!("{url}: link `{link}` {problem}"));
                continue;
            };
            if fragment.is_some_and(|f| !f.is_empty() && !anchors.contains(f)) {
                problems.push(format!("{url}: link `{link}` points at a missing anchor"));
            }
        }
    }
    problems
}

pub fn check_repo_links(root: &Path, files: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (url, html) in files {
        for link in attribute_values(html, " href=\"") {
            let Some(rest) = link.strip_prefix(REPO) else { continue };
            let file = ["/blob/main/", "/tree/main/", "/edit/main/"].iter().find_map(|prefix| rest.strip_prefix(prefix));
            if let Some(file) = file.and_then(|f| f.split('#').next())
                && !root.join(file).exists()
            {
                problems.push(format!("{url}: link `{link}` points at a file that is not in the repository"));
            }
        }
    }
    problems
}

fn tags<'a>(html: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let starts: Vec<usize> =
        html.match_indices(&open).map(|(i, _)| i).filter(|i| matches!(html.as_bytes().get(i + open.len()), Some(b' ' | b'>'))).collect();
    starts.into_iter().filter_map(move |start| {
        let (tag, rest) = html[start..].split_once('>')?;
        Some((tag, rest.split(&close).next().unwrap_or_default()))
    })
}

fn meta_values(html: &str, name: &str) -> Vec<String> {
    tags(html, "meta")
        .filter(|(tag, _)| attribute(tag, "name").or_else(|| attribute(tag, "property")).as_deref() == Some(name))
        .filter_map(|(tag, _)| attribute(tag, "content"))
        .collect()
}

pub fn check_metadata(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (url, html) in rendered {
        let address = format!("{ORIGIN}{url}");
        let hidden = meta_values(html, "robots").iter().any(|robots| robots.contains("noindex"));
        let canonical: Vec<String> = tags(html, "link")
            .filter(|(tag, _)| attribute(tag, "rel").as_deref() == Some("canonical"))
            .filter_map(|(tag, _)| attribute(tag, "href"))
            .collect();
        let expected = if hidden { Vec::new() } else { vec![address.clone()] };
        if canonical != expected {
            problems.push(format!("{url}: canonical is {canonical:?}, expected {expected:?}"));
        }
        let head = html.split("</head>").next().unwrap_or_default();
        if head.matches("<title>").count() != 1 {
            problems.push(format!("{url}: expected exactly one title"));
        }
        for name in [
            "description",
            "robots",
            "og:type",
            "og:title",
            "og:description",
            "og:url",
            "og:image",
            "og:image:width",
            "og:image:height",
            "og:image:alt",
            "twitter:card",
            "twitter:image",
        ] {
            let values = meta_values(head, name);
            if values.len() != 1 || values[0].trim().is_empty() {
                problems.push(format!("{url}: expected exactly one {name} with a value"));
            }
        }
        if meta_values(head, "og:url").first() != Some(&address) {
            problems.push(format!("{url}: og:url is not the address of the page"));
        }
    }
    problems
}

pub fn check_loading(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (url, html) in rendered {
        for (tag, inner) in tags(html, "script") {
            match attribute(tag, "src") {
                Some(src) if !src.starts_with('/') || src.starts_with("//") => {
                    problems.push(format!("{url}: script `{src}` comes from another site"));
                }
                Some(src) if !tag.contains(" defer") && !tag.contains(" async") => {
                    problems.push(format!("{url}: script `{src}` blocks rendering, add defer"));
                }
                None if attribute(tag, "type").as_deref() != Some("application/ld+json") && inner != THEME_SCRIPT => {
                    problems.push(format!("{url}: an inline script is not allowed by the Content-Security-Policy"));
                }
                _ => {}
            }
        }
        for (tag, _) in tags(html, "link") {
            let rel = attribute(tag, "rel").unwrap_or_default();
            if rel == "stylesheet" {
                problems.push(format!("{url}: a linked stylesheet blocks rendering"));
            }
            if rel != "canonical" && attribute(tag, "href").is_none_or(|href| !href.starts_with('/') || href.starts_with("//")) {
                problems.push(format!("{url}: the {rel} link leaves the site"));
            }
        }
        for name in ["img", "iframe", "video", "audio", "source"] {
            for src in tags(html, name).filter_map(|(tag, _)| attribute(tag, "src")) {
                if !src.starts_with("data:") && (!src.starts_with('/') || src.starts_with("//")) {
                    problems.push(format!("{url}: {name} `{src}` comes from another site"));
                }
            }
        }
        if tags(html, "style").any(|(_, css)| css.contains("@import") || css.contains("url(http") || css.contains("url(\"http")) {
            problems.push(format!("{url}: the style loads something from another site"));
        }
    }
    problems
}

pub fn check_link_texts(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (url, html) in rendered {
        for (tag, inner) in tags(html, "a") {
            let text = attribute(tag, "aria-label").unwrap_or_else(|| strip_tags(inner)).to_lowercase();
            if text.is_empty() || VAGUE_LINK_TEXTS.contains(&text.trim_end_matches('.')) {
                let href = attribute(tag, "href").unwrap_or_default();
                problems.push(format!("{url}: the text `{text}` of the link to `{href}` does not say where it leads"));
            }
        }
    }
    problems
}

pub fn check_policy(headers: &str) -> Vec<String> {
    let policy = headers.lines().find_map(|line| line.trim().strip_prefix("Content-Security-Policy: ")).unwrap_or_default();
    if policy.is_empty() {
        return vec!["_headers: no Content-Security-Policy".into()];
    }
    policy
        .split([' ', ';'])
        .filter(|source| !ANALYTICS.contains(source))
        .filter(|source| source.contains('.') || source.contains('*') || source.ends_with("https:") || source.ends_with("http:"))
        .map(|source| format!("_headers: the Content-Security-Policy allows `{source}`, which is another site"))
        .collect()
}

pub fn check_secure_links(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let insecure =
        |html: &str| tags(html, "a").filter_map(|(tag, _)| attribute(tag, "href")).filter(|href| href.starts_with("http://")).collect();
    rendered
        .iter()
        .flat_map(|(url, html)| {
            let links: Vec<String> = insecure(html);
            links.into_iter().map(move |link| format!("{url}: link `{link}` is not https"))
        })
        .collect()
}

pub fn check_repeated_questions(site: &Site) -> Vec<String> {
    let mut asked: HashMap<String, &str> = HashMap::new();
    let mut problems = Vec::new();
    for page in &site.pages {
        for (question, _) in faq_entries(&page.source) {
            if let Some(other) = asked.insert(question.clone(), &page.key) {
                problems.push(format!("{}: the question `{question}` is also on {other}", page.key));
            }
        }
    }
    problems
}

pub fn check_table_headers(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let unnamed = |html: &str| tags(html, "th").filter(|(_, inner)| strip_tags(inner).trim().is_empty()).count();
    rendered
        .iter()
        .filter(|(_, html)| unnamed(html) > 0)
        .map(|(url, html)| format!("{url}: {} table headers have no text", unnamed(html)))
        .collect()
}

pub fn check_structured_data(rendered: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (url, html) in rendered.iter().filter(|(url, _)| *url != "/404.html") {
        let mut report = |problem: &str| problems.push(format!("{url}: structured data: {problem}"));
        let blocks: Vec<&str> =
            tags(html, "script").filter(|(tag, _)| tag.contains("application/ld+json")).map(|(_, inner)| inner).collect();
        let [block] = blocks[..] else {
            report("expected exactly one block");
            continue;
        };
        let Ok(data) = serde_json::from_str::<Value>(block) else {
            report("not valid JSON");
            continue;
        };
        let nodes = data["@graph"].as_array().map(Vec::as_slice).unwrap_or_default();
        let find = |kind: &str| nodes.iter().find(|node| node["@type"] == kind);
        if url == "/" {
            if find("SoftwareApplication").is_none_or(|app| app["name"].as_str().is_none() || app["offers"]["price"].as_str().is_none()) {
                report("the home page needs a SoftwareApplication with a name and a price");
            }
            continue;
        }
        let crumbs = find("BreadcrumbList").and_then(|list| list["itemListElement"].as_array()).map(Vec::as_slice).unwrap_or_default();
        if crumbs.len() < 2 || crumbs.last().is_none_or(|last| last["item"] != format!("{ORIGIN}{url}")) {
            report("the breadcrumbs do not end at the page");
        }
        for (i, crumb) in crumbs.iter().enumerate() {
            let known = crumb["item"].as_str().and_then(|item| item.strip_prefix(ORIGIN)).is_some_and(|path| rendered.contains_key(path));
            if crumb["position"] != i + 1 || !known {
                report("a breadcrumb has a wrong position or leads nowhere");
            }
        }
        let questions = find("FAQPage").and_then(|faq| faq["mainEntity"].as_array()).map(Vec::as_slice).unwrap_or_default();
        if questions.len() != tags(html, "details").count() {
            report("a details block has no question or no answer");
        }
        for question in questions.iter().filter_map(|q| q["name"].as_str()).filter(|name| !name.ends_with('?')) {
            report(&format!("`{question}` is not a question"));
        }
    }
    problems
}

pub fn check_reachable(site: &Site) -> Vec<String> {
    let linked = |target: &Page| {
        let link = format!("href=\"{}", target.url);
        site.pages
            .iter()
            .filter(|page| page.key != target.key)
            .any(|page| page.body.match_indices(&link).any(|(i, _)| matches!(page.body.as_bytes().get(i + link.len()), Some(b'"' | b'#'))))
    };
    site.pages
        .iter()
        .filter(|page| !matches!(page.kind, Kind::Home | Kind::NotFound) && !linked(page))
        .map(|page| format!("{}: no other page links to it in its text", page.key))
        .collect()
}

pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")?;
    let number = |at: usize| header.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
    Some((number(0)?, number(4)?))
}

fn check_social_image(root: &Path) -> Option<String> {
    let bytes = std::fs::read(root.join("site/static").join(SOCIAL_IMAGE.trim_start_matches('/'))).unwrap_or_default();
    let (width, height) = SOCIAL_IMAGE_SIZE;
    (png_size(&bytes) != Some(SOCIAL_IMAGE_SIZE)).then(|| format!("{SOCIAL_IMAGE}: expected a PNG of {width} by {height} pixels"))
}

fn static_files(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            static_files(&path, base, out);
        } else if let Ok(rel) = path.strip_prefix(base) {
            out.push((format!("/{}", rel.to_string_lossy().replace('\\', "/")), path.clone()));
        }
    }
}

pub fn build(root: &Path, out_dir: &Path) -> Vec<String> {
    let site = match load(root) {
        Ok(s) => s,
        Err(p) => return p,
    };
    let mut problems = validate(&site);
    if !problems.is_empty() {
        return problems;
    }
    let mut rendered: BTreeMap<String, String> = BTreeMap::new();
    for page in &site.pages {
        rendered.insert(page.url.clone(), render(&site, page));
    }
    let mut statics = Vec::new();
    static_files(&root.join("site/static"), &root.join("site/static"), &mut statics);
    let mut linkable = rendered.clone();
    for (url, _) in &statics {
        linkable.insert(url.clone(), String::new());
    }
    for extra in ["/llms.txt", "/llms-full.txt", "/sitemap.xml", "/robots.txt", "/search.json", &site.js_path] {
        linkable.insert(extra.to_string(), String::new());
    }
    problems.extend(check_headings(&rendered));
    problems.extend(check_metadata(&rendered));
    problems.extend(check_loading(&rendered));
    problems.extend(check_link_texts(&rendered));
    problems.extend(check_secure_links(&rendered));
    problems.extend(check_policy(&headers()));
    problems.extend(check_repeated_questions(&site));
    problems.extend(check_table_headers(&rendered));
    problems.extend(check_structured_data(&rendered));
    problems.extend(check_reachable(&site));
    problems.extend(check_social_image(root));
    let mut link_problems = check_links(&linkable);
    link_problems.extend(check_repo_links(root, &rendered));
    if std::env::var_os("ORBWEAVE_SITE_DRAFT").is_some() {
        for p in &link_problems {
            eprintln!("warning: {p}");
        }
    } else {
        problems.extend(link_problems);
    }
    if !problems.is_empty() {
        return problems;
    }
    let _ = std::fs::remove_dir_all(out_dir);
    let mut write_errors = Vec::new();
    let mut write = |url: &str, bytes: &[u8]| {
        let rel = if url.ends_with('/') { format!("{url}index.html") } else { url.to_string() };
        let path = out_dir.join(rel.trim_start_matches('/'));
        if let Some(parent) = path.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            problems.push(format!("{}: {e}", parent.display()));
            return;
        }
        if let Err(e) = std::fs::write(&path, bytes) {
            problems.push(format!("{}: {e}", path.display()));
        }
    };
    for (url, html) in &rendered {
        write(url, html.as_bytes());
    }
    for (url, path) in &statics {
        match std::fs::read(path) {
            Ok(bytes) => write(url, &bytes),
            Err(e) => write_errors.push(format!("{}: {e}", path.display())),
        }
    }
    write(&site.js_path, site.js.as_bytes());
    write("/sitemap.xml", sitemap(&site).as_bytes());
    write("/robots.txt", robots().as_bytes());
    write("/llms.txt", llms(&site).as_bytes());
    write("/llms-full.txt", llms_full(&site).as_bytes());
    write("/search.json", search_index(&site).as_bytes());
    write("/_headers", headers().as_bytes());
    problems.extend(write_errors);
    if problems.is_empty() {
        println!("site: {} pages, {} static files written to {}", rendered.len(), statics.len(), out_dir.display());
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_src(title: &str, body: &str) -> String {
        format!(
            "title: {title}\ndescription: A description that is long enough to satisfy the search engine snippet length rule.\n---\n{body}"
        )
    }

    #[test]
    fn keys_and_urls() {
        assert_eq!(key_for(Path::new("index.html")), "");
        assert_eq!(key_for(Path::new("docs/index.html")), "docs");
        assert_eq!(key_for(Path::new("docs/agents/mcp.html")), "docs/agents/mcp");
        assert_eq!(url_for(""), "/");
        assert_eq!(url_for("docs/spaces"), "/docs/spaces/");
        assert_eq!(url_for("404"), "/404.html");
    }

    #[test]
    fn front_matter_is_parsed_and_validated() {
        let page = parse_page("docs/x", &page_src("Spaces", "<p>Hi</p>")).unwrap();
        assert_eq!(page.title, "Spaces");
        assert_eq!(page.kind, Kind::Docs);
        assert!(parse_page("x", "title: a\n---\n").is_err());
        assert!(parse_page("x", "title: a\ndescription: b\nbogus: c\n---\n").is_err());
    }

    #[test]
    fn headings_get_unique_ids_and_anchors() {
        let (html, hs) =
            anchor_headings("<h2>Set up &amp; go</h2><p>x</p><h3>Set up &amp; go</h3><h2 id=\"custom\">Other</h2><h4>skip</h4>");
        assert_eq!(hs.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["set-up-go", "set-up-go-2", "custom"]);
        assert_eq!(hs[0].text, "Set up & go");
        assert!(html.contains("<h2 id=\"set-up-go\">Set up &amp; go<a class=\"anchor\" href=\"#set-up-go\""));
        assert!(html.contains("<h4>skip</h4>"));
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("MCP: tools & resources"), "mcp-tools-resources");
        assert_eq!(slugify("  Hello  "), "hello");
    }

    #[test]
    fn text_conversion_keeps_code_and_lists() {
        let text = to_text(
            "<h2>Install</h2><p>Run <code>x</code>.</p><pre><code>brew install a\n&lt;b&gt;</code></pre><ul><li>One</li><li>Two</li></ul>",
        );
        assert!(text.contains("## Install"));
        assert!(text.contains("```\nbrew install a\n<b>\n```"));
        assert!(text.contains("- One"));
    }

    #[test]
    fn faq_is_extracted() {
        let faq =
            faq_entries("<details><summary>Is it free?</summary><p>Yes, <b>MIT</b>.</p></details><details><summary></summary></details>");
        assert_eq!(faq, vec![("Is it free?".to_string(), "Yes, MIT.".to_string())]);
    }

    #[test]
    fn link_checker_finds_problems() {
        let mut files = BTreeMap::new();
        files.insert("/".to_string(), "<a href=\"/docs/\">a</a><a href=\"/docs/#ok\">b</a><a href=\"/docs/#nope\">c</a><a href=\"/missing/\">d</a><a href=\"/docs\">e</a><a href=\"x/\">f</a><a href=\"https://e.com\">g</a>".to_string());
        files.insert("/docs/".to_string(), "<h2 id=\"ok\">x</h2>".to_string());
        let problems = check_links(&files);
        assert_eq!(problems.len(), 4, "{problems:?}");
    }

    #[test]
    fn link_checker_covers_images_own_addresses_and_duplicate_ids() {
        let mut files = BTreeMap::new();
        files.insert("/og.png".to_string(), String::new());
        files.insert(
            "/".to_string(),
            format!(
                "<img src=\"/og.png\"><img src=\"/gone.png\"><a href=\"{ORIGIN}\">a</a><a href=\"{ORIGIN}/gone/\">b</a><i id=\"x\"></i><i id=\"x\"></i>"
            ),
        );
        let problems = check_links(&files);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("duplicate id `x`")));
        assert!(problems.iter().any(|p| p.contains("/gone.png")));
        assert!(problems.iter().any(|p| p.contains("/gone/")));
    }

    #[test]
    fn repository_links_must_name_a_file() {
        let mut files = BTreeMap::new();
        files.insert(
            "/".to_string(),
            format!(
                "<a href=\"{REPO}/blob/main/LICENSE\">a</a><a href=\"{REPO}/blob/main/missing.md#x\">b</a><a href=\"{REPO}/issues\">c</a>"
            ),
        );
        let problems = check_repo_links(&crate::workspace_root(), &files);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("missing.md"));
    }

    #[test]
    fn heading_order_is_checked() {
        let check = |html: &str| check_headings(&BTreeMap::from([("/".to_string(), html.to_string())]));
        assert!(check("<header></header><h1>a</h1><h2 id=\"b\">b</h2><h3>c</h3><h2>d</h2><hr>").is_empty());
        assert_eq!(check("<h1>a</h1><h3>b</h3>").len(), 1);
        assert_eq!(check("<h2>a</h2>").len(), 2);
        assert_eq!(check("<h1>a</h1><h1>b</h1>").len(), 1);
    }

    fn sample(key: &str, body: &str) -> Page {
        parse_page(key, &page_src("A page with a title of a good length", body)).unwrap()
    }

    fn sample_site(pages: Vec<Page>) -> Site {
        Site { pages, sections: vec![], css: "a{}".into(), js: String::new(), js_path: "/assets/site.x.js".into() }
    }

    fn rendered(pages: Vec<Page>) -> BTreeMap<String, String> {
        let site = sample_site(pages);
        site.pages.iter().map(|page| (page.url.clone(), render(&site, page))).collect()
    }

    fn broken(from: &str, to: &str, check: fn(&BTreeMap<String, String>) -> Vec<String>) -> Vec<String> {
        let details = "<details><summary>Is it free?</summary><p>Yes.</p></details>";
        let mut files = rendered(vec![sample("", "<h1>orbweave</h1>"), sample("compare", details)]);
        assert_eq!(check(&files), Vec::<String>::new());
        let page = files.get_mut("/compare/").unwrap();
        assert!(page.contains(from), "missing {from}");
        *page = page.replace(from, to);
        check(&files)
    }

    #[test]
    fn metadata_is_checked() {
        let problems = |from: &str, to: &str| broken(from, to, check_metadata);
        assert_eq!(problems("rel=\"canonical\" href=\"https://orbweave.pulkit.page/compare/\"", "rel=\"canonical\" href=\"/\"").len(), 1);
        assert_eq!(problems("property=\"og:image\"", "property=\"og:other\"").len(), 1);
        assert_eq!(
            problems("property=\"og:url\" content=\"https://orbweave.pulkit.page/compare/\"", "property=\"og:url\" content=\"/\"").len(),
            1
        );
        assert_eq!(problems("</title>", "</title><title>b</title>").len(), 1);
        assert_eq!(problems("name=\"twitter:card\" content=\"summary_large_image\"", "name=\"twitter:card\" content=\"\"").len(), 1);
    }

    #[test]
    fn pages_load_nothing_that_blocks_or_leaves_the_site() {
        for html in [
            "<script src=\"/a.js\"></script>",
            "<script src=\"https://e.com/a.js\" defer></script>",
            "<script>alert(1)</script>",
            "<link rel=\"stylesheet\" href=\"/a.css\">",
            "<link rel=\"preload\" href=\"https://e.com/a\">",
            "<img src=\"https://e.com/a.png\">",
            "<iframe src=\"//e.com/\"></iframe>",
            "<style>a{background:url(https://e.com/a.png)}</style>",
        ] {
            assert_eq!(broken("</main>", html, check_loading).len(), 1, "{html}");
        }
        assert!(broken("</main>", "<img src=\"/a.png\"><script src=\"/a.js\" defer></script>", check_loading).is_empty());
    }

    #[test]
    fn link_texts_say_where_they_lead() {
        for html in ["<a href=\"/\">Here</a>", "<a href=\"/\"><b>Read more</b></a>", "<a href=\"/\"></a>"] {
            assert_eq!(broken("</main>", html, check_link_texts).len(), 1, "{html}");
        }
        assert!(broken("</main>", "<a href=\"/\" aria-label=\"Home page\"><svg></svg></a>", check_link_texts).is_empty());
    }

    #[test]
    fn links_to_other_sites_use_https() {
        assert_eq!(broken("</main>", "<a href=\"http://e.com/\">Example</a>", check_secure_links).len(), 1);
        assert!(broken("</main>", "<a href=\"https://e.com/\">Example</a>", check_secure_links).is_empty());
    }

    #[test]
    fn the_policy_allows_no_other_site_than_the_analytics() {
        assert!(check_policy(&headers()).is_empty());
        for source in ["https://e.com", "e.com", "*", "https:"] {
            assert_eq!(check_policy(&headers().replace("script-src 'self'", &format!("script-src 'self' {source}"))).len(), 1, "{source}");
        }
        assert_eq!(check_policy("/*\n").len(), 1);
    }

    #[test]
    fn hashed_files_are_kept_and_raw_text_stays_out_of_search() {
        let all = headers();
        assert!(all.contains("/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n"));
        for path in ["/search.json", "/llms-full.txt"] {
            let rules = all.split("\n\n").find(|block| block.starts_with(path)).unwrap();
            assert!(rules.contains("X-Robots-Tag: noindex"), "{path}");
        }
    }

    #[test]
    fn a_question_is_answered_on_one_page() {
        let ask = |key: &str, question: &str| sample(key, &format!("<details><summary>{question}</summary><p>Yes.</p></details>"));
        assert!(check_repeated_questions(&sample_site(vec![ask("faq", "Is it free?"), ask("compare", "Is it small?")])).is_empty());
        assert_eq!(check_repeated_questions(&sample_site(vec![ask("faq", "Is it free?"), ask("compare", "Is it free?")])).len(), 1);
    }

    #[test]
    fn table_headers_have_a_text() {
        assert_eq!(broken("</main>", "<table><tr><th></th><th>Linux</th></tr></table>", check_table_headers).len(), 1);
        assert!(broken("</main>", "<table><tr><th>System</th></tr></table>", check_table_headers).is_empty());
    }

    #[test]
    fn structured_data_is_checked() {
        let problems = |from: &str, to: &str| broken(from, to, check_structured_data);
        assert_eq!(problems("{\"@context\"", "\"@context\"").len(), 1);
        assert_eq!(problems("application/ld+json", "text/plain").len(), 1);
        assert_eq!(problems("</main>", "<details></details></main>").len(), 1);
        assert_eq!(problems("\"name\":\"Is it free?\"", "\"name\":\"Free\"").len(), 1);
        assert_eq!(problems("\"position\":2", "\"position\":3").len(), 1);
        assert_eq!(problems("\"item\":\"https://orbweave.pulkit.page/compare/\"", "\"item\":\"https://orbweave.pulkit.page/x/\"").len(), 2);
    }

    #[test]
    fn every_page_needs_a_link_from_another_page() {
        let pages = |body: &str| sample_site(vec![sample("", body), sample("compare", "<a href=\"/compare/\">Compare</a>")]);
        assert!(check_reachable(&pages("<a href=\"/compare/#a\">Compare</a>")).is_empty());
        assert_eq!(check_reachable(&pages("<a href=\"/compare/x/\">Compare</a>")).len(), 1);
    }

    #[test]
    fn dates_come_from_the_newest_commit_of_a_page() {
        let dates =
            newest_dates("date 2026-12-26\n\nsite/pages/faq.html\ndate 2026-12-24\n\nsite/pages/docs/a.html\nsite/pages/faq.html\n");
        assert_eq!(dates["faq.html"], "2026-12-26");
        assert_eq!(dates["docs/a.html"], "2026-12-24");
        let mut page = sample("docs/a", "<p>x</p>");
        page.modified = Some("2026-12-24".into());
        let site = sample_site(vec![page, sample("faq", "<p>x</p>")]);
        let map = sitemap(&site);
        assert!(map.contains("<loc>https://orbweave.pulkit.page/docs/a/</loc><lastmod>2026-12-24</lastmod>"));
        assert_eq!(map.matches("<lastmod>").count(), 1);
        let html = render(&site, &site.pages[0]);
        assert!(html.contains("\"dateModified\":\"2026-12-24\""));
        assert!(html.contains("<meta property=\"article:modified_time\" content=\"2026-12-24\">"));
    }

    #[test]
    fn the_social_image_has_the_size_the_pages_state() {
        assert_eq!(check_social_image(&crate::workspace_root()), None);
        assert!(check_social_image(Path::new("missing")).is_some());
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn a_search_title_replaces_the_title_of_the_document_only() {
        let src = page_src("Short", "<p>x</p>").replacen('\n', "\nsearch_title: A longer title for search\n", 1);
        let page = parse_page("compare", &src).unwrap();
        let html = render(&sample_site(vec![page.clone()]), &page);
        assert!(html.contains("<title>A longer title for search</title>"));
        assert!(html.contains("<h1>Short</h1>"));
    }

    #[test]
    fn the_real_site_has_no_problems() {
        let out = std::env::temp_dir().join(format!("orbweave-site-{}", std::process::id()));
        let problems = build(&crate::workspace_root(), &out);
        let _ = std::fs::remove_dir_all(&out);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn validation_rules() {
        let short =
            parse_page("docs/a", "title: A\ndescription: short\n---\n<h1>x</h1><img src=\"/a.png\" alt=\"a\" width=\"1\">").unwrap();
        let site = Site { pages: vec![short], sections: vec![], css: String::new(), js: String::new(), js_path: "/a.js".into() };
        let problems = validate(&site);
        assert!(problems.iter().any(|p| p.contains("description")));
        assert!(problems.iter().any(|p| p.contains("h1")));
        assert!(problems.iter().any(|p| p.contains("nav.json")));
        assert!(problems.iter().any(|p| p.contains("the title `A")));
        assert!(problems.iter().any(|p| p.contains("image without height")));
    }

    #[test]
    fn callouts_name_their_kind() {
        let html = label_callouts("<div class=\"callout warn\"><p>a</p></div><div class=\"callout\"><p>b</p></div>");
        assert!(html.contains("<div class=\"callout warn\" role=\"note\"><span class=\"vh\">Warning: </span><p>a"));
        assert!(html.contains("<div class=\"callout\" role=\"note\"><span class=\"vh\">Note: </span><p>b"));
        assert_eq!(html.matches("role=\"note\"").count(), 2);
    }

    #[test]
    fn shell_blocks_are_highlighted_at_build_time() {
        let html = highlight_shell("<pre data-lang=\"sh\"><code># note\n$ orbweave open\nok</code></pre><pre><code>$ raw</code></pre>");
        assert_eq!(
            html,
            "<pre data-lang=\"sh\"><code><span class=\"tok-c\"># note</span>\n<span class=\"tok-p\">$ </span>orbweave open\nok</code></pre><pre><code>$ raw</code></pre>"
        );
    }

    #[test]
    fn theme_script_is_allowed_by_its_hash() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        let csp = headers();
        assert!(csp.contains(&format!("script-src 'self' '{}'", theme_script_hash())));
    }

    #[test]
    fn api_paths_get_no_static_headers() {
        let all = headers();
        assert!(all.starts_with("/*\n  X-Content-Type-Options: nosniff\n"));
        assert!(!all.contains("/api/"));
        assert!(!all.contains("Access-Control-Allow-Origin"));
    }

    #[test]
    fn css_minifies() {
        assert_eq!(minify_css("a {\n  color: red;\n}\n"), "a{color:red}");
    }

    #[test]
    fn rendered_page_has_seo_basics() {
        let page = parse_page("compare", &page_src("Compare", "<h2>One</h2><p>x</p><h2>Two</h2>")).unwrap();
        let site =
            Site { pages: vec![page.clone()], sections: vec![], css: "a{}".into(), js: String::new(), js_path: "/assets/site.x.js".into() };
        let html = render(&site, &page);
        for needle in [
            "<html lang=\"en\">",
            "<link rel=\"canonical\" href=\"https://orbweave.pulkit.page/compare/\">",
            "og:image",
            "application/ld+json",
            "<h1>Compare</h1>",
            "On this page",
            "<a class=\"skip\" href=\"#main\">",
            "<main id=\"main\"",
            "media=\"(prefers-color-scheme: dark)\"",
            "data-theme-toggle",
            "id=\"drawer\"",
            "<a href=\"/compare/\" aria-current=\"page\">Compare</a>",
            "rel=\"noopener noreferrer\">GitHub</a>",
        ] {
            assert!(html.contains(needle), "missing {needle}");
        }
    }
}
