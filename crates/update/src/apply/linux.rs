use std::io;
use std::path::Path;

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

fn failed(what: &str, error: io::Error) -> ErrorInfo {
    ErrorInfo::new("apply_failed", format!("{what}: {error}"))
}

pub fn swap_bin(staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    std::fs::hard_link(installed, previous)
        .or_else(|_| std::fs::copy(installed, previous).map(|_| ()))
        .map_err(|e| failed("could not keep the previous build", e))?;
    if let Some(dir) = previous.parent() {
        let _ = orbweave_sys::fsx::sync_dir(dir);
    }
    make_executable(staging).map_err(|e| failed("could not mark the new build executable", e))?;
    orbweave_sys::fsx::replace(staging, installed).map_err(|e| failed("could not move the new build into place", e))?;
    if let Some(dir) = installed.parent() {
        orbweave_sys::fsx::sync_dir(dir).map_err(|e| failed("could not flush the install folder", e))?;
    }
    Ok(())
}

#[cfg(unix)]
pub fn relaunch(installed: &Path, args: &[String]) -> Result<(), ErrorInfo> {
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    let mut command = std::process::Command::new(installed);
    command.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    unsafe {
        command.pre_exec(|| {
            setsid();
            Ok(())
        });
    }
    command.spawn().map(|_| ()).map_err(|e| failed("could not relaunch", e))
}
