pub mod detect;
pub mod devices;
pub mod folder;
pub mod github;

pub use detect::{CloudFolder, Env, Os, Provider};
pub use devices::{Device, DeviceFolder};
pub use folder::FolderDestination;
pub use github::{CommandOutput, GitHub, Runner, SystemRunner};

use crate::error::{Error, Result};
use crate::retention::{from_the_future, parse_bundle_time, select_expired};
use orbweave_core::BackupTarget;
use std::fmt;
use std::path::{Path, PathBuf};

pub const APP_FOLDER: &str = "orbweave";
pub const SYNC_DIR: &str = "sync";
pub const MAX_SHARED_DEVICES: usize = 64;

pub type SharedFiles = Vec<(String, Result<PathBuf>)>;

pub fn shared_name(device: &str) -> String {
    format!("{device}.json")
}

pub fn shared_device(name: &str) -> Option<&str> {
    name.strip_suffix(".json").filter(|id| devices::valid_device_id(id))
}

fn not_shared() -> Error {
    Error::Target("backups on this computer cannot be shared; choose a folder, a cloud drive or GitHub".into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Local,
    Folder(PathBuf),
    Cloud(Provider),
    GitHub(String),
}

impl Target {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if let Some(path) = text.strip_prefix("folder:") {
            if path.is_empty() {
                return Err(Error::Target("folder: needs a path".into()));
            }
            return Ok(Target::Folder(PathBuf::from(path)));
        }
        if let Some(repo) = text.strip_prefix("github:") {
            github::validate_repo(repo)?;
            return Ok(Target::GitHub(repo.to_owned()));
        }
        if text.eq_ignore_ascii_case("local") {
            return Ok(Target::Local);
        }
        if let Some(provider) = Provider::from_name(text) {
            return Ok(Target::Cloud(provider));
        }
        if Path::new(text).is_absolute() {
            return Ok(Target::Folder(PathBuf::from(text)));
        }
        Err(Error::Target(format!(
            "unknown target {text:?}; use local, folder:<path>, icloud, onedrive, dropbox, google-drive, box or github:<owner/repo>"
        )))
    }

    pub fn from_setting(setting: &BackupTarget) -> Self {
        match setting {
            BackupTarget::Local => Target::Local,
            BackupTarget::Icloud => Target::Cloud(Provider::ICloud),
            BackupTarget::OneDrive => Target::Cloud(Provider::OneDrive),
            BackupTarget::Dropbox => Target::Cloud(Provider::Dropbox),
            BackupTarget::GoogleDrive => Target::Cloud(Provider::GoogleDrive),
            BackupTarget::Box => Target::Cloud(Provider::Box),
            BackupTarget::Folder { path } => Target::Folder(PathBuf::from(path)),
            BackupTarget::Github { repo } => Target::GitHub(repo.clone()),
        }
    }

    pub fn to_setting(&self) -> BackupTarget {
        match self {
            Target::Local => BackupTarget::Local,
            Target::Folder(path) => BackupTarget::Folder { path: path.to_string_lossy().into_owned() },
            Target::Cloud(Provider::ICloud) => BackupTarget::Icloud,
            Target::Cloud(Provider::OneDrive) => BackupTarget::OneDrive,
            Target::Cloud(Provider::Dropbox) => BackupTarget::Dropbox,
            Target::Cloud(Provider::GoogleDrive) => BackupTarget::GoogleDrive,
            Target::Cloud(Provider::Box) => BackupTarget::Box,
            Target::GitHub(repo) => BackupTarget::Github { repo: repo.clone() },
        }
    }

    pub fn always_sealed(&self) -> bool {
        matches!(self, Target::GitHub(_))
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Local => f.write_str("local"),
            Target::Folder(path) => write!(f, "folder:{}", path.display()),
            Target::Cloud(provider) => f.write_str(provider.name()),
            Target::GitHub(repo) => write!(f, "github:{repo}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBundle {
    pub name: String,
    pub created_ms: i64,
    pub size: Option<u64>,
}

pub fn check_bundle_name(name: &str) -> Result<i64> {
    if name.contains(['/', '\\']) {
        return Err(Error::Target(format!("{name:?} is not a bundle file name")));
    }
    parse_bundle_time(name).ok_or_else(|| Error::Target(format!("{name:?} is not a bundle file name")))
}

pub trait Destination {
    fn describe(&self) -> String;
    fn upload(&self, bundle: &Path) -> Result<String>;
    fn list(&self) -> Result<Vec<RemoteBundle>>;
    fn download(&self, name: &str, into_dir: &Path) -> Result<PathBuf>;
    fn remove(&self, name: &str) -> Result<()>;

    fn write_shared(&self, _device: &str, _file: &Path) -> Result<()> {
        Err(not_shared())
    }

    fn read_shared(&self, _into_dir: &Path) -> Result<SharedFiles> {
        Err(not_shared())
    }

    fn damaged(&self, _listed: &[RemoteBundle]) -> Vec<String> {
        Vec::new()
    }

    fn expired(&self, keep: usize) -> Result<Vec<String>> {
        let listed = self.list()?;
        let damaged = self.damaged(&listed);
        let names: Vec<String> = listed.into_iter().map(|bundle| bundle.name).collect();
        Ok(expired_of(&names, &damaged, keep, orbweave_sys::now_ms()))
    }

    fn prune(&self, keep: usize) -> Result<Vec<String>> {
        let expired = self.expired(keep)?;
        for name in &expired {
            self.remove(name)?;
        }
        Ok(expired)
    }

    fn list_all(&self) -> Result<Vec<(String, RemoteBundle)>> {
        Ok(self.list()?.into_iter().map(|bundle| (String::new(), bundle)).collect())
    }

    fn latest(&self) -> Result<Option<RemoteBundle>> {
        let now = orbweave_sys::now_ms();
        let listed = self.list()?;
        let real = listed.iter().find(|bundle| !from_the_future(bundle.created_ms, now)).cloned();
        Ok(real.or_else(|| listed.into_iter().next()))
    }
}

fn expired_of(names: &[String], damaged: &[String], keep: usize, now_ms: i64) -> Vec<String> {
    let whole: Vec<String> = names.iter().filter(|name| !damaged.contains(name)).cloned().collect();
    let mut expired = select_expired(&whole, keep, now_ms);
    expired.extend(select_expired(names, keep, now_ms).into_iter().filter(|name| damaged.contains(name)));
    expired
}

pub fn sort_newest_first(bundles: &mut [RemoteBundle]) {
    bundles.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.name.cmp(&a.name)));
}

pub fn resolve(target: &Target, env: &Env) -> Result<Box<dyn Destination>> {
    match target {
        Target::Local => Ok(Box::new(FolderDestination::new(orbweave_sys::paths::backups_dir()))),
        Target::Folder(path) => {
            if !path.is_absolute() {
                return Err(Error::Target(format!("folder target {} must be an absolute path", path.display())));
            }
            if !path.is_dir() {
                return Err(Error::Target(format!(
                    "the folder {} is not there; connect the drive it is on, or choose another destination",
                    path.display()
                )));
            }
            Ok(Box::new(DeviceFolder::new(path.clone(), devices::this_device()?)))
        }
        Target::Cloud(provider) => {
            let found = detect::detect(*provider, env);
            let folder = found.first().ok_or_else(|| Error::Target(format!("{} was not found on this computer", provider.label())))?;
            Ok(Box::new(DeviceFolder::new(folder.path.join(APP_FOLDER), devices::this_device()?)))
        }
        Target::GitHub(repo) => {
            let github = GitHub::new(repo, &devices::this_device()?.id, SystemRunner::default())?;
            github.ensure_private()?;
            Ok(Box::new(github))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse_and_print() {
        for (text, target) in [
            ("local", Target::Local),
            ("icloud", Target::Cloud(Provider::ICloud)),
            ("OneDrive", Target::Cloud(Provider::OneDrive)),
            ("google-drive", Target::Cloud(Provider::GoogleDrive)),
            ("box", Target::Cloud(Provider::Box)),
            ("github:me/backups", Target::GitHub("me/backups".into())),
            ("folder:/tmp/x y", Target::Folder("/tmp/x y".into())),
        ] {
            assert_eq!(Target::parse(text).unwrap(), target, "{text}");
        }
        assert_eq!(Target::parse("github:me/backups").unwrap().to_string(), "github:me/backups");
        assert_eq!(Target::parse("folder:/a/b").unwrap().to_string(), "folder:/a/b");
        assert_eq!(Target::parse("dropbox").unwrap().to_string(), "dropbox");
        assert!(Target::parse("ftp").is_err());
        assert!(Target::parse("github:bad repo").is_err());
        assert!(Target::parse("folder:").is_err());
    }

    #[test]
    fn settings_targets_map_over() {
        assert_eq!(Target::from_setting(&BackupTarget::Icloud), Target::Cloud(Provider::ICloud));
        assert_eq!(Target::from_setting(&BackupTarget::Folder { path: "/x".into() }), Target::Folder("/x".into()));
        assert_eq!(Target::from_setting(&BackupTarget::Local), Target::Local);
        assert_eq!(Target::from_setting(&BackupTarget::Box), Target::Cloud(Provider::Box));
        assert_eq!(Target::from_setting(&BackupTarget::Github { repo: "a/b".into() }), Target::GitHub("a/b".into()));
        for text in ["local", "folder:/x", "icloud", "onedrive", "dropbox", "google-drive", "box", "github:a/b"] {
            let target = Target::parse(text).unwrap();
            assert_eq!(Target::from_setting(&target.to_setting()), target, "{text}");
        }
        assert!(Target::GitHub("a/b".into()).always_sealed());
        assert!(!Target::Local.always_sealed());
    }

    #[test]
    fn bundle_names_are_checked() {
        assert!(check_bundle_name("orbweave-20261224T131530.042Z.owbk").is_ok());
        assert!(check_bundle_name("../orbweave-20261224T131530.042Z.owbk").is_err());
        assert!(check_bundle_name("notes.txt").is_err());
    }

    #[test]
    fn missing_cloud_provider_is_a_clear_error() {
        let env = Env::fake(Os::Linux, std::env::temp_dir().join(format!("ow-nohome-{}", orbweave_sys::random_u64())));
        let err = resolve(&Target::Cloud(Provider::ICloud), &env).err().unwrap();
        assert!(err.to_string().contains("iCloud Drive"));
    }
}
