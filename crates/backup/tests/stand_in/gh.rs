mod api;
mod server;

use api::{Body, Mode, Reply, Request};
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::process::exit;

const AUTH_HELP: &str = "To get started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.\n";

fn fail(message: &str, code: i32) -> ! {
    eprintln!("{message}");
    exit(code)
}

fn main() {
    let world = PathBuf::from(std::env::var_os("STAND_IN_WORLD").unwrap_or_else(|| fail("STAND_IN_WORLD is not set", 2)));
    let mut args: VecDeque<String> = std::env::args().skip(1).collect();
    match args.pop_front().as_deref() {
        Some("serve") => server::serve(&world, &args[0]),
        Some("--version") => println!("gh version {} (2026-01-01)", api::account(&world).version),
        Some("api") => call(&world, args),
        other => fail(&format!("unknown command \"{}\" for \"gh\"\n\nUsage:  gh <command> <subcommand> [flags]", other.unwrap_or("")), 1),
    }
}

fn call(world: &std::path::Path, mut args: VecDeque<String>) {
    let account = api::account(world);
    let (mut include, mut method, mut input, mut path) = (false, None, None, None);
    let (mut headers, mut fields) = (Vec::new(), serde_json::Map::new());
    while let Some(arg) = args.pop_front() {
        let mut value = || args.pop_front().unwrap_or_else(|| fail(&format!("flag needs an argument: {arg}"), 1));
        match arg.as_str() {
            "--hostname" if account.version.starts_with("0.") => fail("unknown flag: --hostname\n\nUsage:  gh api <endpoint> [flags]", 1),
            "--hostname" => assert_eq!(value(), "github.com"),
            "--include" | "-i" => include = true,
            "--method" | "-X" => method = Some(value()),
            "--input" => input = Some(PathBuf::from(value())),
            "--header" | "-H" => {
                let header = value();
                let (name, content) = header.split_once(':').unwrap_or_else(|| fail("header requires a value separated by ':'", 1));
                headers.push((name.to_ascii_lowercase(), content.trim().to_owned()));
            }
            "--raw-field" | "-f" | "--field" | "-F" => {
                let field = value();
                let (name, content) = field.split_once('=').unwrap_or_else(|| fail("field requires a value separated by an '=' sign", 1));
                let typed = !matches!(arg.as_str(), "--raw-field" | "-f") && matches!(content, "true" | "false");
                fields.insert(name.to_owned(), if typed { (content == "true").into() } else { content.into() });
            }
            flag if flag.starts_with('-') => fail(&format!("unknown flag: {flag}\n\nUsage:  gh api <endpoint> [flags]"), 1),
            _ => path = Some(arg),
        }
    }
    if account.login_state == "none" {
        eprint!("{AUTH_HELP}");
        exit(4);
    }
    let path = path.unwrap_or_else(|| fail("accepts 1 arg(s), received 0", 1));
    let url = if path.contains("://") { path } else { format!("https://api.github.com/{}", path.trim_start_matches('/')) };
    let method = method.unwrap_or_else(|| if fields.is_empty() && input.is_none() { "GET".into() } else { "POST".into() });
    let body = match input {
        Some(file) => std::fs::read(&file).unwrap_or_else(|error| fail(&format!("open {}: {error}", file.display()), 1)),
        None if fields.is_empty() => Vec::new(),
        None => serde_json::Value::Object(fields).to_string().into_bytes(),
    };
    let accept = headers.iter().find(|(name, _)| name == "accept").map(|(_, value)| value.clone()).unwrap_or_default();
    let mut request = Request { method, url, accept, token: Some(account.token), body };
    let mut reply = api::handle(world, &request);
    while let Some(location) = reply.location().filter(|_| request.method == "GET") {
        request.token = request.token.filter(|_| location.starts_with("https://api.github.com/"));
        request.url = location;
        reply = api::handle(world, &request);
    }
    print(&request, reply, include);
}

fn print(request: &Request, reply: Reply, include: bool) {
    let verb = format!("{}{}", &request.method[..1], request.method[1..].to_ascii_lowercase());
    match reply.mode {
        Mode::Hang => std::thread::sleep(std::time::Duration::from_secs(600)),
        Mode::Drop => fail(&format!("{verb} \"{}\": EOF", request.url), 1),
        Mode::Whole | Mode::Cut => {}
    }
    let mut out = std::io::stdout().lock();
    if include {
        let _ = writeln!(out, "HTTP/2.0 {} {}", reply.status, api::reason(reply.status));
        for (name, value) in &reply.headers {
            let _ = write!(out, "{name}: {value}\r\n");
        }
        let _ = write!(out, "\r\n");
    }
    let bytes = match &reply.body {
        Body::Empty => Vec::new(),
        Body::Json(value) => value.to_string().into_bytes(),
        Body::Bytes(bytes) => bytes.clone(),
    };
    let sent = if reply.mode == Mode::Cut { &bytes[..bytes.len() / 2] } else { &bytes[..] };
    let _ = out.write_all(sent);
    let _ = out.flush();
    if reply.mode == Mode::Cut {
        fail("unexpected EOF", 1);
    }
    if reply.status > 299 {
        let message = match &reply.body {
            Body::Json(value) => format!("{} (HTTP {})", value["message"].as_str().unwrap_or_default(), reply.status),
            _ => format!("HTTP {}", reply.status),
        };
        fail(&format!("gh: {message}"), 1);
    }
}
