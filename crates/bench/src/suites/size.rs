use std::path::Path;

use serde_json::{Value, json};

use crate::browsers::Browser;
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
    let mut run = ctx.new_run("size", &ctx.browsers, json!({"method": "apparent bytes of regular files, symlinks not followed"}));
    let conditions = vec![machine::conditions()];
    let binary = std::fs::metadata(&ctx.setup.app).map_err(|e| e.to_string())?.len() as f64;
    run.add(
        Metric { metric: "binary.bytes", scenario: "release", browser: "orbweave", unit: "bytes", smaller_is_better: true },
        &[binary],
        &conditions,
        json!({"built_in": ctx.setup.app.parent().and_then(Path::file_name).map(|name| name.to_string_lossy())}),
    );
    if cfg!(target_os = "macos") {
        bundles(ctx, &mut run, &conditions);
    } else {
        run.skip("installed size", "all", "distributions share libraries between packages, so there is no single figure");
    }
    ctx.finish(&run)
}

fn bundles(ctx: &Ctx, run: &mut Run, conditions: &[Value]) {
    let libraries =
        machine::output("/usr/bin/otool", &["-L", &ctx.setup.app.display().to_string()]).map(|t| dynamic_libraries(&t)).unwrap_or_default();
    run.notes.push(format!("orbweave links {} system libraries and frameworks: {}", libraries.len(), libraries.join(", ")));
    match &ctx.setup.bundle {
        Some(bundle) => {
            let (bytes, files) = apparent_bytes(bundle);
            run.add(
                Metric { metric: "bundle.bytes", scenario: "app_bundle", browser: "orbweave", unit: "bytes", smaller_is_better: true },
                &[bytes as f64],
                conditions,
                json!({"files": files, "flags": ["arm64-only bundle assembled by the harness; the shipped bundle is universal (arm64 and x86_64)"]}),
            );
        }
        None => run.skip("bundle.bytes", "orbweave", "no bundle was assembled"),
    }
    for installed in &ctx.setup.competitors {
        let (id, path) = (installed.browser.id(), installed.path.as_path());
        let Some((bytes, files)) = bundle_bytes(path) else {
            run.skip("bundle.bytes", id, "the app bundle could not be read");
            continue;
        };
        let version = machine::app_version(path);
        run.add(
            Metric { metric: "bundle.bytes", scenario: "app_bundle", browser: id, unit: "bytes", smaller_is_better: true },
            &[bytes as f64],
            conditions,
            json!({"files": files, "version": version}),
        );
        if let (Browser::Chrome, Some(version)) = (installed.browser, version) {
            let stale = stale_framework_bytes(path, &version);
            run.add(
                Metric { metric: "bundle.bytes", scenario: "app_bundle_current_version", browser: id, unit: "bytes", smaller_is_better: true },
                &[bytes.saturating_sub(stale) as f64],
                conditions,
                json!({"version": version, "stale_framework_bytes": stale, "flags": ["without framework versions left behind by an earlier update"]}),
            );
        }
    }
    if let Some((bytes, files)) = bundle_bytes(Path::new("/System/Library/Frameworks/WebKit.framework")) {
        run.add(
            Metric { metric: "engine.bytes", scenario: "system_webkit_framework", browser: "system", unit: "bytes", smaller_is_better: true },
            &[bytes as f64],
            conditions,
            json!({"files": files, "flags": ["WebKit.framework wrapper as seen on disk; most engine code lives in the dyld shared cache, shared by orbweave and Safari"]}),
        );
    }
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
