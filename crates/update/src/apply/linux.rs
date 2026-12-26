use std::io;
use std::path::Path;

use super::{copy_synced, file_failed, remove_path};
use crate::state::ErrorInfo;

pub fn make_executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

pub fn swap_bin(staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    let kept = std::fs::hard_link(installed, previous).or_else(|_| copy_synced(installed, previous));
    let swapped = kept
        .map_err(|e| file_failed("could not keep the previous build", &e))
        .and_then(|()| make_executable(staging).map_err(|e| file_failed("could not mark the new build executable", &e)))
        .and_then(|()| {
            orbweave_sys::fsx::replace(staging, installed).map_err(|e| file_failed("could not move the new build into place", &e))
        });
    if swapped.is_err() {
        let _ = remove_path(previous);
    }
    if let Some(dir) = installed.parent() {
        let _ = orbweave_sys::fsx::sync_dir(dir);
    }
    swapped
}

#[cfg(unix)]
pub fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    unsafe {
        command.pre_exec(|| {
            setsid();
            Ok(())
        });
    }
}
