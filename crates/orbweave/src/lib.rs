pub mod browser;
pub mod catalogue;
pub mod client;
pub mod command;
pub mod commands;
pub mod dispatch;
pub mod error;
pub mod role;
pub mod server;

use std::process::ExitCode;

use role::{ProcessEnvironment, Role};

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match role::parse(&args, &ProcessEnvironment).and_then(role::prepare) {
        Ok(Role::Browser(options)) => browser::launch(options),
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
