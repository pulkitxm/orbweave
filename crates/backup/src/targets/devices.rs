use super::folder::read_index;
use super::{
    Destination, FolderDestination, MAX_SHARED_DEVICES, RemoteBundle, SYNC_DIR, SharedFiles, check_bundle_name, shared_device, shared_name,
};
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEVICES_DIR: &str = "devices";
pub const BACKUPS_DIR: &str = "backups";
pub const DEVICE_FILE: &str = "device.json";
pub const THIS_DEVICE_FILE: &str = "device.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub os: String,
}

pub fn valid_device_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn this_device_in(data_dir: &Path) -> Result<Device> {
    let path = data_dir.join(THIS_DEVICE_FILE);
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(device) = serde_json::from_slice::<Device>(&bytes)
        && valid_device_id(&device.id)
    {
        return Ok(device);
    }
    let device = Device { id: format!("d{:016x}", orbweave_sys::random_u64()), os: std::env::consts::OS.to_owned() };
    let bytes = serde_json::to_vec_pretty(&device).map_err(|e| Error::Format(e.to_string()))?;
    std::fs::create_dir_all(data_dir)?;
    orbweave_sys::paths::write_atomic(&path, &bytes)?;
    Ok(device)
}

pub fn this_device() -> Result<Device> {
    this_device_in(&orbweave_sys::paths::data_dir())
}

fn not_arrived(name: &str) -> Option<&str> {
    shared_device(name.strip_prefix('.')?.strip_suffix(".icloud")?)
}

fn conflict_copy(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".json")?;
    let end = stem.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))?;
    Some(stem[..end].trim_end_matches('-')).filter(|id| valid_device_id(id))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceFolder {
    root: PathBuf,
    device: Device,
}

impl DeviceFolder {
    pub fn new(root: impl Into<PathBuf>, device: Device) -> Self {
        DeviceFolder { root: root.into(), device }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn device_dir(&self, id: &str) -> PathBuf {
        self.root.join(DEVICES_DIR).join(id)
    }

    pub fn backups_dir(&self, id: &str) -> PathBuf {
        self.device_dir(id).join(BACKUPS_DIR)
    }

    fn own(&self) -> FolderDestination {
        FolderDestination::new(self.backups_dir(&self.device.id))
    }

    pub fn devices(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.root.join(DEVICES_DIR)) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|id| valid_device_id(id))
            .collect();
        ids.sort();
        ids
    }

    fn write_device(&self) -> Result<()> {
        let path = self.device_dir(&self.device.id).join(DEVICE_FILE);
        let bytes = serde_json::to_vec_pretty(&self.device).map_err(|e| Error::Format(e.to_string()))?;
        std::fs::create_dir_all(self.device_dir(&self.device.id))?;
        orbweave_sys::paths::write_atomic(&path, &bytes)?;
        Ok(())
    }

    fn holder(&self, name: &str) -> Option<String> {
        if self.backups_dir(&self.device.id).join(name).is_file() {
            return Some(self.device.id.clone());
        }
        self.devices().into_iter().find(|id| self.known_of(id).iter().any(|bundle| bundle.name == name))
    }

    fn known_of(&self, id: &str) -> Vec<RemoteBundle> {
        let dir = self.backups_dir(id);
        let Some(index) = read_index(&dir) else {
            return FolderDestination::new(dir).list().unwrap_or_default();
        };
        index
            .into_iter()
            .filter(|entry| check_bundle_name(&entry.name).is_ok())
            .map(|entry| RemoteBundle { name: entry.name, created_ms: entry.created_ms, size: Some(entry.size) })
            .collect()
    }
}

impl Destination for DeviceFolder {
    fn describe(&self) -> String {
        self.root.display().to_string()
    }

    fn upload(&self, bundle: &Path) -> Result<String> {
        let name = self.own().upload(bundle)?;
        self.write_device()?;
        Ok(name)
    }

    fn list(&self) -> Result<Vec<RemoteBundle>> {
        self.own().list()
    }

    fn list_all(&self) -> Result<Vec<(String, RemoteBundle)>> {
        let mut all: Vec<(String, RemoteBundle)> = self.list()?.into_iter().map(|bundle| (self.device.id.clone(), bundle)).collect();
        for id in self.devices().into_iter().filter(|id| *id != self.device.id) {
            all.extend(self.known_of(&id).into_iter().map(|bundle| (id.clone(), bundle)));
        }
        all.sort_by(|a, b| b.1.created_ms.cmp(&a.1.created_ms).then_with(|| b.1.name.cmp(&a.1.name)));
        Ok(all)
    }

    fn download(&self, name: &str, into_dir: &Path) -> Result<PathBuf> {
        check_bundle_name(name)?;
        let device = self.holder(name).ok_or_else(|| Error::Target(format!("{name} is not in {}", self.root.display())))?;
        FolderDestination::new(self.backups_dir(&device)).download(name, into_dir)
    }

    fn remove(&self, name: &str) -> Result<()> {
        self.own().remove(name)
    }

    fn damaged(&self, listed: &[RemoteBundle]) -> Vec<String> {
        self.own().damaged(listed)
    }

    fn write_shared(&self, device: &str, file: &Path) -> Result<()> {
        let dir = self.root.join(SYNC_DIR);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(shared_name(device));
        orbweave_sys::paths::clear_unfinished_of(&path);
        orbweave_sys::paths::write_atomic(&path, &std::fs::read(file)?)?;
        Ok(())
    }

    fn read_shared(&self, into_dir: &Path) -> Result<SharedFiles> {
        let entries = match std::fs::read_dir(self.root.join(SYNC_DIR)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        std::fs::create_dir_all(into_dir)?;
        let names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().is_file())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let read = |name: &String| {
            let copy = into_dir.join(name);
            crate::sync::copy_limited(&self.root.join(SYNC_DIR).join(name), &copy).map(|()| copy)
        };
        let named = |wanted: fn(&str) -> Option<&str>| {
            let mut found: Vec<(String, &String)> = names.iter().filter_map(|name| Some((wanted(name)?.to_owned(), name))).collect();
            found.sort();
            found.truncate(MAX_SHARED_DEVICES);
            found
        };
        let mut files: SharedFiles = named(shared_device).into_iter().map(|(id, name)| (id, read(name))).collect();
        for (id, _) in named(not_arrived) {
            if files.iter().all(|(known, _)| *known != id) {
                files.push((id, Err(Error::Format("the file has not arrived from the cloud drive yet".into()))));
            }
        }
        files.extend(named(conflict_copy).into_iter().filter_map(|(id, name)| Some((id, Ok(read(name).ok()?)))));
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retention::bundle_file_name;

    fn temp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ow-devices-{tag}-{}", orbweave_sys::random_u64()))
    }

    fn device(id: &str) -> Device {
        Device { id: id.into(), os: "macos".into() }
    }

    #[test]
    fn device_ids_are_made_once_and_checked() {
        let dir = temp("id");
        let first = this_device_in(&dir).unwrap();
        assert!(valid_device_id(&first.id));
        assert_eq!(this_device_in(&dir).unwrap(), first);
        assert!(!valid_device_id("../x"));
        assert!(!valid_device_id("short"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn conflict_copies_are_read_after_the_real_files_and_late_files_are_named() {
        let root = temp("copies");
        let into = root.join("into");
        let dir = root.join(SYNC_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let copies = [
            "laptop-0001 2.json",
            "laptop-0001 (conflicted copy 2026-12-24).json",
            "laptop-0001 (Ada's conflicted copy).json",
            "laptop-0001-DESKTOP-7.json",
            "laptop-0001.sync-conflict-20261224-101010-ABCDEFG.json",
        ];
        for name in
            copies.into_iter().chain(["laptop-0001.json", "Notes 2.json", "note.json", "laptop-0001 2.txt", ".laptop-0001.json.tmp"])
        {
            std::fs::write(dir.join(name), name).unwrap();
        }
        for name in [".laptop-0001.json.icloud", ".desktop-0001.json.icloud"] {
            std::fs::write(dir.join(name), "bplist").unwrap();
        }
        let machine = DeviceFolder::new(&root, device("tablet-0001"));
        let found = machine.read_shared(&into).unwrap();
        let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids[..2], ["laptop-0001", "desktop-0001"]);
        assert!(ids[2..].iter().all(|id| *id == "laptop-0001") && ids.len() == 2 + copies.len(), "{ids:?}");
        assert_eq!(std::fs::read_to_string(found[0].1.as_ref().unwrap()).unwrap(), "laptop-0001.json");
        assert!(found[1].1.as_ref().unwrap_err().to_string().contains("not arrived"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_files_are_kept_per_machine_and_strays_are_ignored() {
        let root = temp("shared");
        let into = root.join("into");
        let laptop = DeviceFolder::new(&root, device("laptop-0001"));
        assert!(laptop.read_shared(&into).unwrap().is_empty());
        let file = root.join("own");
        std::fs::create_dir_all(&root).unwrap();
        for (id, text) in [("laptop-0001", "one"), ("desktop-0001", "two"), ("laptop-0001", "three")] {
            std::fs::write(&file, text).unwrap();
            laptop.write_shared(id, &file).unwrap();
        }
        let dir = root.join(SYNC_DIR);
        std::fs::write(dir.join("laptop-0001 (conflicted copy).json"), "x").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        std::fs::create_dir(dir.join("folder-0001.json")).unwrap();
        std::fs::write(dir.join("large-0001.json"), vec![0u8; crate::sync::MAX_SHARED_FILE as usize + 1]).unwrap();
        let mut found = laptop.read_shared(&into).unwrap();
        let copy = found.pop().unwrap();
        assert_eq!((copy.0.as_str(), std::fs::read_to_string(copy.1.unwrap()).unwrap().as_str()), ("laptop-0001", "x"));
        assert_eq!(found.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["desktop-0001", "laptop-0001", "large-0001"]);
        assert!(found.pop().unwrap().1.is_err());
        assert_eq!(std::fs::read_to_string(found.pop().unwrap().1.unwrap()).unwrap(), "three");
        assert!(FolderDestination::new(&root).read_shared(&into).is_err());
        assert!(laptop.list_all().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn each_machine_writes_its_own_folder_and_reads_every_index() {
        let root = temp("root");
        let staging = temp("staging");
        std::fs::create_dir_all(&staging).unwrap();
        let laptop = DeviceFolder::new(&root, device("laptop-0001"));
        let desktop = DeviceFolder::new(&root, device("desktop-0001"));
        let mut names = Vec::new();
        for (n, machine) in [(1, &laptop), (2, &desktop), (3, &laptop)] {
            let name = bundle_file_name(n * 3_600_000);
            let path = staging.join(&name);
            std::fs::write(&path, format!("bundle {n}")).unwrap();
            assert_eq!(machine.upload(&path).unwrap(), name);
            names.push(name);
        }
        assert!(root.join("devices/laptop-0001/backups").join(&names[0]).is_file());
        assert!(root.join("devices/laptop-0001/device.json").is_file());
        let index = read_index(&laptop.backups_dir("laptop-0001")).unwrap();
        assert_eq!(index.len(), 2);
        assert_eq!(index[0].sha256.len(), 64);
        assert_eq!(laptop.list().unwrap().len(), 2);
        let all = laptop.list_all().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[1], ("desktop-0001".to_owned(), RemoteBundle { name: names[1].clone(), created_ms: 2 * 3_600_000, size: Some(8) }));
        let fetched = laptop.download(&names[1], &root.join("down")).unwrap();
        assert_eq!(std::fs::read_to_string(fetched).unwrap(), "bundle 2");
        assert_eq!(laptop.prune(1).unwrap(), vec![names[0].clone()]);
        assert_eq!(desktop.list().unwrap().len(), 1, "a machine never prunes another machine's bundles");
        assert_eq!(read_index(&laptop.backups_dir("laptop-0001")).unwrap().len(), 1);
        std::fs::write(root.join("devices/desktop-0001/backups").join(bundle_file_name(9 * 3_600_000)), "stray").unwrap();
        assert_eq!(laptop.list_all().unwrap().len(), 2, "files missing from an index are ignored");
        assert!(laptop.download("../escape.owbk", &root).is_err());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(staging).unwrap();
    }
}
