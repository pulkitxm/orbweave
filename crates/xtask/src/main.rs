mod channels;
mod site;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const EM_DASH: char = '\u{2014}';

fn main() -> ExitCode {
    let task = std::env::args().nth(1).unwrap_or_default();
    let root = workspace_root();
    let problems = match task.as_str() {
        "policy" => policy(&root),
        "deps" => check_deps(&root),
        "comments" => check_comments(&root),
        "dashes" => check_dashes(&root),
        "size" => {
            let mut args = std::env::args().skip(2);
            match (args.next(), args.next()) {
                (Some(budget), Some(file)) => size_gate(&root, &budget, Path::new(&file)),
                _ => vec!["usage: cargo xtask size <budget> <file>".into()],
            }
        }
        "channels" => match std::env::args().nth(2) {
            Some(version) => channels::run(&root, &version),
            None => vec!["usage: cargo xtask channels <version>".into()],
        },
        "site" => {
            let out = std::env::args().nth(2).map_or_else(|| root.join("dist/site"), PathBuf::from);
            site::build(&root, &out)
        }
        _ => {
            eprintln!("usage: cargo xtask <policy|deps|comments|dashes|size <budget> <file>|channels <version>|site [out]>");
            return ExitCode::from(2);
        }
    };
    if problems.is_empty() {
        println!("xtask {task}: ok");
        ExitCode::SUCCESS
    } else {
        for p in &problems {
            eprintln!("{p}");
        }
        eprintln!("xtask {task}: {} problem(s)", problems.len());
        ExitCode::FAILURE
    }
}

fn workspace_root() -> PathBuf {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from);
    manifest.ancestors().nth(2).expect("workspace root").to_path_buf()
}

fn policy(root: &Path) -> Vec<String> {
    let mut all = check_deps(root);
    all.extend(check_comments(root));
    all.extend(check_dashes(root));
    all
}

fn tracked_files(root: &Path) -> Vec<PathBuf> {
    let out = Command::new("git").arg("ls-files").arg("-co").arg("--exclude-standard").current_dir(root).output();
    match out {
        Ok(o) if o.status.success() => {
            String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty()).map(|l| root.join(l)).filter(|p| p.is_file()).collect()
        }
        _ => Vec::new(),
    }
}

fn check_dashes(root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for path in tracked_files(root) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for (i, line) in text.lines().enumerate() {
            if line.contains(EM_DASH) {
                problems.push(format!("{}:{}: em-dash is not allowed", rel(root, &path), i + 1));
            }
        }
    }
    problems
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

pub fn allowed(name: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == p,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeBudget {
    pub target: u64,
    pub ceiling: u64,
}

pub fn size_budget(budgets: &str, name: &str) -> Result<SizeBudget, String> {
    let all: serde_json::Value = serde_json::from_str(budgets).map_err(|e| format!("bench/budgets.json: {e}"))?;
    let entry = all.get("size").and_then(|size| size.get(name)).ok_or_else(|| format!("bench/budgets.json has no size budget {name}"))?;
    let read =
        |key: &str| entry.get(key).and_then(serde_json::Value::as_u64).ok_or_else(|| format!("size budget {name} needs a {key} in bytes"));
    Ok(SizeBudget { target: read("target")?, ceiling: read("ceiling")? })
}

pub fn size_verdict(name: &str, bytes: u64, budget: SizeBudget) -> Result<String, String> {
    let line = format!("{name}: {bytes} bytes (target {}, ceiling {})", budget.target, budget.ceiling);
    if bytes > budget.ceiling { Err(format!("{line}: above the ceiling by {} bytes", bytes - budget.ceiling)) } else { Ok(line) }
}

fn size_gate(root: &Path, name: &str, file: &Path) -> Vec<String> {
    let budgets = match std::fs::read_to_string(root.join("bench/budgets.json")) {
        Ok(text) => text,
        Err(e) => return vec![format!("bench/budgets.json: {e}")],
    };
    let budget = match size_budget(&budgets, name) {
        Ok(budget) => budget,
        Err(problem) => return vec![problem],
    };
    let bytes = match std::fs::metadata(file) {
        Ok(meta) => meta.len(),
        Err(e) => return vec![format!("{}: {e}", file.display())],
    };
    match size_verdict(name, bytes, budget) {
        Ok(line) => {
            println!("{line}");
            Vec::new()
        }
        Err(problem) => vec![problem],
    }
}

fn check_deps(root: &Path) -> Vec<String> {
    let allow = std::fs::read_to_string(root.join("policy/allowed-crates.txt")).unwrap_or_default();
    let patterns: Vec<String> = allow.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    let lock = match std::fs::read_to_string(root.join("Cargo.lock")) {
        Ok(l) => l,
        Err(_) => return vec!["Cargo.lock missing: run cargo generate-lockfile".into()],
    };
    lock_package_names(&lock)
        .into_iter()
        .filter(|n| !allowed(n, &patterns))
        .map(|n| format!("Cargo.lock: crate `{n}` is not in policy/allowed-crates.txt"))
        .collect()
}

pub fn lock_package_names(lock: &str) -> Vec<String> {
    let mut names: Vec<String> =
        lock.lines().filter_map(|l| l.strip_prefix("name = \"")).filter_map(|l| l.strip_suffix('"')).map(str::to_owned).collect();
    names.sort();
    names.dedup();
    names
}

fn check_comments(root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for path in tracked_files(root) {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "rs" | "js" | "mjs" | "css" | "html") {
            continue;
        }
        if path.components().any(|c| c.as_os_str() == "docs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let lines = match ext {
            "rs" => rust_comment_lines(&text),
            "html" => markup_comment_lines(&text),
            _ => c_like_comment_lines(&text),
        };
        for line in lines {
            problems.push(format!("{}:{}: comments are not allowed", rel(root, &path), line));
        }
    }
    problems
}

const ALLOWED_DIRECTIVES: [&str; 3] = ["swift-tools-version", "eslint-", "@ts-"];

fn directive(rest: &str) -> bool {
    let rest = rest.trim_start_matches(['/', '*', ' ']);
    ALLOWED_DIRECTIVES.iter().any(|d| rest.starts_with(d)) || rest.starts_with("biome-ignore")
}

pub fn rust_comment_lines(src: &str) -> Vec<usize> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                let end = src[i..].find('\n').map_or(b.len(), |n| i + n);
                if !directive(&src[i..end]) {
                    out.push(line);
                }
                i = end;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                if b.get(i + 2) != Some(&b'!') {
                    out.push(line);
                }
                let mut depth = 1;
                i += 2;
                while i < b.len() && depth > 0 {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b'r' if matches!(b.get(i + 1), Some(b'"') | Some(b'#')) && (i == 0 || !is_ident(b[i - 1])) => {
                let mut j = i + 1;
                let mut hashes = 0;
                while b.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if b.get(j) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                j += 1;
                let closing: String = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                let end = src[j..].find(&closing).map_or(b.len(), |n| j + n + closing.len());
                line += src[i..end].matches('\n').count();
                i = end;
            }
            b'"' => {
                let mut j = i + 1;
                while j < b.len() && b[j] != b'"' {
                    if b[j] == b'\\' {
                        j += 1;
                    }
                    if b.get(j) == Some(&b'\n') {
                        line += 1;
                    }
                    j += 1;
                }
                i = j + 1;
            }
            b'\'' => {
                if b.get(i + 1) == Some(&b'\\') {
                    let end = src[i + 2..].find('\'').map_or(b.len(), |n| i + 2 + n + 1);
                    i = end;
                } else if b.get(i + 2) == Some(&b'\'') {
                    i += 3;
                } else {
                    let ch_len = src[i + 1..].chars().next().map_or(1, char::len_utf8);
                    if b.get(i + 1 + ch_len) == Some(&b'\'') {
                        i += 2 + ch_len;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

pub fn c_like_comment_lines(src: &str) -> Vec<usize> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut quote: Option<u8> = None;
    let mut line_start = true;
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            line_start = true;
            if quote != Some(b'`') {
                quote = None;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' | b'`' => quote = Some(c),
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let end = src[i + 2..].find("*/").map_or(b.len(), |n| i + 2 + n + 2);
                if !directive(&src[i..end]) && !src[i..].starts_with("/*!") {
                    out.push(line);
                }
                line += src[i..end].matches('\n').count();
                i = end;
                line_start = false;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/')
                && (line_start || matches!(b.get(i.wrapping_sub(1)), Some(b' ') | Some(b'\t') | Some(b';'))) =>
            {
                let end = src[i..].find('\n').map_or(b.len(), |n| i + n);
                if !directive(&src[i..end]) {
                    out.push(line);
                }
                i = end;
                continue;
            }
            b' ' | b'\t' => {
                i += 1;
                continue;
            }
            _ => {}
        }
        line_start = false;
        i += 1;
    }
    out
}

pub fn markup_comment_lines(src: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut rest = src;
    let mut offset = 0;
    while let Some(start) = rest.find("<!--") {
        out.push(src[..offset + start].matches('\n').count() + 1);
        let after = &rest[start + 4..];
        let consumed = after.find("-->").map_or(after.len(), |n| n + 3);
        offset += start + 4 + consumed;
        rest = &src[offset..];
    }
    for (tag_open, tag_close) in [("<script", "</script>"), ("<style", "</style>")] {
        let mut from = 0;
        while let Some(s) = src[from..].find(tag_open) {
            let body_start = src[from + s..].find('>').map_or(src.len(), |n| from + s + n + 1);
            let body_end = src[body_start..].find(tag_close).map_or(src.len(), |n| body_start + n);
            let base = src[..body_start].matches('\n').count();
            out.extend(c_like_comment_lines(&src[body_start..body_end]).into_iter().map(|l| l + base));
            from = body_end;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_strings_and_urls_are_not_comments() {
        let src = "let a = \"https://x.y\";\nlet b = r#\"// not\"#;\nlet c = '/';\nfn f<'a>(x: &'a str) {}\n";
        assert!(rust_comment_lines(src).is_empty());
    }

    #[test]
    fn rust_comments_are_found() {
        let src = "fn a() {}\n// hello\nlet x = 1; /* block */\n/*! license */\n";
        assert_eq!(rust_comment_lines(src), vec![2, 3]);
    }

    #[test]
    fn js_comments_are_found_but_urls_are_not() {
        let src = "const u = 'https://a.b';\n// c\nlet r = 1; // trailing\n/* b */\nconst t = `a\n// inside template\n`;\n";
        assert_eq!(c_like_comment_lines(src), vec![2, 3, 4]);
    }

    #[test]
    fn html_comments_and_inline_script_comments() {
        let src = "<div></div>\n<!-- x -->\n<script>\nlet a = 1;\n// y\n</script>\n";
        assert_eq!(markup_comment_lines(src), vec![2, 5]);
    }

    #[test]
    fn allowlist_globs() {
        let p = vec!["objc2*".to_string(), "serde".to_string()];
        assert!(allowed("objc2-web-kit", &p));
        assert!(allowed("serde", &p));
        assert!(!allowed("serde_yaml", &p));
        assert!(!allowed("tokio", &p));
    }

    #[test]
    fn size_budgets_fail_only_above_the_ceiling() {
        let budgets = r#"{"size":{"bin":{"target":6,"ceiling":10}}}"#;
        let budget = size_budget(budgets, "bin").expect("budget");
        assert_eq!(budget, SizeBudget { target: 6, ceiling: 10 });
        assert!(size_verdict("bin", 10, budget).is_ok());
        assert!(size_verdict("bin", 11, budget).expect_err("above").contains("above the ceiling by 1 bytes"));
        assert!(size_budget(budgets, "other").is_err());
    }

    #[test]
    fn the_repo_budgets_match_the_benchmarking_plan_ceilings() {
        let budgets = std::fs::read_to_string(workspace_root().join("bench/budgets.json")).expect("bench/budgets.json");
        assert_eq!(size_budget(&budgets, "macos-arm64-binary").expect("macos").ceiling, 10_000_000);
        assert_eq!(size_budget(&budgets, "windows-x64-exe").expect("windows").ceiling, 12_000_000);
        assert_eq!(size_budget(&budgets, "linux-x64-binary").expect("linux").ceiling, 12_000_000);
    }

    #[test]
    fn lockfile_names() {
        let lock = "[[package]]\nname = \"a\"\nversion = \"1\"\n\n[[package]]\nname = \"b\"\n";
        assert_eq!(lock_package_names(lock), vec!["a", "b"]);
    }
}
