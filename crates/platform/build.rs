use std::env;
use std::path::PathBuf;
use std::process::Command;

const EXTENSION: &str = "src/linux/web_process/extension.rs";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={EXTENSION}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        build_extension();
    }
}

fn build_extension() {
    let variable = |name: &str| env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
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
