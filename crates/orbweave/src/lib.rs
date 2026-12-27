pub mod bench;
pub mod browser;
pub mod catalogue;
pub mod client;
pub mod command;
pub mod commands;
pub mod dispatch;
pub mod error;
#[cfg(test)]
mod hostile;
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;
pub mod role;
pub mod server;

use std::process::ExitCode;

use role::{ProcessEnvironment, Role};

pub fn main() -> ExitCode {
    let entered = orbweave_sys::clock::monotonic_ns();
    let (args, bench_flags) = bench::take_flags(std::env::args().skip(1).collect());
    let args = commands::data::update::take_launch_flags(args);
    if let Some(code) = commands::data::update::helper(&args) {
        return code;
    }
    if orbweave_platform::find_video_encoder(&args) {
        return ExitCode::SUCCESS;
    }
    match role::parse(&args, &ProcessEnvironment).and_then(role::prepare) {
        Ok(Role::Browser(options)) => {
            bench::start(bench::resolve(bench_flags, &ProcessEnvironment), entered);
            if bench::enabled() {
                return browser::launch(options);
            }
            commands::data::update::early_guard(&options).unwrap_or_else(|| browser::launch(options))
        }
        Ok(Role::Cli(options)) => client::run(options),
        Ok(Role::Mcp(options)) => client::bridge::run(options),
        Ok(Role::Version) => {
            println!("orbweave {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("orbweave: {message}");
            ExitCode::from(2)
        }
    }
}
