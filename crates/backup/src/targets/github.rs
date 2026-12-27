use super::{
    Destination, MAX_SHARED_DEVICES, RemoteBundle, SYNC_DIR, SharedFiles, check_bundle_name, expired_of, shared_device, sort_newest_first,
};
use crate::bundle::EXTENSION;
use crate::error::{Error, Result};
use crate::retention::DAY_MS;
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const GH: &str = "gh";
pub const FILE_LIMIT: u64 = 2 << 30;
const RELEASE_KIND: &str = "orbweave backup bundle";
const SHA_LINE: &str = "sha256: ";
const DEVICE_LINE: &str = "device: ";
const SYNC_NOTES: &str = "Settings that your machines share. Each machine replaces only its own file.";
const REPO_DESCRIPTION: &str = "orbweave browser backups";
const FIRST_FILE: &str = "README.md";
const FIRST_FILE_BASE64: &str = "T3Jid2VhdmUgYmFja3Vwcwo=";
const UPLOADS: &str = "https://uploads.github.com/";
const PAGE: usize = 100;
const MAX_PAGES: usize = 20;
const PATIENCE: Duration = Duration::from_secs(60);
const SLOWEST_BYTES_PER_SECOND: u64 = 50_000;
const PAUSES: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(9)];
const SHARED_LOOKS: usize = 10;
const LONGEST_PAUSE: Duration = Duration::from_secs(90);
const UNKNOWN_PAUSE: Duration = Duration::from_secs(60);
const QUIET: [(&str, &str); 9] = [
    ("GH_DEBUG", ""),
    ("DEBUG", ""),
    ("GH_FORCE_TTY", ""),
    ("GH_PAGER", ""),
    ("CLICOLOR_FORCE", "0"),
    ("NO_COLOR", "1"),
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

pub trait Runner {
    fn run(&self, args: &[String], output: Option<&Path>, bytes: u64) -> io::Result<CommandOutput>;

    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

#[derive(Debug, Clone)]
pub struct SystemRunner {
    pub program: PathBuf,
    pub patience: Duration,
    pub env: Vec<(OsString, OsString)>,
}

impl Default for SystemRunner {
    fn default() -> Self {
        SystemRunner {
            program: locate(GH).unwrap_or_else(|| PathBuf::from(GH)),
            patience: PATIENCE,
            env: QUIET.iter().map(|(name, value)| (name.into(), value.into())).collect(),
        }
    }
}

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

fn read_in_background(source: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut source) = source {
            let _ = source.read_to_end(&mut bytes);
        }
        let _ = sender.send(bytes);
    });
    receiver
}

#[cfg(windows)]
fn without_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn without_window(_command: &mut Command) {}

impl Runner for SystemRunner {
    fn run(&self, args: &[String], output: Option<&Path>, bytes: u64) -> io::Result<CommandOutput> {
        let limit = self.patience + Duration::from_secs(bytes / SLOWEST_BYTES_PER_SECOND);
        let started = Instant::now();
        let stdout = match output {
            Some(path) => Stdio::from(File::create(path)?),
            None => Stdio::piped(),
        };
        let mut command = orbweave_sys::process::command(&self.program);
        command.args(args).envs(self.env.iter().map(|(name, value)| (name, value)));
        command.stdin(Stdio::null()).stdout(stdout).stderr(Stdio::piped());
        without_window(&mut command);
        let mut child = command.spawn()?;
        let stdout = read_in_background(child.stdout.take());
        let stderr = read_in_background(child.stderr.take());
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if started.elapsed() > limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        let rest =
            |stream: mpsc::Receiver<Vec<u8>>| stream.recv_timeout(self.patience).map_err(|_| io::Error::from(io::ErrorKind::TimedOut));
        Ok(CommandOutput { success: status.success(), stdout: rest(stdout)?, stderr: String::from_utf8_lossy(&rest(stderr)?).into_owned() })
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

pub fn release_notes(name: &str, device: &str, size: u64, sha256: &str) -> String {
    let time = tag_of(name).strip_prefix("orbweave-").unwrap_or(tag_of(name));
    format!("time: {time}\nkind: {RELEASE_KIND}\n{DEVICE_LINE}{device}\nsize: {size} bytes\n{SHA_LINE}{sha256}\n")
}

fn unfinished_notes(device: &str) -> String {
    format!("kind: {RELEASE_KIND}, not finished\n{DEVICE_LINE}{device}\n")
}

fn note<'a>(notes: &'a str, label: &str) -> Option<&'a str> {
    notes.lines().find_map(|line| line.trim().strip_prefix(label)).map(str::trim)
}

pub fn notes_sha256(notes: &str) -> Option<String> {
    note(notes, SHA_LINE).map(str::to_ascii_lowercase).filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Stop,
    Retry,
    After(Duration),
}

#[derive(Debug)]
struct Trouble {
    error: Error,
    next: Next,
    status: u16,
}

impl Trouble {
    fn stop(error: Error) -> Self {
        Trouble { error, next: Next::Stop, status: 0 }
    }

    fn retry(message: &str) -> Self {
        Trouble { error: Error::Gh(message.into()), next: Next::Retry, status: 0 }
    }
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        Trouble::stop(error.into())
    }
}

type Attempt<T> = std::result::Result<T, Trouble>;

#[derive(Debug, Default)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn read_head(source: &mut impl BufRead) -> Option<Reply> {
        let mut line = String::new();
        source.read_line(&mut line).ok()?;
        let status = line.strip_prefix("HTTP/")?.split_whitespace().nth(1)?.parse().ok()?;
        let mut headers = Vec::new();
        loop {
            line.clear();
            if source.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let text = line.trim_end();
            if text.is_empty() {
                return Some(Reply { status, headers, body: Vec::new() });
            }
            let (name, value) = text.split_once(':')?;
            headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Attempt<Value> {
        serde_json::from_slice(&self.body).map_err(|_| Trouble::retry("GitHub sent an answer that is damaged or incomplete; try again"))
    }

    fn messages(&self) -> String {
        let body: Value = serde_json::from_slice(&self.body).unwrap_or(Value::Null);
        let errors = body["errors"].as_array().into_iter().flatten().flat_map(|error| [&error["code"], &error["message"]]);
        let texts: Vec<&str> = [&body["message"]].into_iter().chain(errors).filter_map(Value::as_str).collect();
        texts.join(", ")
    }

    fn says(&self, text: &str) -> bool {
        self.messages().to_ascii_lowercase().contains(text)
    }

    fn pause(&self) -> Option<Duration> {
        let number = |name: &str| self.header(name).and_then(|text| text.parse::<u64>().ok());
        let spent = number("x-ratelimit-remaining") == Some(0);
        if !(self.status == 429
            || self.status == 403 && (spent || self.header("retry-after").is_some() || self.says("rate limit") || self.says("abuse")))
        {
            return None;
        }
        if let Some(seconds) = number("retry-after") {
            return Some(Duration::from_secs(seconds));
        }
        let now = u64::try_from(orbweave_sys::now_ms() / 1000).unwrap_or(0);
        number("x-ratelimit-reset")
            .filter(|_| spent)
            .map(|reset| Duration::from_secs(reset.saturating_sub(now) + 1))
            .or(Some(UNKNOWN_PAUSE))
    }
}

fn in_words(pause: Duration) -> String {
    match pause.as_secs().div_ceil(60) {
        0 | 1 => "a minute".into(),
        minutes => format!("{minutes} minutes"),
    }
}

fn unreachable(stderr: &str) -> Trouble {
    let lower = stderr.to_ascii_lowercase();
    if ["gh auth login", "gh_token environment variable", "not logged"].iter().any(|text| lower.contains(text)) {
        return Trouble::stop(Error::GhNotLoggedIn("no account is saved for github.com".into()));
    }
    if ["unknown flag", "unknown command", "unknown shorthand"].iter().any(|text| lower.contains(text)) {
        return Trouble::stop(Error::Gh("the installed GitHub CLI is too old; update it from https://cli.github.com and try again".into()));
    }
    if lower.contains("x509") || lower.contains("certificate") {
        return Trouble::stop(Error::Gh(
            "the connection to GitHub is not trusted; check the clock, the proxy and the certificates of this computer".into(),
        ));
    }
    Trouble::retry("the connection to GitHub failed or broke off; check the internet connection and try again")
}

#[derive(Debug, Clone)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    digest: Option<String>,
    uploaded: bool,
}

impl Asset {
    fn from(value: &Value) -> Option<Asset> {
        Some(Asset {
            id: value["id"].as_u64()?,
            name: value["name"].as_str()?.to_owned(),
            size: value["size"].as_u64()?,
            digest: value["digest"].as_str().and_then(|text| text.strip_prefix("sha256:")).map(str::to_owned),
            uploaded: value["state"] == "uploaded",
        })
    }

    fn shared_by(&self) -> Option<&str> {
        let (device, turn) = self.name.strip_suffix(".json")?.rsplit_once('.')?;
        (turn.len() == 16 && turn.bytes().all(|b| b.is_ascii_hexdigit())).then_some(device).filter(|id| super::devices::valid_device_id(id))
    }
}

#[derive(Debug, Clone)]
struct Release {
    id: u64,
    tag: String,
    draft: bool,
    notes: String,
    upload_url: String,
    assets: Vec<Asset>,
}

impl Release {
    fn from(value: &Value) -> Option<Release> {
        Some(Release {
            id: value["id"].as_u64()?,
            tag: value["tag_name"].as_str()?.to_owned(),
            draft: value["draft"] == true,
            notes: value["body"].as_str().unwrap_or_default().to_owned(),
            upload_url: value["upload_url"].as_str()?.split('{').next()?.to_owned(),
            assets: value["assets"].as_array()?.iter().filter_map(Asset::from).collect(),
        })
    }

    fn device(&self) -> &str {
        note(&self.notes, DEVICE_LINE).unwrap_or("unknown")
    }

    fn bundle(&self) -> Option<(RemoteBundle, &Asset, String)> {
        let name = format!("{}.{EXTENSION}", self.tag);
        let created_ms = check_bundle_name(&name).ok()?;
        let asset = self.assets.iter().find(|asset| asset.uploaded && asset.name == name)?;
        let sha256 = notes_sha256(&self.notes)?;
        Some((RemoteBundle { name, created_ms, size: Some(asset.size) }, asset, sha256))
    }

    fn started_ms(&self) -> Option<i64> {
        note(&self.notes, "kind: ").filter(|kind| kind.starts_with(RELEASE_KIND))?;
        check_bundle_name(&format!("{}.{EXTENSION}", self.tag)).ok()
    }
}

fn changed_bundles(releases: &[Release]) -> Vec<String> {
    let bundles = releases.iter().filter_map(Release::bundle);
    bundles
        .filter(|(_, asset, sha256)| asset.digest.as_ref().is_some_and(|digest| digest != sha256))
        .map(|(bundle, _, _)| bundle.name)
        .collect()
}

pub struct GitHub<R: Runner> {
    repo: String,
    device: String,
    runner: R,
}

impl<R: Runner> GitHub<R> {
    pub fn new(repo: &str, device: &str, runner: R) -> Result<Self> {
        validate_repo(repo)?;
        Ok(GitHub { repo: repo.to_owned(), device: device.to_owned(), runner })
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    fn keep_trying<T>(&self, mut attempt: impl FnMut() -> Attempt<T>) -> Result<T> {
        for pause in PAUSES {
            let trouble = match attempt() {
                Ok(value) => return Ok(value),
                Err(trouble) => trouble,
            };
            match trouble.next {
                Next::Retry => self.runner.pause(pause),
                Next::After(wanted) if wanted <= LONGEST_PAUSE => self.runner.pause(wanted.max(pause)),
                Next::After(_) | Next::Stop => return Err(trouble.error),
            }
        }
        attempt().map_err(|trouble| trouble.error)
    }

    fn send(&self, method: &str, path: &str, extra: &[&str], output: Option<&Path>, bytes: u64) -> Attempt<Reply> {
        let args: Vec<String> = ["api", "--hostname", "github.com", "--include", "--method", method]
            .iter()
            .chain(extra)
            .chain([&path])
            .map(|arg| (*arg).to_owned())
            .collect();
        let ran = self.runner.run(&args, output, bytes).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound if output.and_then(Path::parent).is_none_or(Path::is_dir) => Trouble::stop(Error::GhMissing),
            io::ErrorKind::TimedOut => {
                Trouble::stop(Error::Gh("GitHub did not answer in time; check the internet connection and try again".into()))
            }
            _ => Trouble::from(error),
        })?;
        let reply = match output {
            Some(path) => keep_body(path)?,
            None => {
                let mut source = ran.stdout.as_slice();
                Reply::read_head(&mut source).map(|head| Reply { body: source.to_vec(), ..head })
            }
        };
        let Some(reply) = reply else { return Err(unreachable(&ran.stderr)) };
        if !(200..300).contains(&reply.status) {
            return Err(self.refused(&reply));
        }
        if !ran.success {
            return Err(unreachable(&ran.stderr));
        }
        Ok(reply)
    }

    fn refused(&self, reply: &Reply) -> Trouble {
        let repo = &self.repo;
        let mut next = Next::Stop;
        let error = if let Some(pause) = reply.pause() {
            next = Next::After(pause);
            Error::Gh(format!("GitHub limits how many requests an account can make; try again in {}", in_words(pause)))
        } else {
            match reply.status {
                401 => Error::GhNotLoggedIn(
                    "GitHub did not accept the saved login, it may have expired; if GH_TOKEN or GITHUB_TOKEN is set, replace that token"
                        .into(),
                ),
                403 if reply.header("x-github-sso").is_some() => Error::Gh(format!(
                    "the organization of {repo} wants single sign-on for this login; run `gh auth refresh` and authorize the organization"
                )),
                403 if reply.says("archived") => {
                    Error::Gh(format!("{repo} is archived and read-only; unarchive it in its GitHub settings or choose another repository"))
                }
                403 => Error::Gh(format!(
                    "the GitHub account may not change {repo}; use an account that can write to it, or run `gh auth refresh --scopes repo`"
                )),
                404 => Error::Target(format!(
                    "{repo} was not found on GitHub; it does not exist or the account in use cannot see or change it, check with `gh auth status`"
                )),
                413 => too_large(),
                422 if reply.says("too_large") || reply.says("size") => too_large(),
                500.. => {
                    next = Next::Retry;
                    Error::Gh(format!(
                        "GitHub has a problem right now (HTTP {}); try again later, https://www.githubstatus.com shows its state",
                        reply.status
                    ))
                }
                status => Error::Gh(format!("GitHub refused the request for {repo} (HTTP {status}); check the repository on github.com")),
            }
        };
        Trouble { error, next, status: reply.status }
    }

    fn get(&self, path: &str) -> Attempt<Value> {
        self.send("GET", path, &[], None, 0)?.json()
    }

    fn delete(&self, path: &str, gone: &[u16]) -> Attempt<()> {
        match self.send("DELETE", path, &[], None, 0) {
            Err(trouble) if !gone.contains(&trouble.status) => Err(trouble),
            _ => Ok(()),
        }
    }

    pub fn login(&self) -> Result<String> {
        self.keep_trying(|| {
            let user = self.get("user")?;
            user["login"].as_str().map(str::to_owned).ok_or_else(|| Trouble::retry("GitHub did not say which account is in use; try again"))
        })
    }

    fn found_private(&self) -> Attempt<bool> {
        let repo = match self.get(&format!("repos/{}", self.repo)) {
            Ok(repo) => repo,
            Err(trouble) if trouble.status == 404 => return Ok(false),
            Err(trouble) => return Err(trouble),
        };
        let name = repo["full_name"].as_str().unwrap_or_default();
        if !name.eq_ignore_ascii_case(&self.repo) {
            return Err(Trouble::stop(Error::Target(format!(
                "{} has moved on GitHub; add the repository again under its new name with `orbweave backup target add github --repo <owner/name>`",
                self.repo
            ))));
        }
        let visibility = repo["visibility"].as_str().unwrap_or(if repo["private"] == true { "private" } else { "public" });
        if repo["private"] != true || visibility != "private" {
            return Err(Trouble::stop(Error::Target(format!(
                "refusing to use {} because it is {visibility}; make it private in its GitHub settings or choose another repository",
                self.repo
            ))));
        }
        Ok(true)
    }

    pub fn ensure_private(&self) -> Result<bool> {
        self.keep_trying(|| self.found_private())
    }

    pub fn ensure_repo(&self) -> Result<bool> {
        self.keep_trying(|| self.ready())
    }

    fn ready(&self) -> Attempt<bool> {
        if self.found_private()? {
            return Ok(false);
        }
        let user = self.get("user")?;
        let (owner, name) = self.repo.split_once('/').unwrap_or_default();
        let own = user["login"].as_str().is_some_and(|login| login.eq_ignore_ascii_case(owner));
        let path = if own { "user/repos".to_owned() } else { format!("orgs/{owner}/repos") };
        let (name, about) = (format!("name={name}"), format!("description={REPO_DESCRIPTION}"));
        match self.send("POST", &path, &["-f", &name, "-f", &about, "-F", "private=true", "-F", "auto_init=true"], None, 0) {
            Err(trouble) if trouble.status == 422 => {
                if self.found_private()? {
                    return Ok(false);
                }
                Err(trouble)
            }
            Err(trouble) => Err(trouble),
            Ok(_) if self.found_private()? => Ok(true),
            Ok(_) => Err(Trouble::retry("GitHub has not finished making the repository; try again")),
        }
    }

    fn releases(&self) -> Attempt<Vec<Release>> {
        let mut releases = Vec::new();
        for page in 1..=MAX_PAGES {
            let value = self.get(&format!("repos/{}/releases?per_page={PAGE}&page={page}", self.repo))?;
            let Some(listed) = value.as_array() else {
                return Err(Trouble::retry("GitHub sent a list of backups that could not be read; try again"));
            };
            releases.extend(listed.iter().filter_map(Release::from));
            if listed.len() < PAGE {
                break;
            }
        }
        Ok(releases)
    }

    fn create_release(&self, tag: &str, title: &str, notes: &str, more: &[&str]) -> Attempt<Release> {
        let path = format!("repos/{}/releases", self.repo);
        let (tag, title, notes) = (format!("tag_name={tag}"), format!("name={title}"), format!("body={notes}"));
        let args = [&["-f", tag.as_str(), "-f", title.as_str(), "-f", notes.as_str()], more].concat();
        let made = match self.send("POST", &path, &args, None, 0) {
            Err(trouble) if trouble.status == 422 && self.start_empty_repo()? => self.send("POST", &path, &args, None, 0)?,
            made => made?,
        };
        Release::from(&made.json()?).ok_or_else(|| Trouble::retry("GitHub sent a release that could not be read; try again"))
    }

    fn start_empty_repo(&self) -> Attempt<bool> {
        match self.get(&format!("repos/{}/commits?per_page=1", self.repo)) {
            Ok(_) => return Ok(false),
            Err(trouble) if trouble.status != 409 => return Err(trouble),
            Err(_) => {}
        }
        let content = format!("content={FIRST_FILE_BASE64}");
        let path = format!("repos/{}/contents/{FIRST_FILE}", self.repo);
        match self.send("PUT", &path, &["-f", "message=Start", "-f", &content], None, 0) {
            Err(trouble) if !matches!(trouble.status, 409 | 422) => Err(trouble),
            _ => Ok(true),
        }
    }

    fn send_file(&self, release: &Release, name: &str, file: &Path, size: u64) -> Attempt<Asset> {
        if !release.upload_url.starts_with(UPLOADS) {
            return Err(Trouble::stop(Error::Gh("GitHub named an unknown address for uploads; update orbweave and try again".into())));
        }
        let path = format!("{}?name={name}", release.upload_url);
        let file = file.to_string_lossy();
        let sent = self.send("POST", &path, &["-H", "Content-Type: application/octet-stream", "--input", &file], None, size)?;
        Asset::from(&sent.json()?)
            .filter(|asset| asset.uploaded && asset.size == size)
            .ok_or_else(|| Trouble::retry("the upload to GitHub was not complete; try again"))
    }

    fn fetch(&self, asset: &Asset, to: &Path) -> Attempt<String> {
        let path = format!("repos/{}/releases/assets/{}", self.repo, asset.id);
        let fetched = self.send("GET", &path, &["-H", "Accept: application/octet-stream"], Some(to), asset.size).and_then(|_| {
            if std::fs::metadata(to)?.len() != asset.size {
                return Err(Trouble::retry("the download from GitHub was not complete; try again"));
            }
            let sha256 = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256_file(to)?);
            if asset.digest.as_ref().is_some_and(|digest| *digest != sha256) {
                return Err(Trouble::retry("the download from GitHub was damaged on the way; try again"));
            }
            Ok(sha256)
        });
        if fetched.is_err() {
            let _ = std::fs::remove_file(to);
        }
        fetched
    }

    fn drop_release(&self, release: &Release) -> Attempt<()> {
        self.delete(&format!("repos/{}/releases/{}", self.repo, release.id), &[404])?;
        self.delete(&format!("repos/{}/git/refs/tags/{}", self.repo, release.tag), &[404, 409, 422])
    }

    fn upload_once(&self, name: &str, bundle: &Path, size: u64, sha256: &str) -> Attempt<()> {
        self.ready()?;
        let tag = tag_of(name);
        for release in self.releases()?.into_iter().filter(|release| release.tag == tag) {
            if release.bundle().is_some_and(|(_, _, known)| known == sha256) {
                return Ok(());
            }
            if release.device() != self.device || notes_sha256(&release.notes).is_some() {
                return Err(Trouble::stop(Error::Target("another machine made a backup at the same moment; back up again".into())));
            }
            self.delete(&format!("repos/{}/releases/{}", self.repo, release.id), &[404])?;
        }
        let release = self.create_release(tag, tag, &unfinished_notes(&self.device), &["-F", "draft=true"])?;
        self.send_file(&release, name, bundle, size)?;
        let notes = format!("body={}", release_notes(name, &self.device, size, sha256));
        self.send("PATCH", &format!("repos/{}/releases/{}", self.repo, release.id), &["-f", &notes, "-F", "draft=false"], None, 0)?;
        Ok(())
    }

    fn write_shared_once(&self, device: &str, file: &Path, size: u64) -> Attempt<()> {
        self.ready()?;
        let releases: Vec<Release> = self.releases()?.into_iter().filter(|release| release.tag == SYNC_DIR).collect();
        let release = match releases.iter().min_by_key(|release| (release.draft, release.id)) {
            Some(release) => release.clone(),
            None => self
                .create_release(SYNC_DIR, "Settings sync", SYNC_NOTES, &["-F", "draft=false", "-f", "make_latest=false"])
                .map_err(|trouble| if trouble.status == 422 { Trouble { next: Next::Retry, ..trouble } } else { trouble })?,
        };
        let sent = self.send_file(&release, &format!("{device}.{:016x}.json", orbweave_sys::random_u64()), file, size)?;
        for old in
            releases.iter().flat_map(|release| &release.assets).filter(|asset| asset.id < sent.id && asset.shared_by() == Some(device))
        {
            let _ = self.delete(&format!("repos/{}/releases/assets/{}", self.repo, old.id), &[404]);
        }
        Ok(())
    }

    fn newest_shared(&self) -> Attempt<BTreeMap<String, Asset>> {
        let mut newest: BTreeMap<String, Asset> = BTreeMap::new();
        for asset in self.releases()?.into_iter().filter(|release| release.tag == SYNC_DIR).flat_map(|release| release.assets) {
            let Some(device) = asset.shared_by().filter(|_| asset.uploaded).map(str::to_owned) else { continue };
            if newest.get(&device).is_none_or(|known| known.id < asset.id) {
                newest.insert(device, asset);
            }
        }
        Ok(newest)
    }

    fn read_shared_once(&self, into_dir: &Path) -> Attempt<SharedFiles> {
        if !self.found_private()? {
            return Ok(Vec::new());
        }
        std::fs::create_dir_all(into_dir)?;
        let mut files = BTreeMap::new();
        for _ in 0..SHARED_LOOKS {
            let mut replaced = false;
            for (device, asset) in self.newest_shared()?.into_iter().take(MAX_SHARED_DEVICES) {
                if files.contains_key(&device) {
                    continue;
                }
                if asset.size > crate::sync::MAX_SHARED_FILE {
                    files.insert(device, Err(crate::sync::too_large()));
                    continue;
                }
                let path = into_dir.join(super::shared_name(&device));
                match self.fetch(&asset, &path) {
                    Ok(_) => {
                        files.insert(device, Ok(path));
                    }
                    Err(trouble) if trouble.status == 404 => replaced = true,
                    Err(trouble) => return Err(trouble),
                }
            }
            if !replaced {
                return Ok(files.into_iter().collect());
            }
        }
        Err(Trouble::retry("other machines are changing the shared settings right now; try again"))
    }
}

fn too_large() -> Error {
    Error::Target("GitHub takes files under 2 GB and this backup is larger; choose a folder or a cloud drive for it".into())
}

fn keep_body(path: &Path) -> io::Result<Option<Reply>> {
    let mut source = BufReader::new(File::open(path)?);
    let Some(mut reply) = Reply::read_head(&mut source) else { return Ok(None) };
    if !(200..300).contains(&reply.status) {
        source.take(1 << 20).read_to_end(&mut reply.body)?;
        return Ok(Some(reply));
    }
    let start = source.stream_position()?;
    let mut file = File::options().read(true).write(true).open(path)?;
    let mut chunk = vec![0; 256 * 1024];
    let mut kept = 0;
    loop {
        file.seek(SeekFrom::Start(start + kept))?;
        let count = file.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        file.seek(SeekFrom::Start(kept))?;
        file.write_all(&chunk[..count])?;
        kept += count as u64;
    }
    file.set_len(kept)?;
    Ok(Some(reply))
}

impl<R: Runner> Destination for GitHub<R> {
    fn describe(&self) -> String {
        format!("github:{}", self.repo)
    }

    fn upload(&self, bundle: &Path) -> Result<String> {
        let name = bundle.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        check_bundle_name(&name)?;
        let size = std::fs::metadata(bundle)?.len();
        if size >= FILE_LIMIT {
            return Err(too_large());
        }
        let sha256 = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256_file(bundle)?);
        self.keep_trying(|| self.upload_once(&name, bundle, size, &sha256))?;
        Ok(name)
    }

    fn list(&self) -> Result<Vec<RemoteBundle>> {
        Ok(self.list_all()?.into_iter().filter(|(device, _)| *device == self.device).map(|(_, bundle)| bundle).collect())
    }

    fn list_all(&self) -> Result<Vec<(String, RemoteBundle)>> {
        let releases = self.keep_trying(|| self.releases())?;
        let mut bundles: Vec<RemoteBundle> = releases.iter().filter_map(|release| Some(release.bundle()?.0)).collect();
        sort_newest_first(&mut bundles);
        let device = |name: &str| releases.iter().find(|release| release.tag == tag_of(name)).map(Release::device).unwrap_or("unknown");
        Ok(bundles.into_iter().map(|bundle| (device(&bundle.name).to_owned(), bundle)).collect())
    }

    fn download(&self, name: &str, into_dir: &Path) -> Result<PathBuf> {
        check_bundle_name(name)?;
        std::fs::create_dir_all(into_dir)?;
        let path = into_dir.join(name);
        self.keep_trying(|| {
            let releases = self.releases()?;
            let (_, asset, sha256) = releases
                .iter()
                .filter(|release| release.tag == tag_of(name))
                .find_map(Release::bundle)
                .ok_or_else(|| Trouble::stop(Error::Target(format!("{name} was not found in {}", self.describe()))))?;
            if self.fetch(asset, &path)? != sha256 {
                let _ = std::fs::remove_file(&path);
                return Err(Trouble::stop(Error::Gh(format!(
                    "{name} does not match the SHA-256 in its release notes, so it was changed or damaged; restore another backup"
                ))));
            }
            Ok(())
        })?;
        Ok(path)
    }

    fn remove(&self, name: &str) -> Result<()> {
        check_bundle_name(name)?;
        self.keep_trying(|| {
            for release in self.releases()?.iter().filter(|release| release.tag == tag_of(name)) {
                self.drop_release(release)?;
            }
            Ok(())
        })
    }

    fn damaged(&self, _listed: &[RemoteBundle]) -> Vec<String> {
        self.keep_trying(|| self.releases()).map(|releases| changed_bundles(&releases)).unwrap_or_default()
    }

    fn prune(&self, keep: usize) -> Result<Vec<String>> {
        let releases = self.keep_trying(|| self.releases())?;
        let own: Vec<&Release> = releases.iter().filter(|release| release.device() == self.device).collect();
        let names: Vec<String> = own.iter().filter_map(|release| Some(release.bundle()?.0.name)).collect();
        let now = orbweave_sys::now_ms();
        let expired = expired_of(&names, &changed_bundles(&releases), keep, now);
        let old = now - DAY_MS;
        for release in own {
            let unwanted = match release.bundle() {
                Some((bundle, _, _)) => expired.contains(&bundle.name),
                None => release.started_ms().is_some_and(|started| started < old),
            };
            if unwanted {
                self.keep_trying(|| self.drop_release(release))?;
            }
        }
        Ok(expired)
    }

    fn write_shared(&self, device: &str, file: &Path) -> Result<()> {
        if file.file_name().and_then(|name| name.to_str()).and_then(shared_device) != Some(device) {
            return Err(Error::Target("a shared file is named after its machine".into()));
        }
        let size = std::fs::metadata(file)?.len();
        self.keep_trying(|| self.write_shared_once(device, file, size))
    }

    fn read_shared(&self, into_dir: &Path) -> Result<SharedFiles> {
        self.keep_trying(|| self.read_shared_once(into_dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn notes_carry_the_machine_and_a_valid_sha() {
        let sha = "ab".repeat(32);
        let notes = release_notes("orbweave-20261224T131530.042Z.owbk", "laptop-0001", 12, &sha);
        assert_eq!(
            notes,
            format!("time: 20261224T131530.042Z\nkind: orbweave backup bundle\ndevice: laptop-0001\nsize: 12 bytes\nsha256: {sha}\n")
        );
        assert_eq!(notes_sha256(&notes), Some(sha.clone()));
        assert_eq!(notes_sha256(&format!("size: 1 bytes\r\n  sha256: {}  \r\n", sha.to_uppercase())), Some(sha));
        assert_eq!(notes_sha256(&unfinished_notes("laptop-0001")), None);
        assert_eq!(notes_sha256("sha256: abc"), None);
    }

    #[test]
    fn names_are_checked() {
        assert!(validate_repo(&default_repo("ada")).is_ok());
        for bad in ["not a repo", "ada", "ada/..", "-x/y", "a/b/c", "ada/x?y"] {
            assert!(validate_repo(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn answers_that_break_off_in_the_headers_are_not_answers() {
        for text in ["", "HTTP/2.0 200 OK\nA: b\r\n", "<html>", "HTTP/2.0\n\r\n"] {
            assert!(Reply::read_head(&mut text.as_bytes()).is_none(), "{text:?}");
        }
        let mut source = "HTTP/2.0 403 Forbidden\nRetry-After: 7\r\n\r\nbody".as_bytes();
        let reply = Reply::read_head(&mut source).unwrap();
        assert_eq!((reply.status, reply.pause(), source), (403, Some(Duration::from_secs(7)), b"body".as_slice()));
    }
}
