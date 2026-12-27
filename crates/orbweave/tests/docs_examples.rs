use std::path::{Path, PathBuf};

use orbweave::catalogue::Catalogue;
use orbweave::client::{expand_setup, follow_words};
use orbweave::role::{Environment, Role, parse};
use orbweave_registry::cli;

struct Bare;

impl Environment for Bare {
    fn var(&self, _key: &str) -> Option<String> {
        None
    }

    fn interactive(&self) -> bool {
        true
    }
}

fn files(dir: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("docs folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, extension, found);
        } else if path.extension().is_some_and(|kind| kind == extension) {
            found.push(path);
        }
    }
}

fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => text.push(c),
            _ => {}
        }
    }
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

fn html_snippets(source: &str) -> Vec<String> {
    let code = source.split("<code").skip(1).filter_map(|rest| rest.split_once('>')?.1.split_once("</code>"));
    code.flat_map(|(body, _)| plain(body).lines().map(str::to_owned).collect::<Vec<_>>()).collect()
}

fn markdown_snippets(source: &str) -> Vec<String> {
    source.split('`').skip(1).step_by(2).flat_map(|code| code.lines().map(str::to_owned).collect::<Vec<_>>()).collect()
}

fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quote, mut open) = (None, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => word.extend(chars.next()),
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => (quote, open) = (Some(c), true),
            (None, ' ' | '\t') => {
                if open || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                open = false;
            }
            (None, c) => word.push(c),
        }
    }
    if open || !word.is_empty() {
        words.push(word);
    }
    words
}

fn commands(line: &str) -> Vec<Vec<String>> {
    let line = line.trim().trim_start_matches("$ ");
    let words = shell_words(&line.replace("$(orbweave ", "$( orbweave "));
    let starts = |index: usize| {
        index == 0 || matches!(words[index - 1].as_str(), "&&" | "|" | "do" | "until" | "--") || words[index - 1].ends_with("$(")
    };
    let ends = |word: &String| matches!(word.as_str(), "&&" | "||" | "|" | "&" | ">" | ">>");
    (0..words.len())
        .filter(|index| words[*index] == "orbweave" && starts(*index))
        .map(|index| {
            let mut found: Vec<String> = Vec::new();
            for word in words[index + 1..].iter().take_while(|word| !ends(word)) {
                let end = word.ends_with(';') || (words[..index].iter().any(|word| word.ends_with("$(")) && word.ends_with(')'));
                found.push(if end { word[..word.len() - 1].to_owned() } else { word.clone() });
                if end {
                    break;
                }
            }
            found
        })
        .collect()
}

fn problem(catalogue: &Catalogue, words: &[String], named: bool) -> Option<String> {
    if words.is_empty() || words.iter().any(|word| word.starts_with(['<', '[']) || word.contains("...")) {
        return None;
    }
    if named && (words == ["serve", "--listen"] || words == [env!("CARGO_PKG_VERSION")]) {
        return None;
    }
    let options = match parse(words, &Bare) {
        Ok(Role::Cli(options)) => options,
        Ok(_) => return None,
        Err(error) => return Some(error),
    };
    let words = expand_setup(&options.words);
    if words[0] == "term" {
        return None;
    }
    let mut words = follow_words(&words).unwrap_or(words);
    for word in &mut words {
        if word.ends_with(".yaml") {
            *word = r#"{"tool":"page.info"}"#.to_owned();
        } else if word.starts_with('@') && word.ends_with(".json") {
            return None;
        }
    }
    if named && (words == ["open"] || catalogue.registry.commands().any(|spec| spec.cli.iter().eq(words.iter()))) {
        return None;
    }
    cli::parse(&catalogue.registry, &words).err().map(|error| error.to_string())
}

#[test]
fn every_documented_command_line_is_accepted() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut pages = Vec::new();
    files(&root.join("site/pages"), "html", &mut pages);
    let mut notes = vec![root.join("README.md")];
    notes.extend(
        ["app.md", "architecture.md", "benchmarks.md", "chrome-gaps.md", "privacy.md", "releasing.md", "updates.md"]
            .map(|name| root.join("docs").join(name)),
    );
    let catalogue = Catalogue::load();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for path in pages.iter().chain(&notes) {
        let source = std::fs::read_to_string(path).expect("a readable page");
        let html = path.extension().is_some_and(|kind| kind == "html");
        for line in if html { html_snippets(&source) } else { markdown_snippets(&source) } {
            for words in commands(&line) {
                checked += 1;
                if let Some(error) = problem(&catalogue, &words, !line.trim().starts_with('$')) {
                    wrong.push(format!("{}: {line}\n    {error}", path.strip_prefix(&root).unwrap_or(path).display()));
                }
            }
        }
    }
    assert!(checked > 400, "only {checked} examples were found");
    assert!(wrong.is_empty(), "{} of {checked} examples fail:\n{}", wrong.len(), wrong.join("\n"));
}
