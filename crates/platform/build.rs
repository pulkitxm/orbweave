use std::env;
use std::path::PathBuf;
use std::process::Command;

const EXTENSION: &str = "src/linux/web_process/extension.rs";
const TRANSLATION: &str = "src/macos/translation.swift";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={EXTENSION}");
    println!("cargo::rerun-if-changed={TRANSLATION}");
    println!("cargo::rustc-check-cfg=cfg(orbweave_translation)");
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => build_extension(),
        Ok("macos") => build_translation(),
        _ => {}
    }
}

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn sdk_path() -> Option<String> {
    let output = Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-path"]).output().ok()?;
    let path = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !path.is_empty()).then_some(path)
}

fn build_translation() {
    let folder = PathBuf::from(variable("OUT_DIR"));
    let machine = if variable("CARGO_CFG_TARGET_ARCH") == "aarch64" { "arm64" } else { "x86_64" };
    let mut compiler = Command::new("xcrun");
    compiler.args(["--sdk", "macosx", "swiftc", "-parse-as-library", "-emit-library", "-static", "-Osize", "-swift-version", "5"]);
    compiler.args(["-module-name", "OrbweaveTranslation", "-target", &format!("{machine}-apple-macos26.0"), TRANSLATION, "-o"]);
    let built = compiler.arg(folder.join("liborbweave_translation.a")).status().is_ok_and(|status| status.success());
    let Some(sdk) = sdk_path().filter(|_| built) else {
        println!("cargo::warning=no Swift compiler with the macOS 26 SDK was found, so this build cannot translate pages");
        return;
    };
    println!("cargo::rustc-cfg=orbweave_translation");
    println!("cargo::rustc-link-search=native={}", folder.display());
    println!("cargo::rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo::rustc-link-lib=static=orbweave_translation");
    println!("cargo::rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

fn build_extension() {
    let target = variable("TARGET");
    let output = PathBuf::from(variable("OUT_DIR")).join("web_process_extension.so");
    let mut compiler = Command::new(variable("RUSTC"));
    compiler.args(["--edition=2024", "--crate-type=cdylib", "--crate-name=orbweave_web_process", "--target", &target]);
    compiler.args(["-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols", "-Ctarget-feature=-crt-static", EXTENSION, "-o"]).arg(&output);
    if let Ok(linker) = env::var("RUSTC_LINKER") {
        compiler.arg(format!("-Clinker={linker}"));
    } else if variable("HOST") != target {
        compiler.args(["-Clinker=rust-lld", "-Clinker-flavor=ld.lld"]);
    }
    let status = compiler.status().unwrap_or_else(|error| panic!("rustc did not start: {error}"));
    assert!(status.success(), "the web process extension did not build");
}
