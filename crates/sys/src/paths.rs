use std::path::PathBuf;

pub const APP_DIR: &str = "orbweave";
pub const RUN_DIR: &str = "run";

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn home_dir() -> PathBuf {
    #[cfg(windows)]
    let home = env_path("USERPROFILE");
    #[cfg(not(windows))]
    let home = env_path("HOME");
    home.unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = env_path("ORBWEAVE_DATA_DIR") {
        return dir;
    }
    platform_data_dir().join(APP_DIR)
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> PathBuf {
    home_dir().join("Library").join("Application Support")
}

#[cfg(target_os = "windows")]
fn platform_data_dir() -> PathBuf {
    env_path("APPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_data_dir() -> PathBuf {
    env_path("XDG_DATA_HOME").unwrap_or_else(|| home_dir().join(".local").join("share"))
}

pub fn run_dir() -> PathBuf {
    data_dir().join(RUN_DIR)
}

pub fn audit_dir() -> PathBuf {
    data_dir().join("audit")
}

pub fn spaces_dir() -> PathBuf {
    data_dir().join("spaces")
}

pub fn backups_dir() -> PathBuf {
    data_dir().join("backups")
}

pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut suffix = [0u8; 6];
    crate::random_bytes(&mut suffix);
    let tmp = path.with_extension(format!("tmp-{}", crate::hash::hex(&suffix)));
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_file() {
        let dir = std::env::temp_dir().join(format!("ow-paths-{}", crate::random_u64()));
        let file = dir.join("a").join("state.json");
        write_atomic(&file, b"one").unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_run_dir_is_inside_the_data_dir_on_every_os() {
        assert_eq!(run_dir(), data_dir().join("run"));
        assert_eq!(audit_dir(), data_dir().join("audit"));
    }

    #[test]
    fn data_dir_ends_with_app_name_without_override() {
        if std::env::var_os("ORBWEAVE_DATA_DIR").is_none() {
            assert!(data_dir().ends_with(APP_DIR));
        }
    }
}
