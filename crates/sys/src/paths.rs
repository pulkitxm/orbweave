use std::path::PathBuf;

pub const APP_DIR: &str = "orbweave";
pub const RUN_DIR: &str = "run";
pub const INSTANCES_DIR: &str = "instances";
const TEMPORARY: &str = "tmp-";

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

pub fn current_exe() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    let exe = still_named(exe);
    Ok(exe)
}

#[cfg(target_os = "linux")]
fn still_named(exe: PathBuf) -> PathBuf {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    match exe.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(name) if !exe.exists() => PathBuf::from(std::ffi::OsString::from_vec(name.to_vec())),
        _ => exe,
    }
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

fn temporary_suffix() -> String {
    let mut suffix = [0u8; 6];
    crate::random_bytes(&mut suffix);
    format!("{TEMPORARY}{}", crate::hash::hex(&suffix))
}

fn owner_only(options: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

pub fn create_private(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    owner_only(std::fs::OpenOptions::new().write(true).create_new(true)).open(path)
}

pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_keeping(path, bytes, None)
}

pub fn write_atomic_keeping(path: &std::path::Path, bytes: &[u8], previous: Option<&std::path::Path>) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = path.with_extension(temporary_suffix());
    let written = create_private(&tmp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    let swapped = written.and_then(|()| {
        match previous.map(|previous| crate::fsx::replace(path, previous)) {
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        crate::fsx::replace(&tmp, path)
    });
    if let Err(error) = swapped {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    let _ = crate::fsx::sync_dir(parent);
    Ok(())
}

pub fn append_line(path: &std::path::Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = owner_only(std::fs::OpenOptions::new().create(true).append(true)).open(path)?;
    let before = file.metadata()?.len();
    let written = file.write_all(format!("{line}\n").as_bytes());
    if written.is_err() {
        let _ = cut(path, before);
    }
    written
}

fn cut(path: &std::path::Path, length: u64) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.set_len(length)
}

pub fn mend_last_line(path: &std::path::Path, whole: impl Fn(&[u8]) -> bool) -> std::io::Result<()> {
    use std::io::Write;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if bytes.last().is_none_or(|last| *last == b'\n') {
        return Ok(());
    }
    let start = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    if !whole(&bytes[start..]) {
        return cut(path, start as u64);
    }
    std::fs::OpenOptions::new().append(true).open(path)?.write_all(b"\n")
}

fn is_temporary(name: &str) -> bool {
    name.rsplit_once('.')
        .and_then(|(_, extension)| extension.strip_prefix(TEMPORARY))
        .is_some_and(|suffix| suffix.len() == 12 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub fn clear_unfinished(dir: &std::path::Path) {
    clear_temporary(dir, |_| true);
}

pub fn clear_unfinished_of(path: &std::path::Path) {
    if let Some(dir) = path.parent() {
        clear_temporary(dir, |left| left.file_stem() == path.file_stem());
    }
}

fn clear_temporary(dir: &std::path::Path, wanted: impl Fn(&std::path::Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().filter(|entry| entry.file_name().to_str().is_some_and(is_temporary) && wanted(&entry.path())) {
        let _ = std::fs::remove_file(entry.path());
    }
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

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-paths-{label}-{}", crate::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[test]
    fn written_files_are_readable_by_their_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = scratch("mode");
        std::fs::write(dir.join("state.json"), b"old").unwrap();
        write_atomic(&dir.join("state.json"), b"new").unwrap();
        append_line(&dir.join("lines.jsonl"), "one").unwrap();
        assert_eq!(mode(&dir.join("state.json")), 0o600);
        assert_eq!(mode(&dir.join("lines.jsonl")), 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file_and_nothing_else() {
        let dir = scratch("fails");
        std::fs::create_dir(dir.join("state.json")).unwrap();
        std::fs::write(dir.join("state.json").join("inside"), b"kept").unwrap();
        assert!(write_atomic(&dir.join("state.json"), b"new").is_err());
        assert_eq!(names(&dir), ["state.json"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_file_before_the_last_write_is_kept_when_asked() {
        let dir = scratch("previous");
        let (file, previous) = (dir.join("state.json"), dir.join("state.previous.json"));
        write_atomic_keeping(&file, b"one", Some(&previous)).unwrap();
        assert!(!previous.exists());
        write_atomic_keeping(&file, b"two", Some(&previous)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(std::fs::read(&previous).unwrap(), b"one");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_line_cut_short_is_dropped_and_a_whole_one_is_finished() {
        let dir = scratch("mend");
        let file = dir.join("lines.jsonl");
        let whole = |line: &[u8]| line.ends_with(b"}");
        std::fs::write(&file, b"{1}\n{2").unwrap();
        mend_last_line(&file, whole).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"{1}\n");
        std::fs::write(&file, b"{1}\n{2}").unwrap();
        mend_last_line(&file, whole).unwrap();
        append_line(&file, "{3}").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"{1}\n{2}\n{3}\n");
        mend_last_line(&dir.join("missing"), whole).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_unfinished_writes_are_cleared() {
        let dir = scratch("clear");
        for name in ["state.json", "state.tmp-0123456789ab", "notes.tmp-old", "tmp-0123456789ab"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        clear_unfinished(&dir);
        assert_eq!(names(&dir), ["notes.tmp-old", "state.json", "tmp-0123456789ab"]);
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
