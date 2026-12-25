use std::path::Path;

use serde_json::json;

use crate::report::{Metric, Run};
use crate::{Ctx, machine};

pub fn apparent_bytes(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return (0, 0) };
    if meta.file_type().is_symlink() {
        return (0, 0);
    }
    if meta.is_file() {
        return (meta.len(), 1);
    }
    let mut total = (0, 0);
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let (bytes, files) = apparent_bytes(&entry.path());
            total.0 += bytes;
            total.1 += files;
        }
    }
    total
}

pub fn bundle_bytes(path: &Path) -> Option<(u64, u64)> {
    let resolved = std::fs::canonicalize(path).ok()?;
    resolved.is_dir().then(|| apparent_bytes(&resolved))
}

pub fn stale_framework_bytes(app: &Path, version: &str) -> u64 {
    let versions = app.join("Contents/Frameworks/Google Chrome Framework.framework/Versions");
    let Ok(entries) = std::fs::read_dir(versions) else { return 0 };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name != version && name != "Current" && name.chars().next().is_some_and(|c| c.is_ascii_digit())
        })
        .map(|entry| apparent_bytes(&entry.path()).0)
        .sum()
}

pub fn dynamic_libraries(otool: &str) -> Vec<String> {
    otool
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().split(" (").next())
        .filter(|lib| lib.starts_with("/System/") || lib.starts_with("/usr/lib/"))
        .map(|lib| lib.rsplit('/').next().unwrap_or(lib).to_owned())
        .collect()
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::new(
        "size",
        ctx.machine.clone(),
        ctx.preflight.clone(),
        ctx.config(json!({"method": "apparent bytes of regular files, symlinks not followed"})),
    );
    run.browsers = ctx.browser_info();
    let conditions = vec![machine::conditions()];
    let binary = std::fs::metadata(&ctx.setup.app).map_err(|e| e.to_string())?.len() as f64;
    let archs = machine::output("/usr/bin/lipo", &["-archs", &ctx.setup.app.display().to_string()]).unwrap_or_default();
    run.add(
        Metric { metric: "binary.bytes", scenario: "release", browser: "orbweave", unit: "bytes", smaller_is_better: true },
        &[binary],
        &conditions,
        json!({"archs": archs, "profile": "release (lto fat, codegen-units 1, strip, panic abort)"}),
    );
    let libraries =
        machine::output("/usr/bin/otool", &["-L", &ctx.setup.app.display().to_string()]).map(|t| dynamic_libraries(&t)).unwrap_or_default();
    run.notes.push(format!("orbweave links {} system libraries and frameworks: {}", libraries.len(), libraries.join(", ")));
    match &ctx.setup.bundle {
        Some(bundle) => {
            let (bytes, files) = apparent_bytes(bundle);
            run.add(
                Metric { metric: "bundle.bytes", scenario: "app_bundle", browser: "orbweave", unit: "bytes", smaller_is_better: true },
                &[bytes as f64],
                &conditions,
                json!({"files": files, "flags": ["arm64-only bundle assembled by the harness; the shipped bundle is universal (arm64 and x86_64)"]}),
            );
        }
        None => run.skip("bundle.bytes", "orbweave", "no bundle was assembled"),
    }
    let competitors: [(&str, &Path, &str); 2] = [
        ("chrome", ctx.options.chrome.as_path(), "Google Chrome.app as installed, including its bundled Chromium framework"),
        (
            "safari",
            Path::new("/Applications/Safari.app"),
            "Safari.app as installed (read only, Safari is never launched); system WebKit is shared and not counted",
        ),
    ];
    for (id, path, note) in competitors {
        match bundle_bytes(path) {
            Some((bytes, files)) => {
                let version = machine::app_version(path);
                run.add(
                    Metric { metric: "bundle.bytes", scenario: "app_bundle", browser: id, unit: "bytes", smaller_is_better: true },
                    &[bytes as f64],
                    &conditions,
                    json!({"files": files, "version": version, "flags": [note]}),
                );
            }
            None => run.skip("bundle.bytes", id, "not installed"),
        }
    }
    if let (Some((bytes, _)), Some(version)) = (bundle_bytes(&ctx.options.chrome), machine::app_version(&ctx.options.chrome)) {
        let stale = stale_framework_bytes(&ctx.options.chrome, &version);
        run.add(
            Metric { metric: "bundle.bytes", scenario: "app_bundle_current_version", browser: "chrome", unit: "bytes", smaller_is_better: true },
            &[bytes.saturating_sub(stale) as f64],
            &conditions,
            json!({"version": version, "stale_framework_bytes": stale, "flags": ["Chrome.app minus framework versions left behind by an earlier update"]}),
        );
    }
    if let Some((bytes, files)) = bundle_bytes(Path::new("/System/Library/Frameworks/WebKit.framework")) {
        run.add(
            Metric { metric: "engine.bytes", scenario: "system_webkit_framework", browser: "system", unit: "bytes", smaller_is_better: true },
            &[bytes as f64],
            &conditions,
            json!({"files": files, "flags": ["WebKit.framework wrapper as seen on disk; most engine code lives in the dyld shared cache, shared by orbweave and Safari"]}),
        );
    }
    run.skip(
        "artifact.dmg.bytes and artifact.tar_gz.bytes",
        "orbweave",
        "packaging artifacts are built by the release workflow; not built on this machine",
    );
    run.skip("installed.<channel>.bytes", "orbweave", "needs clean virtual machine snapshots");
    ctx.finish(&run).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_count_apparent_bytes_and_skip_symlinks() {
        let dir = std::env::temp_dir().join(format!("bench-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/one"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("a/b/two"), vec![0u8; 24]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("a/one"), dir.join("link")).unwrap();
        assert_eq!(apparent_bytes(&dir), (1024, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_chrome_framework_versions_are_counted() {
        let dir = std::env::temp_dir().join(format!("bench-chrome-{}", std::process::id()));
        let versions = dir.join("Contents/Frameworks/Google Chrome Framework.framework/Versions");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(versions.join("1.0.1")).unwrap();
        std::fs::create_dir_all(versions.join("1.0.2")).unwrap();
        std::fs::write(versions.join("1.0.1/lib"), vec![0u8; 300]).unwrap();
        std::fs::write(versions.join("1.0.2/lib"), vec![0u8; 400]).unwrap();
        assert_eq!(stale_framework_bytes(&dir, "1.0.2"), 300);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn otool_output_lists_system_libraries_by_name() {
        let text = "/x/orbweave:\n\t/System/Library/Frameworks/WebKit.framework/Versions/A/WebKit (compatibility version 1.0.0)\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n\t@rpath/libfoo.dylib (compatibility version 1.0.0)\n";
        assert_eq!(dynamic_libraries(text), vec!["WebKit".to_string(), "libSystem.B.dylib".to_string()]);
    }
}
