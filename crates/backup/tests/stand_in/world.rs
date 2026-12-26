#![allow(dead_code)]

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TOKEN: &str = "stand-in-token-never-printed";

pub struct World {
    pub root: PathBuf,
}

impl World {
    pub fn new(label: &str) -> World {
        let root = std::env::temp_dir().join(format!("ow-gh-{label}-{:08x}", orbweave_sys::random_u64() as u32));
        std::fs::create_dir_all(root.join("repos")).unwrap();
        let world = World { root };
        world.account(json!({}));
        world
    }

    pub fn account(&self, change: Value) {
        let mut account =
            json!({ "login": "ada", "login_state": "good", "token": TOKEN, "version": "2.89.0", "largest_asset": 2u64 << 30 });
        for (key, value) in change.as_object().unwrap() {
            account[key] = value.clone();
        }
        std::fs::write(self.root.join("account.json"), account.to_string()).unwrap();
    }

    pub fn faults(&self, faults: Value) {
        std::fs::write(self.root.join("faults.json"), faults.to_string()).unwrap();
    }

    pub fn folder(&self, repo: &str) -> PathBuf {
        self.root.join("repos").join(repo)
    }

    pub fn repo(&self, repo: &str) -> Value {
        std::fs::read(self.folder(repo).join("repo.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(Value::Null)
    }

    pub fn change_repo(&self, repo: &str, change: impl FnOnce(&mut Value)) {
        let mut value = self.repo(repo);
        change(&mut value);
        std::fs::write(self.folder(repo).join("repo.json"), value.to_string()).unwrap();
    }

    pub fn empty_repo(&self, repo: &str, visibility: &str) {
        std::fs::create_dir_all(self.folder(repo)).unwrap();
        self.git(repo, &["init", "--bare", "--quiet"]);
        let value = json!({ "full_name": repo, "visibility": visibility });
        std::fs::write(self.folder(repo).join("repo.json"), value.to_string()).unwrap();
    }

    pub fn git(&self, repo: &str, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("--git-dir")
            .arg(self.folder(repo).join("git"))
            .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    pub fn tags(&self, repo: &str) -> Vec<String> {
        self.git(repo, &["tag", "--list"]).lines().map(str::to_owned).collect()
    }

    pub fn requests(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("requests.log")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    pub fn forget_requests(&self) {
        let _ = std::fs::remove_file(self.root.join("requests.log"));
    }

    pub fn assets(&self, repo: &str) -> Vec<(String, PathBuf)> {
        let releases = self.repo(repo)["releases"].as_array().cloned().unwrap_or_default();
        let assets = releases.iter().flat_map(|release| release["assets"].as_array().cloned().unwrap_or_default());
        assets.map(|asset| (asset["name"].as_str().unwrap().to_owned(), self.root.join("assets").join(asset["id"].to_string()))).collect()
    }

    pub fn install(&self, stand_in: &Path) -> PathBuf {
        let bin = self.root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(stand_in, bin.join("gh")).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(stand_in, bin.join("gh.exe")).unwrap();
        bin
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
