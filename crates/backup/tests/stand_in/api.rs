use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const API: &str = "https://api.github.com";
const UPLOADS: &str = "https://uploads.github.com";
const FILES: &str = "https://release-assets.githubusercontent.com";

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub login: String,
    pub login_state: String,
    pub token: String,
    pub version: String,
    pub largest_asset: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Fault {
    pub method: String,
    pub path: String,
    pub skip: u32,
    pub times: u32,
    pub mode: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub message: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Asset {
    id: u64,
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Release {
    id: u64,
    tag_name: String,
    name: String,
    body: String,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Repo {
    full_name: String,
    visibility: String,
    archived: bool,
    moved_to: Option<String>,
    releases: Vec<Release>,
}

pub struct Request {
    pub method: String,
    pub url: String,
    pub accept: String,
    pub token: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Whole,
    Cut,
    Drop,
    Hang,
}

pub enum Body {
    Empty,
    Json(Value),
    Bytes(Vec<u8>),
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
    pub mode: Mode,
}

impl Reply {
    fn new(status: u16, body: Body) -> Reply {
        let kind = if matches!(body, Body::Bytes(_)) { "application/octet-stream" } else { "application/json; charset=utf-8" };
        Reply { status, headers: vec![("Content-Type".into(), kind.into())], body, mode: Mode::Whole }
    }

    fn json(status: u16, body: Value) -> Reply {
        Reply::new(status, Body::Json(body))
    }

    fn error(status: u16, message: &str) -> Reply {
        Reply::json(
            status,
            json!({ "message": message, "documentation_url": "https://docs.github.com/rest", "status": status.to_string() }),
        )
    }

    fn invalid(resource: &str, field: &str, code: &str) -> Reply {
        Reply::json(
            422,
            json!({ "message": "Validation Failed", "errors": [{ "resource": resource, "code": code, "field": field }], "documentation_url": "https://docs.github.com/rest", "status": "422" }),
        )
    }

    fn redirect(status: u16, location: String) -> Reply {
        let mut reply = Reply::new(status, Body::Empty);
        reply.headers.push(("Location".into(), location));
        reply
    }

    pub fn location(&self) -> Option<String> {
        self.headers.iter().find(|(name, _)| name == "Location").map(|(_, value)| value.clone())
    }
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        502 => "Bad Gateway",
        _ => "Error",
    }
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn save(path: &Path, value: &impl Serialize) {
    let partial = path.with_extension("partial");
    std::fs::write(&partial, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    std::fs::rename(partial, path).unwrap();
}

pub fn account(world: &Path) -> Account {
    load(&world.join("account.json")).expect("account.json")
}

struct Server<'a> {
    world: &'a Path,
    account: Account,
}

fn take_fault(world: &Path, request: &Request) -> Option<Fault> {
    let path = world.join("faults.json");
    let mut faults: Vec<Fault> = load(&path).unwrap_or_default();
    let hit = faults.iter_mut().find(|fault| fault.times > 0 && fault.method == request.method && request.url.contains(&fault.path))?;
    let found = if hit.skip > 0 {
        hit.skip -= 1;
        None
    } else {
        hit.times -= 1;
        Some(hit.clone())
    };
    save(&path, &faults);
    found
}

pub fn handle(world: &Path, request: &Request) -> Reply {
    let lock = File::create(world.join("lock")).unwrap();
    lock.lock().unwrap();
    let mut log = File::options().create(true).append(true).open(world.join("requests.log")).unwrap();
    writeln!(log, "{} {}", request.method, request.url).unwrap();
    let server = Server { world, account: account(world) };
    let fault = take_fault(world, request);
    let mode = match fault.as_ref().map(|fault| fault.mode.as_str()) {
        Some("status") => {
            let fault = fault.unwrap();
            if request.url.starts_with(UPLOADS) && fault.status == 502 {
                server.leave_starter(request);
            }
            let mut reply = Reply::error(fault.status, &fault.message);
            reply.headers.extend(fault.headers);
            return reply;
        }
        Some("hang") => return Reply { mode: Mode::Hang, ..Reply::new(200, Body::Empty) },
        Some("drop") => return Reply { mode: Mode::Drop, ..Reply::new(200, Body::Empty) },
        Some("drop-after") => Mode::Drop,
        Some("cut") => Mode::Cut,
        _ => Mode::Whole,
    };
    Reply { mode, ..server.answer(request) }
}

fn git(repo: &Path, args: &[&str], input: &[u8]) -> Option<String> {
    let mut child = Command::new("git")
        .arg("--git-dir")
        .arg(repo)
        .args(args)
        .envs([("GIT_AUTHOR_NAME", "Ada"), ("GIT_AUTHOR_EMAIL", "ada@example.com")])
        .envs([("GIT_COMMITTER_NAME", "Ada"), ("GIT_COMMITTER_EMAIL", "ada@example.com")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("git");
    let _ = child.stdin.take().unwrap().write_all(input);
    let output = child.wait_with_output().unwrap();
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

impl Server<'_> {
    fn folder(&self, name: &str) -> PathBuf {
        self.world.join("repos").join(name.to_ascii_lowercase())
    }

    fn repo(&self, name: &str) -> Option<Repo> {
        let mut repo: Repo = load(&self.folder(name).join("repo.json"))?;
        let git_dir = self.folder(name).join("git");
        for release in repo.releases.iter_mut().filter(|release| !release.draft) {
            release.draft = git(&git_dir, &["rev-parse", "--verify", &format!("refs/tags/{}", release.tag_name)], b"").is_none();
        }
        Some(repo)
    }

    fn store(&self, repo: &Repo) {
        save(&self.folder(&repo.full_name).join("repo.json"), repo);
    }

    fn head(&self, repo: &Repo) -> Option<String> {
        git(&self.folder(&repo.full_name).join("git"), &["rev-parse", "--verify", "refs/heads/main"], b"")
    }

    fn commit(&self, repo: &Repo, name: &str, content: &[u8]) {
        let dir = self.folder(&repo.full_name).join("git");
        let blob = git(&dir, &["hash-object", "-w", "--stdin"], content).unwrap();
        let tree = git(&dir, &["mktree"], format!("100644 blob {blob}\t{name}\n").as_bytes()).unwrap();
        let commit = git(&dir, &["commit-tree", &tree, "-m", "Start"], b"").unwrap();
        git(&dir, &["update-ref", "refs/heads/main", &commit], b"").unwrap();
    }

    fn next_id(&self) -> u64 {
        let path = self.world.join("next-id.json");
        let id = load::<u64>(&path).unwrap_or(1000) + 1;
        save(&path, &id);
        id
    }

    fn create_repo(&self, owner: &str, body: &Value) -> Reply {
        let name = body["name"].as_str().unwrap_or_default();
        let full_name = format!("{owner}/{name}");
        let folder = self.folder(&full_name);
        if folder.exists() {
            let message = "name already exists on this account";
            return Reply::json(
                422,
                json!({ "message": "Repository creation failed.", "errors": [{ "resource": "Repository", "code": "custom", "field": "name", "message": message }], "status": "422" }),
            );
        }
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder.join("git"), &["init", "--bare", "--quiet"], b"").unwrap();
        let visibility = if body["private"] == json!(true) { "private" } else { "public" };
        let repo = Repo { full_name, visibility: visibility.into(), ..Repo::default() };
        if body["auto_init"] == json!(true) {
            self.commit(&repo, "README.md", name.as_bytes());
        }
        self.store(&repo);
        Reply::json(201, repo_json(&repo))
    }

    fn leave_starter(&self, request: &Request) {
        let (path, query) = split_url(&request.url);
        let parts: Vec<&str> = path.split('/').collect();
        let Some(mut repo) = self.repo(&format!("{}/{}", parts[1], parts[2])) else { return };
        let asset = Asset { id: self.next_id(), name: value_of(&query, "name"), state: "starter".into(), size: 0, digest: None };
        if let Some(release) = repo.releases.iter_mut().find(|release| parts[4] == release.id.to_string()) {
            release.assets.push(asset);
        }
        self.store(&repo);
    }

    fn answer(&self, request: &Request) -> Reply {
        let (path, query) = split_url(&request.url);
        if let Some(id) = request.url.strip_prefix(&format!("{FILES}/")) {
            assert!(request.token.is_none(), "the login must not reach the file host");
            return match std::fs::read(self.world.join("assets").join(id)) {
                Ok(bytes) => Reply::new(200, Body::Bytes(bytes)),
                Err(_) => Reply::error(404, "Not Found"),
            };
        }
        if self.account.login_state != "good" || request.token.as_deref() != Some(self.account.token.as_str()) {
            return Reply::error(401, "Bad credentials");
        }
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let parts: Vec<&str> = path.split('/').collect();
        match (request.method.as_str(), parts.as_slice()) {
            ("GET", ["user"]) => Reply::json(200, json!({ "login": self.account.login, "id": 1 })),
            ("POST", ["user", "repos"]) => self.create_repo(&self.account.login, &body),
            ("POST", ["orgs", org, "repos"]) if *org == "example-org" => self.create_repo(org, &body),
            (_, ["repos", owner, name, rest @ ..]) => match self.repo(&format!("{owner}/{name}")) {
                None => Reply::error(404, "Not Found"),
                Some(repo) if repo.moved_to.is_some() => {
                    let status = if request.method == "GET" { 301 } else { 307 };
                    Reply::redirect(status, format!("{API}/repos/{}", [&[repo.moved_to.as_deref().unwrap()], rest].concat().join("/")))
                }
                Some(repo) if repo.archived && request.method != "GET" => Reply::error(403, "Repository was archived so is read-only."),
                Some(repo) => self.in_repo(repo, request, rest, &query, &body),
            },
            _ => Reply::error(404, "Not Found"),
        }
    }

    fn in_repo(&self, mut repo: Repo, request: &Request, rest: &[&str], query: &str, body: &Value) -> Reply {
        let git_dir = self.folder(&repo.full_name).join("git");
        let id = |text: &str| text.parse::<u64>().unwrap_or(0);
        match (request.method.as_str(), rest) {
            ("GET", []) => Reply::json(200, repo_json(&repo)),
            ("GET", ["commits"]) => match self.head(&repo) {
                Some(sha) => Reply::json(200, json!([{ "sha": sha }])),
                None => Reply::error(409, "Git Repository is empty."),
            },
            ("PUT", ["contents", file]) => {
                if self.head(&repo).is_some() {
                    return Reply::error(422, "Invalid request.\n\n\"sha\" wasn't supplied.");
                }
                self.commit(&repo, file, b"Backups");
                Reply::json(201, json!({ "content": { "name": file } }))
            }
            ("GET", ["releases"]) => {
                let number = |name: &str, default: usize| value_of(query, name).parse::<usize>().unwrap_or(default);
                let (size, page) = (number("per_page", 30).min(100), number("page", 1));
                let listed = repo.releases.iter().rev().skip(size * (page - 1)).take(size);
                Reply::json(200, listed.map(|release| release_json(&repo, release)).collect())
            }
            ("POST", ["releases"]) => {
                let tag = body["tag_name"].as_str().unwrap_or_default().to_owned();
                let draft = body["draft"] == json!(true);
                let Some(head) = self.head(&repo) else { return Reply::error(422, "Repository is empty.") };
                if !draft && repo.releases.iter().any(|release| !release.draft && release.tag_name == tag) {
                    return Reply::invalid("Release", "tag_name", "already_exists");
                }
                if !draft {
                    git(&git_dir, &["update-ref", &format!("refs/tags/{tag}"), &head], b"").unwrap();
                }
                let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
                let release =
                    Release { id: self.next_id(), tag_name: tag, name: text("name"), body: text("body"), draft, assets: Vec::new() };
                let answer = release_json(&repo, &release);
                repo.releases.push(release);
                self.store(&repo);
                Reply::json(201, answer)
            }
            ("PATCH", ["releases", wanted]) => {
                let Some(at) = repo.releases.iter().position(|release| release.id == id(wanted)) else {
                    return Reply::error(404, "Not Found");
                };
                let tag = repo.releases[at].tag_name.clone();
                if body["draft"] == json!(false) && repo.releases[at].draft {
                    if repo.releases.iter().any(|release| !release.draft && release.tag_name == tag) {
                        return Reply::invalid("Release", "tag_name", "already_exists");
                    }
                    let Some(head) = self.head(&repo) else { return Reply::error(422, "Repository is empty.") };
                    git(&git_dir, &["update-ref", &format!("refs/tags/{tag}"), &head], b"").unwrap();
                    repo.releases[at].draft = false;
                }
                if let Some(text) = body["body"].as_str() {
                    repo.releases[at].body = text.to_owned();
                }
                self.store(&repo);
                Reply::json(200, release_json(&repo, &repo.releases[at]))
            }
            ("DELETE", ["releases", "assets", wanted]) => {
                let before: usize = repo.releases.iter().map(|release| release.assets.len()).sum();
                repo.releases.iter_mut().for_each(|release| release.assets.retain(|asset| asset.id != id(wanted)));
                let after: usize = repo.releases.iter().map(|release| release.assets.len()).sum();
                let _ = std::fs::remove_file(self.world.join("assets").join(wanted));
                self.store(&repo);
                if before == after { Reply::error(404, "Not Found") } else { Reply::new(204, Body::Empty) }
            }
            ("DELETE", ["releases", wanted]) => {
                let before = repo.releases.len();
                repo.releases.retain(|release| release.id != id(wanted));
                self.store(&repo);
                if before == repo.releases.len() { Reply::error(404, "Not Found") } else { Reply::new(204, Body::Empty) }
            }
            ("DELETE", ["git", "refs", "tags", tag]) => {
                let name = format!("refs/tags/{tag}");
                if git(&git_dir, &["rev-parse", "--verify", &name], b"").is_none() {
                    return Reply::error(422, "Reference does not exist");
                }
                git(&git_dir, &["update-ref", "-d", &name], b"").unwrap();
                Reply::new(204, Body::Empty)
            }
            ("GET", ["releases", "assets", wanted]) => {
                let found = repo.releases.iter().flat_map(|release| &release.assets).find(|asset| asset.id == id(wanted));
                match found {
                    None => Reply::error(404, "Not Found"),
                    Some(asset) if request.accept == "application/octet-stream" => Reply::redirect(302, format!("{FILES}/{}", asset.id)),
                    Some(asset) => Reply::json(200, json!(asset)),
                }
            }
            ("POST", ["releases", wanted, "assets"]) => {
                assert!(request.url.starts_with(UPLOADS), "assets go to the upload host");
                let name = value_of(query, "name");
                let size = request.body.len() as u64;
                if size >= self.account.largest_asset {
                    return Reply::invalid("ReleaseAsset", "size", "too_large");
                }
                let Some(at) = repo.releases.iter().position(|release| release.id == id(wanted)) else {
                    return Reply::error(404, "Not Found");
                };
                if repo.releases[at].assets.iter().any(|asset| asset.name == name) {
                    return Reply::invalid("ReleaseAsset", "name", "already_exists");
                }
                let digest = Some(format!("sha256:{}", orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(&request.body))));
                let asset = Asset { id: self.next_id(), name, state: "uploaded".into(), size, digest };
                std::fs::create_dir_all(self.world.join("assets")).unwrap();
                std::fs::write(self.world.join("assets").join(asset.id.to_string()), &request.body).unwrap();
                repo.releases[at].assets.push(asset.clone());
                self.store(&repo);
                Reply::json(201, json!(asset))
            }
            _ => Reply::error(404, "Not Found"),
        }
    }
}

fn split_url(url: &str) -> (String, String) {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.split_once('/').map_or("", |(_, path)| path);
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    (path.to_owned(), query.to_owned())
}

fn value_of(query: &str, wanted: &str) -> String {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| *name == wanted)
        .map(|(_, v)| v.to_owned())
        .unwrap_or_default()
}

fn repo_json(repo: &Repo) -> Value {
    json!({ "full_name": repo.full_name, "private": repo.visibility != "public", "visibility": repo.visibility, "archived": repo.archived, "default_branch": "main" })
}

fn release_json(repo: &Repo, release: &Release) -> Value {
    let mut value = json!(release);
    value["upload_url"] = json!(format!("{UPLOADS}/repos/{}/releases/{}/assets{{?name,label}}", repo.full_name, release.id));
    value
}
