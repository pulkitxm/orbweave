use std::path::PathBuf;

pub const APP_DIR: &str = "orbweave";
pub const RUN_DIR: &str = "run";
pub const INSTANCES_DIR: &str = "instances";

static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn select_data_dir(path: &std::path::Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("--data-dir {} must be an absolute path", path.display()));
    }
    match DATA_DIR.get() {
        Some(current) if current != path => Err(format!("data dir {} is already selected", current.display())),
        _ => {
            let _ = DATA_DIR.set(path.to_path_buf());
            Ok(())
        }
    }
}

pub fn selected_data_dir() -> Option<&'static std::path::Path> {
    DATA_DIR.get().map(PathBuf::as_path)
}

pub fn valid_instance(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub fn select_instance(name: &str) -> Result<(), String> {
    if !valid_instance(name) {
        return Err(format!("instance name {name} must be 1 to 40 lowercase letters, digits, - or _"));
    }
    match INSTANCE.get() {
        Some(current) if current != name => Err(format!("instance {current} is already selected")),
        _ => {
            let _ = INSTANCE.set(name.to_owned());
            Ok(())
        }
    }
}

pub fn instance() -> Option<&'static str> {
    INSTANCE.get().map(String::as_str)
}

pub fn instance_dir(base: &std::path::Path, name: &str) -> PathBuf {
    base.join(INSTANCES_DIR).join(name)
}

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

pub fn default_data_dir() -> PathBuf {
    platform_data_dir().join(APP_DIR)
}

pub fn data_dir() -> PathBuf {
    let base =
        selected_data_dir().map(std::path::Path::to_path_buf).or_else(|| env_path("ORBWEAVE_DATA_DIR")).unwrap_or_else(default_data_dir);
    match instance() {
        Some(name) => instance_dir(&base, name),
        None => base,
    }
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
    data_dir().join("run")
}

pub fn spaces_dir() -> PathBuf {
    data_dir().join("spaces")
}

pub fn backups_dir() -> PathBuf {
    data_dir().join("backups")
}

pub fn audit_dir() -> PathBuf {
    data_dir().join("audit")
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
    fn run_files_live_under_the_data_dir_on_every_os() {
        assert_eq!(run_dir(), data_dir().join("run"));
    }

    #[test]
    fn data_dir_ends_with_app_name_without_override() {
        if std::env::var_os("ORBWEAVE_DATA_DIR").is_none() {
            assert!(data_dir().ends_with(APP_DIR));
        }
    }
    #[test]
    fn audit_files_live_under_the_data_dir() {
        assert_eq!(run_dir().parent(), audit_dir().parent());
        assert_eq!(audit_dir(), data_dir().join("audit"));
        assert_eq!(run_dir().file_name().and_then(|name| name.to_str()), Some(RUN_DIR));
    }

    #[test]
    fn a_selected_data_dir_must_be_absolute() {
        assert!(select_data_dir(std::path::Path::new("relative/dir")).is_err());
        assert!(default_data_dir().ends_with(APP_DIR));
    }

    #[test]
    fn instances_get_their_own_folder_inside_the_data_dir() {
        assert!(valid_instance("work"));
        assert!(valid_instance("ci-2"));
        assert!(!valid_instance(""));
        assert!(!valid_instance("../x"));
        assert!(!valid_instance("Work"));
        let base = std::path::Path::new("/data/orbweave");
        assert_eq!(instance_dir(base, "work"), base.join("instances").join("work"));
        assert!(select_instance("../escape").is_err());
    }
}
