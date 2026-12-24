mod common;

use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;
use std::thread;

use orbweave_net::ipc::{IpcListener, IpcStream, endpoint_name};
use orbweave_net::mcp::Caller;
use serde_json::{Value, json};

fn unique_endpoint(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("ow-ipc-{tag}-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&dir).unwrap();
    let name = endpoint_name(&dir);
    (dir, name)
}

fn echo_server(listener: IpcListener, connections: usize) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut workers = Vec::new();
        for _ in 0..connections {
            let stream = listener.accept().unwrap();
            workers.push(thread::spawn(move || {
                let reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                for line in reader.lines() {
                    let Ok(line) = line else { return };
                    if writer.write_all(format!("echo:{line}\n").as_bytes()).is_err() {
                        return;
                    }
                }
            }));
        }
        for w in workers {
            w.join().unwrap();
        }
    })
}

#[test]
fn lines_round_trip_over_the_local_socket() {
    let (dir, name) = unique_endpoint("echo");
    let listener = IpcListener::bind(&name).unwrap();
    let server = echo_server(listener, 2);
    for client_id in 0..2 {
        let mut client = IpcStream::connect(&name).unwrap();
        let mut reader = BufReader::new(client.try_clone().unwrap());
        for i in 0..20 {
            client.write_all(format!("c{client_id}-{i}\n").as_bytes()).unwrap();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, format!("echo:c{client_id}-{i}\n"));
        }
    }
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn full_duplex_reads_and_writes_do_not_block_each_other() {
    let (dir, name) = unique_endpoint("duplex");
    let listener = IpcListener::bind(&name).unwrap();
    let server = echo_server(listener, 1);
    let client = IpcStream::connect(&name).unwrap();
    let reader_side = client.try_clone().unwrap();
    let reader = thread::spawn(move || {
        let mut lines = BufReader::new(reader_side).lines();
        let mut count = 0;
        while count < 500 {
            let line = lines.next().unwrap().unwrap();
            assert_eq!(line, format!("echo:{}", "z".repeat(count % 300)));
            count += 1;
        }
    });
    let mut writer = client;
    for i in 0..500 {
        writer.write_all(format!("{}\n", "z".repeat(i % 300)).as_bytes()).unwrap();
    }
    reader.join().unwrap();
    drop(writer);
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn second_bind_on_a_live_endpoint_fails() {
    let (dir, name) = unique_endpoint("twice");
    let _listener = IpcListener::bind(&name).unwrap();
    assert!(IpcListener::bind(&name).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn connecting_to_a_missing_endpoint_fails_fast() {
    let (dir, name) = unique_endpoint("missing");
    assert!(IpcStream::connect(&name).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn unix_socket_is_private_and_stale_files_are_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, name) = unique_endpoint("unix");
    {
        let listener = IpcListener::bind(&name).unwrap();
        let mode = std::fs::metadata(&name).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let accept = thread::spawn(move || {
            let stream = listener.accept().unwrap();
            assert!(stream.peer_is_current_user().unwrap());
        });
        let client = IpcStream::connect(&name).unwrap();
        assert!(client.peer_is_current_user().unwrap());
        accept.join().unwrap();
    }
    assert!(!std::path::Path::new(&name).exists());
    let stale = std::os::unix::net::UnixListener::bind(&name).unwrap();
    drop(stale);
    assert!(std::path::Path::new(&name).exists());
    let _listener = IpcListener::bind(&name).unwrap();
    std::fs::write(dir.join("blocker"), b"x").unwrap();
    assert!(IpcListener::bind(dir.join("blocker").to_str().unwrap()).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(windows)]
#[test]
fn named_pipe_reports_peer_process() {
    let (dir, name) = unique_endpoint("pid");
    let listener = IpcListener::bind(&name).unwrap();
    let accept = thread::spawn(move || listener.accept().unwrap().peer_process_id().unwrap());
    let client = IpcStream::connect(&name).unwrap();
    assert_eq!(client.peer_process_id().unwrap(), std::process::id());
    assert_eq!(accept.join().unwrap(), std::process::id());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn mcp_runs_over_ipc_in_both_eras() {
    let (dir, name) = unique_endpoint("mcp");
    let listener = IpcListener::bind(&name).unwrap();
    let (server, _) = common::server(false);
    let serving = {
        let server = Arc::clone(&server);
        thread::spawn(move || {
            let stream = listener.accept().unwrap();
            let reader = stream.try_clone().unwrap();
            server.serve_stream(reader, stream, Caller::stream(Some("ipc"))).unwrap();
        })
    };
    let client = IpcStream::connect(&name).unwrap();
    let mut lines = BufReader::new(client.try_clone().unwrap()).lines();
    let mut writer = client;
    let mut call = |message: Value| -> Value {
        writer.write_all(format!("{message}\n").as_bytes()).unwrap();
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
    };
    let hello = call(json!({ "jsonrpc": "2.0", "id": 1, "method": "orbweave/hello", "params": { "client": "cli" } }));
    assert_eq!(hello["result"]["ipc_protocol"], 1);
    let discover = call(json!({ "jsonrpc": "2.0", "id": 2, "method": "server/discover", "params": common::modern(json!({})) }));
    assert_eq!(discover["result"]["resultType"], "complete");
    let init = call(
        json!({ "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": { "protocolVersion": "2025-11-25", "capabilities": {} } }),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    let echo = call(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "echo", "arguments": { "a": 1 } } }));
    assert_eq!(echo["result"]["structuredContent"], json!({ "a": 1 }));
    drop(call);
    drop(writer);
    drop(lines);
    serving.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
