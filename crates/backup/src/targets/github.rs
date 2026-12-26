use super::{Destination, MAX_SHARED_DEVICES, RemoteBundle, SYNC_DIR, SharedFiles, check_bundle_name, shared_device, sort_newest_first};
use crate::bundle::EXTENSION;
use crate::error::{Error, Result};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const GH: &str = "gh";
const RELEASE_KIND: &str = "orbweave backup bundle";
const SHA_LINE: &str = "sha256: ";
const SYNC_NOTES: &str = "Settings that your machines share. Each machine replaces only its own file.";
const REPO_DESCRIPTION: &str = "orbweave browser backups";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub trait Runner {
    fn run(&self, program: &str, args: &[String]) -> io::Result<CommandOutput>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

const EXTRA_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/home/linuxbrew/.linuxbrew/bin", "/snap/bin"];

fn executable_names(program: &str) -> Vec<String> {
    if cfg!(windows) { vec![format!("{program}.exe"), program.to_owned()] } else { vec![program.to_owned()] }
}

pub fn locate_in(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().flat_map(|dir| executable_names(program).into_iter().map(move |name| dir.join(name))).find(|path| path.is_file())
}

pub fn locate(program: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    dirs.extend(EXTRA_DIRS.iter().map(PathBuf::from));
    if cfg!(windows) {
        dirs.extend(
            ["ProgramFiles", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(|base| PathBuf::from(base).join("GitHub CLI")),
        );
    }
    locate_in(program, &dirs)
}

impl Runner for SystemRunner {
    fn run(&self, program: &str, args: &[String]) -> io::Result<CommandOutput> {
        let resolved = locate(program).unwrap_or_else(|| PathBuf::from(program));
        let output = Command::new(resolved).args(args).stdin(Stdio::null()).output()?;
        Ok(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

pub fn default_repo(login: &str) -> String {
    format!("{login}/orbweave-backup")
}

pub fn validate_repo(repo: &str) -> Result<()> {
    let valid_part =
        |p: &str| !p.is_empty() && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    match repo.split_once('/') {
        Some((owner, name)) if valid_part(owner) && valid_part(name) && name != "." && name != ".." => Ok(()),
        _ => Err(Error::Target(format!("{repo:?} is not an owner/name GitHub repository"))),
    }
}

fn tag_of(name: &str) -> &str {
    name.strip_suffix(&format!(".{EXTENSION}")).unwrap_or(name)
}

pub fn release_notes(name: &str, size: u64, sha256: &str) -> String {
    let time = tag_of(name).strip_prefix("orbweave-").unwrap_or(tag_of(name));
    format!("time: {time}\nkind: {RELEASE_KIND}\nsize: {size} bytes\n{SHA_LINE}{sha256}\n")
}

pub fn notes_sha256(notes: &str) -> Option<String> {
    notes
        .lines()
        .find_map(|line| line.trim().strip_prefix(SHA_LINE))
        .map(|hex| hex.trim().to_ascii_lowercase())
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn looks_logged_out(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("gh auth login") || lower.contains("not logged") || lower.contains("authentication required")
}

fn looks_missing(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("not found") || lower.contains("could not resolve")
}

pub struct GitHub<R: Runner> {
    repo: String,
    runner: R,
}

impl<R: Runner> GitHub<R> {
    pub fn new(repo: &str, runner: R) -> Result<Self> {
        validate_repo(repo)?;
        Ok(GitHub { repo: repo.to_owned(), runner })
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    fn raw(&self, args: &[&str]) -> Result<CommandOutput> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        self.runner
            .run(GH, &args)
            .map_err(|e| if e.kind() == io::ErrorKind::NotFound { Error::GhMissing } else { Error::Gh(e.to_string()) })
    }

    fn gh(&self, args: &[&str]) -> Result<String> {
        let out = self.raw(args)?;
        if out.success {
            return Ok(out.stdout);
        }
        let message = out.stderr.trim().to_owned();
        if looks_logged_out(&message) {
            return Err(Error::GhNotLoggedIn(message));
        }
        Err(Error::Gh(format!("`gh {}` failed: {message}", args.first().copied().unwrap_or_default())))
    }

    pub fn check(&self) -> Result<()> {
        self.gh(&["--version"])?;
        let status = self.raw(&["auth", "status"])?;
        if !status.success {
            return Err(Error::GhNotLoggedIn(status.stderr.trim().to_owned()));
        }
        Ok(())
    }

    pub fn login(&self) -> Result<String> {
        let login = self.gh(&["api", "user", "--jq", ".login"])?.trim().to_owned();
        if login.is_empty() {
            return Err(Error::Gh("gh api user returned no login".into()));
        }
        Ok(login)
    }

    pub fn ensure_private(&self) -> Result<()> {
        let view = self.raw(&["repo", "view", &self.repo, "--json", "visibility", "--jq", ".visibility"])?;
        if !view.success {
            let lower = view.stderr.to_ascii_lowercase();
            if looks_logged_out(&lower) {
                return Err(Error::GhNotLoggedIn(view.stderr.trim().to_owned()));
            }
            if lower.contains("could not resolve") || lower.contains("not found") {
                return Ok(());
            }
            return Err(Error::Gh(format!("could not look up {}: {}", self.repo, view.stderr.trim())));
        }
        match view.stdout.trim().to_ascii_lowercase().as_str() {
            "private" => Ok(()),
            other => Err(Error::Target(format!(
                "refusing to upload: repository {} is {}",
                self.repo,
                if other.is_empty() { "not private" } else { other }
            ))),
        }
    }

    pub fn ensure_repo(&self) -> Result<bool> {
        let view = self.raw(&["repo", "view", &self.repo, "--json", "name"])?;
        if view.success {
            return Ok(false);
        }
        let lower = view.stderr.to_ascii_lowercase();
        if looks_logged_out(&lower) {
            return Err(Error::GhNotLoggedIn(view.stderr.trim().to_owned()));
        }
        if !(lower.contains("could not resolve") || lower.contains("not found")) {
            return Err(Error::Gh(format!("could not look up {}: {}", self.repo, view.stderr.trim())));
        }
        self.gh(&["repo", "create", &self.repo, "--private", "--add-readme", "--description", REPO_DESCRIPTION])?;
        Ok(true)
    }
}

impl<R: Runner> Destination for GitHub<R> {
    fn describe(&self) -> String {
        format!("github:{}", self.repo)
    }

    fn upload(&self, bundle: &Path) -> Result<String> {
        let name = bundle.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        check_bundle_name(&name)?;
        if !self.ensure_repo()? {
            self.ensure_private()?;
        }
        let size = std::fs::metadata(bundle)?.len();
        let sha256 = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256_file(bundle)?);
        let notes = release_notes(&name, size, &sha256);
        let tag = tag_of(&name);
        let path = bundle.to_string_lossy();
        self.gh(&["release", "create", tag, &path, "--repo", &self.repo, "--title", tag, "--notes", &notes])?;
        Ok(name)
    }

    fn list(&self) -> Result<Vec<RemoteBundle>> {
        let json = self.gh(&["release", "list", "--repo", &self.repo, "--limit", "1000", "--json", "tagName"])?;
        let releases: Vec<serde_json::Value> =
            serde_json::from_str(json.trim()).map_err(|e| Error::Gh(format!("unexpected release list output: {e}")))?;
        let mut bundles: Vec<RemoteBundle> = releases
            .iter()
            .filter_map(|r| r.get("tagName")?.as_str())
            .filter_map(|tag| {
                let name = format!("{tag}.{EXTENSION}");
                check_bundle_name(&name).ok().map(|created_ms| RemoteBundle { name, created_ms, size: None })
            })
            .collect();
        sort_newest_first(&mut bundles);
        Ok(bundles)
    }

    fn download(&self, name: &str, into_dir: &Path) -> Result<PathBuf> {
        check_bundle_name(name)?;
        let tag = tag_of(name);
        let view = self.gh(&["release", "view", tag, "--repo", &self.repo, "--json", "body"])?;
        let body = serde_json::from_str::<serde_json::Value>(view.trim())
            .ok()
            .and_then(|value| value.get("body").and_then(serde_json::Value::as_str).map(str::to_owned))
            .ok_or_else(|| Error::Gh(format!("unexpected release view output for {tag}")))?;
        let expected = notes_sha256(&body).ok_or_else(|| Error::Gh(format!("release {tag} has no SHA-256 in its notes")))?;
        std::fs::create_dir_all(into_dir)?;
        let dir = into_dir.to_string_lossy();
        self.gh(&["release", "download", tag, "--repo", &self.repo, "--dir", &dir, "--pattern", name, "--clobber"])?;
        let path = into_dir.join(name);
        if !path.is_file() {
            return Err(Error::Gh(format!("release {tag} has no asset named {name}")));
        }
        let actual = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256_file(&path)?);
        if actual != expected {
            let _ = std::fs::remove_file(&path);
            return Err(Error::Gh(format!("{name} does not match the SHA-256 in its release notes")));
        }
        Ok(path)
    }

    fn remove(&self, name: &str) -> Result<()> {
        check_bundle_name(name)?;
        self.gh(&["release", "delete", tag_of(name), "--repo", &self.repo, "--yes", "--cleanup-tag"])?;
        Ok(())
    }

    fn write_shared(&self, device: &str, file: &Path) -> Result<()> {
        if file.file_name().and_then(|name| name.to_str()).and_then(shared_device) != Some(device) {
            return Err(Error::Target("a shared file is named after its machine".into()));
        }
        if !self.ensure_repo()? {
            self.ensure_private()?;
        }
        let path = file.to_string_lossy();
        let sent = self.raw(&["release", "upload", SYNC_DIR, &path, "--repo", &self.repo, "--clobber"])?;
        if sent.success {
            return Ok(());
        }
        if !looks_missing(&sent.stderr) {
            return Err(Error::Gh(format!("could not upload the shared settings: {}", sent.stderr.trim())));
        }
        self.gh(&[
            "release",
            "create",
            SYNC_DIR,
            &path,
            "--repo",
            &self.repo,
            "--title",
            "Settings sync",
            "--notes",
            SYNC_NOTES,
            "--latest=false",
        ])?;
        Ok(())
    }

    fn read_shared(&self, into_dir: &Path) -> Result<SharedFiles> {
        let view = self.raw(&["release", "view", SYNC_DIR, "--repo", &self.repo, "--json", "assets"])?;
        if !view.success && looks_missing(&view.stderr) {
            return Ok(Vec::new());
        }
        if !view.success {
            return Err(Error::Gh(format!("could not read the shared settings: {}", view.stderr.trim())));
        }
        let release: serde_json::Value =
            serde_json::from_str(view.stdout.trim()).map_err(|e| Error::Gh(format!("unexpected release view output: {e}")))?;
        std::fs::create_dir_all(into_dir)?;
        let dir = into_dir.to_string_lossy();
        let assets = release["assets"].as_array().into_iter().flatten();
        Ok(assets
            .filter_map(|asset| asset["name"].as_str().filter(|name| shared_device(name).is_some()).map(|name| (name, asset)))
            .take(MAX_SHARED_DEVICES)
            .map(|(name, asset)| {
                let fetched = if asset["size"].as_u64().is_none_or(|size| size > crate::sync::MAX_SHARED_FILE) {
                    Err(crate::sync::too_large())
                } else {
                    self.gh(&["release", "download", SYNC_DIR, "--repo", &self.repo, "--dir", &dir, "--pattern", name, "--clobber"])
                        .map(|_| into_dir.join(name))
                };
                (shared_device(name).unwrap_or_default().to_owned(), fetched)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retention::bundle_file_name;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<Vec<String>>>,
        replies: RefCell<Vec<(Vec<&'static str>, io::Result<CommandOutput>)>>,
    }

    impl Fake {
        fn reply(self, prefix: &[&'static str], success: bool, stdout: &str, stderr: &str) -> Self {
            self.replies.borrow_mut().push((prefix.to_vec(), Ok(CommandOutput { success, stdout: stdout.into(), stderr: stderr.into() })));
            self
        }

        fn missing(self) -> Self {
            self.replies.borrow_mut().push((vec![], Err(io::Error::new(io::ErrorKind::NotFound, "no gh"))));
            self
        }
    }

    impl Runner for &Fake {
        fn run(&self, program: &str, args: &[String]) -> io::Result<CommandOutput> {
            assert_eq!(program, GH);
            self.calls.borrow_mut().push(args.to_vec());
            let mut replies = self.replies.borrow_mut();
            let at = replies.iter().position(|(prefix, _)| prefix.iter().zip(args).all(|(p, a)| p == a) && prefix.len() <= args.len());
            match at {
                Some(i) => replies.remove(i).1,
                None => Ok(CommandOutput { success: true, stdout: String::new(), stderr: String::new() }),
            }
        }
    }

    #[test]
    fn private_repos_are_required() {
        let fake = Fake::default().reply(&["repo", "view"], true, "PUBLIC\n", "");
        let err = GitHub::new("me/b", &fake).unwrap().ensure_private().unwrap_err();
        assert!(err.to_string().contains("refusing to upload"), "{err}");
        let fake = Fake::default().reply(&["repo", "view"], true, "PRIVATE\n", "");
        assert!(GitHub::new("me/b", &fake).unwrap().ensure_private().is_ok());
        let fake = Fake::default().reply(&["repo", "view"], false, "", "GraphQL: Could not resolve to a Repository");
        assert!(GitHub::new("me/b", &fake).unwrap().ensure_private().is_ok());
    }

    #[test]
    fn the_login_names_the_default_repository() {
        let fake = Fake::default().reply(&["api", "user"], true, "ada\n", "");
        let login = GitHub::new("x/y", &fake).unwrap().login().unwrap();
        assert_eq!(default_repo(&login), "ada/orbweave-backup");
        assert!(validate_repo(&default_repo(&login)).is_ok());
    }

    #[test]
    fn programs_are_found_in_the_given_folders() {
        let dir = std::env::temp_dir().join(format!("ow-locate-gh-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = if cfg!(windows) { "gh.exe" } else { "gh" };
        assert_eq!(locate_in("gh", std::slice::from_ref(&dir)), None);
        std::fs::write(dir.join(name), b"").unwrap();
        assert_eq!(locate_in("gh", std::slice::from_ref(&dir)), Some(dir.join(name)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_gh_and_logged_out_are_reported() {
        let fake = Fake::default().missing();
        assert!(matches!(GitHub::new("me/b", &fake).unwrap().check(), Err(Error::GhMissing)));
        let fake = Fake::default().reply(&["auth", "status"], false, "", "You are not logged into any GitHub hosts. Run gh auth login");
        assert!(matches!(GitHub::new("me/b", &fake).unwrap().check(), Err(Error::GhNotLoggedIn(_))));
        assert!(GitHub::new("not a repo", &fake).is_err());
    }

    #[test]
    fn upload_creates_private_repo_when_missing() {
        let fake = Fake::default().reply(&["repo", "view"], false, "", "GraphQL: Could not resolve to a Repository with the name 'me/b'.");
        let gh = GitHub::new("me/b", &fake).unwrap();
        let name = bundle_file_name(1_798_118_130_042);
        let dir = std::env::temp_dir().join(format!("ow-gh-up-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(&name);
        std::fs::write(&path, b"sealed bytes").unwrap();
        assert_eq!(gh.upload(&path).unwrap(), name);
        std::fs::remove_dir_all(&dir).unwrap();
        let calls = fake.calls.borrow();
        assert_eq!(calls[1], ["repo", "create", "me/b", "--private", "--add-readme", "--description", REPO_DESCRIPTION]);
        let tag = "orbweave-20261224T131530.042Z";
        assert_eq!(calls[2][..3], ["release", "create", tag]);
        assert_eq!(calls[2][3], path.to_string_lossy());
        assert!(calls[2].windows(2).any(|w| w == ["--repo", "me/b"]));
        let notes = calls[2].windows(2).find(|w| w[0] == "--notes").map(|w| w[1].clone()).expect("notes");
        let sha = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(b"sealed bytes"));
        assert_eq!(notes, format!("time: 20261224T131530.042Z\nkind: orbweave backup bundle\nsize: 12 bytes\nsha256: {sha}\n"));
        assert_eq!(notes_sha256(&notes), Some(sha));
    }

    #[test]
    fn notes_without_a_valid_sha_are_rejected() {
        assert_eq!(notes_sha256("orbweave backup bundle"), None);
        assert_eq!(notes_sha256("sha256: abc"), None);
        let sha = "AB".repeat(32);
        assert_eq!(notes_sha256(&format!("size: 1 bytes\r\n  sha256: {sha}  \r\n")), Some(sha.to_ascii_lowercase()));
    }

    #[test]
    fn existing_repo_is_not_recreated() {
        let fake = Fake::default().reply(&["repo", "view"], true, "{\"name\":\"b\"}", "");
        let gh = GitHub::new("me/b", &fake).unwrap();
        assert!(!gh.ensure_repo().unwrap());
        assert_eq!(fake.calls.borrow().len(), 1);
    }

    #[test]
    fn list_prune_and_remove() {
        let tags: Vec<String> = (1..=4).map(|d| tag_of(&bundle_file_name(d * 3_600_000)).to_owned()).collect();
        let json = serde_json::to_string(
            &tags.iter().map(|t| serde_json::json!({ "tagName": t })).chain([serde_json::json!({ "tagName": "v1.0" })]).collect::<Vec<_>>(),
        )
        .unwrap();
        let fake = Fake::default().reply(&["release", "list"], true, &json, "");
        let gh = GitHub::new("me/b", &fake).unwrap();
        let removed = gh.prune(2).unwrap();
        assert_eq!(removed, vec![format!("{}.owbk", tags[1]), format!("{}.owbk", tags[0])]);
        let calls = fake.calls.borrow();
        assert_eq!(calls[1], ["release", "delete", tags[1].as_str(), "--repo", "me/b", "--yes", "--cleanup-tag"]);
        assert_eq!(calls.len(), 3);
    }

    fn viewed(sha: &str) -> String {
        serde_json::json!({ "body": release_notes("x", 1, sha) }).to_string()
    }

    #[test]
    fn download_checks_the_asset_arrived_and_matches_its_sha() {
        let name = bundle_file_name(86_400_000);
        let good = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(b"x"));
        let dir = std::env::temp_dir().join(format!("ow-gh-{}", orbweave_sys::random_u64()));
        let fake = Fake::default().reply(&["release", "view"], true, &viewed(&good), "");
        let gh = GitHub::new("me/b", &fake).unwrap();
        assert!(matches!(gh.download(&name, &dir), Err(Error::Gh(_))));

        std::fs::write(dir.join(&name), b"x").unwrap();
        let fake = Fake::default().reply(&["release", "view"], true, &viewed(&good), "");
        let gh = GitHub::new("me/b", &fake).unwrap();
        assert_eq!(gh.download(&name, &dir).unwrap(), dir.join(&name));
        assert_eq!(fake.calls.borrow()[0][..2], ["release", "view"]);
        assert!(fake.calls.borrow()[1].windows(2).any(|w| w == ["--pattern", name.as_str()]));

        let fake = Fake::default().reply(&["release", "view"], true, &viewed(&"0".repeat(64)), "");
        let gh = GitHub::new("me/b", &fake).unwrap();
        let err = gh.download(&name, &dir).unwrap_err();
        assert!(err.to_string().contains("SHA-256"), "{err}");
        assert!(!dir.join(&name).exists(), "a mismatched download is removed");

        std::fs::write(dir.join(&name), b"x").unwrap();
        let fake = Fake::default().reply(&["release", "view"], true, r#"{"body":"orbweave backup bundle"}"#, "");
        let gh = GitHub::new("me/b", &fake).unwrap();
        assert!(gh.download(&name, &dir).unwrap_err().to_string().contains("no SHA-256"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shared_settings_live_in_one_release() {
        let dir = std::env::temp_dir().join(format!("ow-gh-sync-{}", orbweave_sys::random_u64()));
        let own = dir.join("laptop-0001.json");
        let fake = Fake::default().reply(&["repo", "view"], true, "{}", "").reply(&["repo", "view"], true, "PRIVATE\n", "").reply(
            &["release", "upload"],
            false,
            "",
            "release not found",
        );
        GitHub::new("me/b", &fake).unwrap().write_shared("laptop-0001", &own).unwrap();
        assert_eq!(fake.calls.borrow().last().unwrap()[..3], ["release", "create", "sync"]);
        let fake = Fake::default().reply(&["repo", "view"], true, "{}", "").reply(&["repo", "view"], true, "PUBLIC\n", "");
        assert!(GitHub::new("me/b", &fake).unwrap().write_shared("laptop-0001", &own).is_err());
        assert!(fake.calls.borrow().iter().all(|call| call[0] != "release"));
        assert!(GitHub::new("me/b", &fake).unwrap().write_shared("desktop-0001", &own).is_err());

        let fake = Fake::default().reply(&["release", "view"], false, "", "release not found");
        assert!(GitHub::new("me/b", &fake).unwrap().read_shared(&dir).unwrap().is_empty());
        let fake = Fake::default().reply(&["release", "view"], false, "", "HTTP 500");
        assert!(GitHub::new("me/b", &fake).unwrap().read_shared(&dir).is_err());
        let assets =
            r#"{"assets":[{"name":"laptop-0001.json","size":10},{"name":"../x.json","size":1},{"name":"huge-0001.json","size":99999999}]}"#;
        let fake = Fake::default().reply(&["release", "view"], true, assets, "");
        let found = GitHub::new("me/b", &fake).unwrap().read_shared(&dir).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1.as_ref().unwrap(), &own);
        assert!(found[1].1.is_err());
        assert_eq!(fake.calls.borrow().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn command_failures_carry_stderr() {
        let fake = Fake::default().reply(&["release", "list"], false, "", "HTTP 500: boom");
        let err = GitHub::new("me/b", &fake).unwrap().list().unwrap_err();
        assert!(err.to_string().contains("HTTP 500"));
    }
}
