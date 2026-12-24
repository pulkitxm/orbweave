#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::path::Path;

#[cfg(unix)]
pub use unix::{IpcListener, IpcStream, current_uid};
#[cfg(windows)]
pub use windows::{IpcListener, IpcStream};

pub const SOCKET_FILE: &str = "ipc.sock";
pub const MAX_SOCKET_PATH: usize = 100;

fn short_digest(path: &Path) -> String {
    let digest = orbweave_sys::sha256(path.to_string_lossy().as_bytes());
    orbweave_sys::hash::hex(&digest[..8])
}

#[cfg(unix)]
pub fn endpoint_name(run_dir: &Path) -> String {
    let direct = run_dir.join(SOCKET_FILE);
    let direct = direct.to_string_lossy();
    if direct.len() <= MAX_SOCKET_PATH {
        return direct.into_owned();
    }
    let base =
        std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(format!("orbweave-{}.sock", short_digest(run_dir))).to_string_lossy().into_owned()
}

#[cfg(windows)]
pub fn endpoint_name(run_dir: &Path) -> String {
    format!(r"\\.\pipe\orbweave-{}", short_digest(run_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_names_are_stable_and_distinct() {
        let a = endpoint_name(Path::new("/tmp/a/run"));
        assert_eq!(a, endpoint_name(Path::new("/tmp/a/run")));
        assert_ne!(a, endpoint_name(Path::new("/tmp/b/run")));
    }

    #[cfg(unix)]
    #[test]
    fn long_run_dirs_fall_back_to_a_short_socket_path() {
        let short = endpoint_name(Path::new("/tmp/run"));
        assert_eq!(short, "/tmp/run/ipc.sock");
        let long = Path::new("/").join("x".repeat(150));
        let name = endpoint_name(&long);
        assert!(name.len() <= MAX_SOCKET_PATH + 64, "{name}");
        assert!(name.ends_with(".sock"));
        assert!(!name.contains(&"x".repeat(150)));
    }

    #[cfg(windows)]
    #[test]
    fn pipe_names_use_the_pipe_namespace() {
        assert!(endpoint_name(Path::new(r"C:\data\run")).starts_with(r"\\.\pipe\orbweave-"));
    }
}
