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
    let moved = std::fs::rename(bundle, staging).map_err(|e| failed("could not move the bundle into the staging slot", e));
    let _ = super::remove_path(&extract);
    moved?;
    if let Err(e) = orbweave_sys::codesign::verify_same_signer(staging, signer) {
        let _ = super::remove_path(staging);
        return Err(ErrorInfo::new("code_signature", e.to_string()));
    }
    orbweave_sys::fsx::strip_quarantine(staging).map_err(|e| failed("could not remove the quarantine flag", e))?;
    super::bundle::sync_tree(staging).map_err(|e| super::file_failed("could not save the new bundle to disk", &e))
}

pub fn open_and_wait(bundle: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.args(["-n", "-W"]).arg(bundle).arg("--args");
    command
}

pub fn relaunch(bundle: &Path, args: &[String]) -> Result<(), ErrorInfo> {
    let status = Command::new("/usr/bin/open")
        .arg("-n")
        .arg(bundle)
        .arg("--args")
        .args(args)
        .status()
        .map_err(|e| failed("could not relaunch", e))?;
    if status.success() { Ok(()) } else { Err(failed("could not relaunch", status)) }
}
