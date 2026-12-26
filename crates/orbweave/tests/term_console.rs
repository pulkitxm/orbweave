mod support;

use std::process::Stdio;

use support::TempDir;

#[test]
fn term_refuses_to_draw_without_a_terminal() {
    let data = TempDir::new("term-pipe");
    let run = support::command(data.path()).args(["term", "https://example.com", "--no-launch"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&run.stderr).trim(), "orbweave: term needs an interactive terminal");
    assert!(run.stdout.is_empty());
}

#[cfg(windows)]
#[path = "term/conpty.rs"]
mod conpty;

#[cfg(unix)]
#[path = "term/pty.rs"]
mod pty;
#[path = "term/standin.rs"]
mod standin;
