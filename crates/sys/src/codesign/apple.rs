use std::ffi::{c_char, c_void};
use std::path::Path;

use super::{CodeSignError, Signer, check_identity};

type CFTypeRef = *const c_void;
type CFIndex = isize;

const UTF8: u32 = 0x0800_0100;
const NUMBER_SINT32: CFIndex = 3;
const SIGNING_INFORMATION: u32 = 1 << 1;
const CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
const CHECK_NESTED_CODE: u32 = 1 << 3;
const STRICT_VALIDATE: u32 = 1 << 4;
const RESTRICT_SYMLINKS: u32 = 1 << 7;
const SIGNATURE_ADHOC: i32 = 0x2;
const ERR_UNSIGNED: i32 = -67062;
const ERR_REQUIREMENT_FAILED: i32 = -67050;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(allocator: CFTypeRef, buffer: *const u8, len: CFIndex, directory: u8) -> CFTypeRef;
    fn CFDictionaryGetValue(dictionary: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFStringGetCString(string: CFTypeRef, buffer: *mut c_char, size: CFIndex, encoding: u32) -> u8;
    fn CFNumberGetValue(number: CFTypeRef, kind: CFIndex, value: *mut c_void) -> u8;
    fn CFRelease(value: CFTypeRef);
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecCodeInfoTeamIdentifier: CFTypeRef;
    static kSecCodeInfoIdentifier: CFTypeRef;
    static kSecCodeInfoFlags: CFTypeRef;
    fn SecStaticCodeCreateWithPath(path: CFTypeRef, flags: u32, code: *mut CFTypeRef) -> i32;
    fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> i32;
    fn SecCodeCopyDesignatedRequirement(code: CFTypeRef, flags: u32, requirement: *mut CFTypeRef) -> i32;
    fn SecStaticCodeCheckValidityWithErrors(code: CFTypeRef, flags: u32, requirement: CFTypeRef, errors: *mut CFTypeRef) -> i32;
    fn SecCodeCopySigningInformation(code: CFTypeRef, flags: u32, information: *mut CFTypeRef) -> i32;
}

struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn string(value: CFTypeRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let mut buffer = [0 as c_char; 512];
    if unsafe { CFStringGetCString(value, buffer.as_mut_ptr(), buffer.len() as CFIndex, UTF8) } == 0 {
        return None;
    }
    Some(unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned())
}

fn signer_of(code: CFTypeRef) -> Result<Signer, CodeSignError> {
    let mut info: CFTypeRef = std::ptr::null();
    let status = unsafe { SecCodeCopySigningInformation(code, SIGNING_INFORMATION, &mut info) };
    let info = Owned(info);
    if status != 0 || info.0.is_null() {
        return Err(CodeSignError::Os(format!("SecCodeCopySigningInformation returned {status}")));
    }
    let identifier = unsafe { CFDictionaryGetValue(info.0, kSecCodeInfoIdentifier) };
    if identifier.is_null() {
        return Ok(Signer::UNSIGNED);
    }
    let mut flags = 0i32;
    let number = unsafe { CFDictionaryGetValue(info.0, kSecCodeInfoFlags) };
    if !number.is_null() {
        unsafe { CFNumberGetValue(number, NUMBER_SINT32, (&mut flags as *mut i32).cast()) };
    }
    let identity = string(unsafe { CFDictionaryGetValue(info.0, kSecCodeInfoTeamIdentifier) });
    Ok(Signer { signed: true, ad_hoc: flags & SIGNATURE_ADHOC != 0, identity })
}

fn own_code() -> Option<Owned> {
    let mut code: CFTypeRef = std::ptr::null();
    if unsafe { SecCodeCopySelf(0, &mut code) } != 0 || code.is_null() {
        return None;
    }
    Some(Owned(code))
}

pub fn own_signer() -> Option<Signer> {
    signer_of(own_code()?.0).ok()
}

fn static_code(path: &Path) -> Result<Owned, CodeSignError> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let url = Owned(unsafe { CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as CFIndex, 1) });
    if url.0.is_null() {
        return Err(CodeSignError::Os("CFURLCreateFromFileSystemRepresentation failed".into()));
    }
    let mut code: CFTypeRef = std::ptr::null();
    let status = unsafe { SecStaticCodeCreateWithPath(url.0, 0, &mut code) };
    if status != 0 || code.is_null() {
        return Err(CodeSignError::Os(format!("SecStaticCodeCreateWithPath returned {status}")));
    }
    Ok(Owned(code))
}

pub fn verify_same_signer(path: &Path, expected: Option<&str>) -> Result<Signer, CodeSignError> {
    let code = static_code(path)?;
    let own = own_code();
    let own_signer = own.as_ref().and_then(|c| signer_of(c.0).ok()).unwrap_or(Signer::UNSIGNED);
    let requirement = match (&own, own_signer.signed && !own_signer.ad_hoc) {
        (Some(own), true) => {
            let mut requirement: CFTypeRef = std::ptr::null();
            let status = unsafe { SecCodeCopyDesignatedRequirement(own.0, 0, &mut requirement) };
            if status != 0 {
                return Err(CodeSignError::Os(format!("SecCodeCopyDesignatedRequirement returned {status}")));
            }
            Owned(requirement)
        }
        _ => Owned(std::ptr::null()),
    };
    let flags = CHECK_ALL_ARCHITECTURES | CHECK_NESTED_CODE | STRICT_VALIDATE | RESTRICT_SYMLINKS;
    let mut errors: CFTypeRef = std::ptr::null();
    let status = unsafe { SecStaticCodeCheckValidityWithErrors(code.0, flags, requirement.0, &mut errors) };
    let _errors = Owned(errors);
    match status {
        0 => {}
        ERR_UNSIGNED if !own_signer.signed && expected.is_none() => return Ok(Signer::UNSIGNED),
        ERR_UNSIGNED => return Err(CodeSignError::Unsigned),
        ERR_REQUIREMENT_FAILED => {
            let found = signer_of(code.0).ok().and_then(|s| s.identity);
            return Err(CodeSignError::Mismatch { expected: own_signer.identity.clone(), found });
        }
        other => return Err(CodeSignError::Invalid(format!("SecStaticCodeCheckValidity returned {other}"))),
    }
    let found = signer_of(code.0)?;
    check_identity(&found, &own_signer, expected)?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn bundle(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("ow-codesign-{}-{name}", crate::random_u64()));
        let app = root.join("Probe.app");
        let macos = app.join("Contents").join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(app.join("Contents").join("Resources")).unwrap();
        std::fs::copy("/usr/bin/true", macos.join("Probe")).unwrap();
        std::fs::write(app.join("Contents").join("Resources").join("data.txt"), b"one").unwrap();
        std::fs::write(
            app.join("Contents").join("Info.plist"),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
                "<plist version=\"1.0\"><dict>",
                "<key>CFBundleExecutable</key><string>Probe</string>",
                "<key>CFBundleIdentifier</key><string>page.pulkit.orbweave.probe</string>",
                "<key>CFBundlePackageType</key><string>APPL</string>",
                "</dict></plist>\n"
            ),
        )
        .unwrap();
        let signed = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output().unwrap();
        assert!(signed.status.success(), "{}", String::from_utf8_lossy(&signed.stderr));
        app
    }

    #[test]
    fn own_signer_is_known() {
        let own = own_signer().expect("the test binary has signing information");
        if own.signed {
            assert!(own.ad_hoc || own.identity.is_some());
        }
    }

    #[test]
    fn an_ad_hoc_bundle_verifies_without_an_expected_team() {
        let own = own_signer().unwrap();
        if own.signed && !own.ad_hoc {
            return;
        }
        let app = bundle("ok");
        let signer = verify_same_signer(&app, None).unwrap();
        assert!(signer.signed && signer.ad_hoc);
        assert_eq!(signer.identity, None);
        std::fs::remove_dir_all(app.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_expected_team_that_is_missing_fails() {
        let app = bundle("team");
        assert!(matches!(verify_same_signer(&app, Some("ABCDE12345")), Err(CodeSignError::Mismatch { .. })));
        std::fs::remove_dir_all(app.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_tampered_bundle_fails() {
        let app = bundle("tampered");
        std::fs::write(app.join("Contents").join("Resources").join("data.txt"), b"two").unwrap();
        assert!(matches!(verify_same_signer(&app, None), Err(CodeSignError::Invalid(_))));
        std::fs::remove_dir_all(app.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_path_is_an_error() {
        assert!(verify_same_signer(Path::new("/nonexistent/Probe.app"), None).is_err());
    }
}
