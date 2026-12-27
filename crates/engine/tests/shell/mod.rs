use std::io::Write;
use std::path::PathBuf;

const CANDIDATES: [&str; 3] = [
    "/System/Library/Frameworks/JavaScriptCore.framework/Versions/Current/Helpers/jsc",
    "/System/Library/Frameworks/JavaScriptCore.framework/Versions/A/Helpers/jsc",
    "/usr/bin/jsc",
];

pub fn javascript_shell(suite: &str) -> Option<PathBuf> {
    let shell = std::env::var_os("ORBWEAVE_JSC").map(PathBuf::from).or_else(|| CANDIDATES.iter().map(PathBuf::from).find(|p| p.is_file()));
    if shell.is_none() {
        let notice = not_run(suite);
        assert!(!must_run(std::env::var("CI").ok().as_deref()), "{notice}");
        let _ = writeln!(std::io::stderr(), "\n{notice}");
    }
    shell
}

fn must_run(ci: Option<&str>) -> bool {
    cfg!(unix) && ci.is_some_and(|value| !value.is_empty() && value != "false")
}

fn not_run(suite: &str) -> String {
    format!(
        "NOT RUN: {suite} needs a JavaScript shell and found none. On Debian and Ubuntu install libjavascriptcoregtk-bin, or name a shell in ORBWEAVE_JSC."
    )
}

#[test]
fn a_missing_shell_fails_only_in_ci() {
    assert_eq!(must_run(Some("true")), cfg!(unix));
    assert!(!must_run(Some("false")));
    assert!(!must_run(Some("")));
    assert!(!must_run(None));
    assert!(not_run("the page runtime suite").starts_with("NOT RUN: the page runtime suite"));
}
