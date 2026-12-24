use std::io::{self, Read, Write};
use std::process::ExitCode;

use serde_json::{Value, json};

use super::{Connection, ensure_running};
use crate::role::McpOptions;

pub fn hello(options: &McpOptions) -> Value {
    json!({ "client": "mcp", "agent": options.client.agent, "profile": options.profile, "packs": options.packs })
}

pub fn run(options: McpOptions) -> ExitCode {
    let endpoint = match ensure_running(options.client.no_launch) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            eprintln!("{}", error.message());
            return ExitCode::from(error.exit_code());
        }
    };
    let connection = match Connection::open(&endpoint, &hello(&options)) {
        Ok(connection) => connection,
        Err(error) => {
            eprintln!("orbweave: cannot reach the browser: {error}");
            return ExitCode::from(1);
        }
    };
    let (mut writer, mut reader) = connection.into_stream();
    let upstream = std::thread::Builder::new().name("mcp-stdin".into()).spawn(move || {
        let copied = io::copy(&mut io::stdin().lock(), &mut writer);
        finish_writing(&writer);
        copied
    });
    if let Err(error) = upstream {
        eprintln!("orbweave: cannot start the stdio bridge: {error}");
        return ExitCode::from(1);
    }
    let mut stdout = io::stdout().lock();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if stdout.write_all(&buffer[..n]).and_then(|()| stdout.flush()).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    ExitCode::SUCCESS
}

#[cfg(unix)]
fn finish_writing(stream: &orbweave_net::ipc::IpcStream) {
    let _ = stream.shutdown_write();
}

#[cfg(not(unix))]
fn finish_writing(stream: &orbweave_net::ipc::IpcStream) {
    let _ = stream;
    std::process::exit(0);
}
