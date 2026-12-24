use std::path::Path;
use std::process::Command;

use crate::state::ErrorInfo;

fn failed(what: &str, error: impl std::fmt::Display) -> ErrorInfo {
    ErrorInfo::new("apply_failed", format!("{what}: {error}"))
}

pub fn stage_bundle(zip: &Path, staging: &Path, signer: Option<&str>) -> Result<(), ErrorInfo> {
    let extract = staging.with_extension("extract");
    super::remove_path(&extract).map_err(|e| failed("could not clear the extract folder", e))?;
    std::fs::create_dir_all(&extract).map_err(|e| failed("could not create the extract folder", e))?;
    let output =
        Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(zip).arg(&extract).output().map_err(|e| failed("could not run ditto", e))?;
    if !output.status.success() {
        let _ = super::remove_path(&extract);
        return Err(failed("ditto", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let bundles: Vec<_> = std::fs::read_dir(&extract)
        .map_err(|e| failed("could not read the extracted archive", e))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "app"))
        .collect();
    let [bundle] = bundles.as_slice() else {
        let _ = super::remove_path(&extract);
        return Err(failed("archive", "the archive must hold exactly one app bundle"));
    };
    std::fs::rename(bundle, staging).map_err(|e| failed("could not move the bundle into the staging slot", e))?;
    let _ = super::remove_path(&extract);
    if let Err(e) = orbweave_sys::codesign::verify_same_signer(staging, signer) {
        let _ = super::remove_path(staging);
        return Err(ErrorInfo::new("code_signature", e.to_string()));
    }
    orbweave_sys::fsx::strip_quarantine(staging).map_err(|e| failed("could not remove the quarantine flag", e))?;
    Ok(())
}

pub fn swap_bundle(staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    orbweave_sys::fsx::swap(staging, installed).map_err(|e| failed("could not swap the app bundle", e))?;
    std::fs::rename(staging, previous).map_err(|e| failed("could not keep the previous bundle", e))
}

pub fn restore_bundle(installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    orbweave_sys::fsx::swap(previous, installed).map_err(|e| failed("could not swap the previous bundle back", e))?;
    super::remove_path(previous).map_err(|e| failed("could not remove the failed bundle", e))
}

pub fn relaunch(bundle: &Path, args: &[String]) -> Result<(), ErrorInfo> {
    Command::new("/usr/bin/open")
        .arg("-n")
        .arg(bundle)
        .arg("--args")
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| failed("could not relaunch", e))
}
