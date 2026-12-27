use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::manifest::Kind;
use crate::state::ErrorInfo;

pub const PREFLIGHT_LIMIT: Duration = Duration::from_secs(20);
pub const WATCH_FLAG: &str = "--update-watch";
const LAST_WORDS: &[u8] = b"preflight";
const POLL: Duration = Duration::from_millis(10);
const BUSY_RETRIES: u32 = 50;

pub type Preflight = fn(Kind, &Path, &[String]) -> Result<(), ErrorInfo>;

pub fn program(kind: Kind, build: &Path) -> Option<PathBuf> {
    match kind {
        Kind::AppZip => Some(build.join("Contents").join("MacOS").join("orbweave")),
        Kind::Exe | Kind::Bin => Some(build.to_path_buf()),
        Kind::Msi => None,
    }
}

pub fn starts(kind: Kind, build: &Path, launch_words: &[String]) -> Result<(), ErrorInfo> {
    let Some(program) = program(kind, build) else { return Ok(()) };
    runs(&program, "--version", &[], PREFLIGHT_LIMIT)?;
    runs(&program, WATCH_FLAG, launch_words, PREFLIGHT_LIMIT)
}

fn spawn(program: &Path, flag: &str, words: &[String]) -> io::Result<Child> {
    let mut command = orbweave_sys::process::command(program);
    command.arg(flag).args(words).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut attempt = 0;
    loop {
        match command.spawn() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && attempt < BUSY_RETRIES => {
                attempt += 1;
                std::thread::sleep(POLL);
            }
            other => return other,
        }
    }
}

fn wait(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(POLL);
    }
}

pub fn runs(program: &Path, flag: &str, words: &[String], limit: Duration) -> Result<(), ErrorInfo> {
    let mut child = spawn(program, flag, words).map_err(|e| ErrorInfo::new("wont_start", format!("could not run the new build: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(LAST_WORDS);
    }
    match wait(&mut child, limit) {
        Ok(Some(status)) if status.success() => Ok(()),
        Ok(Some(status)) => Err(ErrorInfo::new("wont_start", format!("the new build answered {flag} with {status}"))),
        Ok(None) => Err(ErrorInfo::new("apply_failed", format!("the new build did not answer within {} seconds", limit.as_secs()))),
        Err(e) => Err(ErrorInfo::new("apply_failed", format!("could not watch the new build: {e}"))),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn script(name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("ow-preflight-{}-{name}", orbweave_sys::random_u64()));
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn only_a_build_that_answers_is_accepted() {
        let good = script("good", "case \"$1\" in --version | --update-watch) ;; *) exit 2 ;; esac");
        let bad = script("bad", "echo missing library >&2; exit 127");
        let slow = script("slow", "exec sleep 30");
        assert_eq!(starts(Kind::Bin, &good, &[]), Ok(()));
        assert_eq!(starts(Kind::Bin, &bad, &[]).unwrap_err().code, "wont_start");
        assert_eq!(starts(Kind::Bin, &good.with_extension("gone"), &[]).unwrap_err().code, "wont_start");
        let started = Instant::now();
        assert_eq!(runs(&slow, "--version", &[], Duration::from_millis(200)).unwrap_err().code, "apply_failed");
        assert!(started.elapsed() < Duration::from_secs(10));
        for path in [good, bad, slow] {
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn a_build_that_cannot_watch_itself_or_refuses_the_launch_words_is_not_accepted() {
        let build =
            script("words", "case \"$*\" in --version) ;; '--update-watch --hidden') [ \"$(cat)\" = preflight ] ;; *) exit 2 ;; esac");
        assert_eq!(starts(Kind::Bin, &build, &["--hidden".into()]), Ok(()));
        for words in [vec![], vec!["--gone".to_string()]] {
            let error = starts(Kind::Bin, &build, &words).unwrap_err();
            assert_eq!(error.code, "wont_start");
            assert!(error.detail.is_some_and(|detail| detail.contains(WATCH_FLAG)));
        }
        std::fs::remove_file(build).unwrap();
    }

    #[test]
    fn a_file_for_another_kind_of_computer_is_refused() {
        let path = script("elf", "");
        std::fs::write(&path, b"\x7fELF not really").unwrap();
        assert_eq!(starts(Kind::Bin, &path, &[]).unwrap_err().code, "wont_start");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn each_layout_names_its_program() {
        assert_eq!(program(Kind::AppZip, Path::new("/a/.Orbweave.app.new")), Some("/a/.Orbweave.app.new/Contents/MacOS/orbweave".into()));
        assert_eq!(program(Kind::Exe, Path::new("/a/orbweave.new.exe")), Some("/a/orbweave.new.exe".into()));
        assert_eq!(program(Kind::Msi, Path::new("/a/42.msi")), None);
    }
}
