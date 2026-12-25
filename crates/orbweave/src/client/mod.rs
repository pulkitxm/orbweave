pub mod bridge;

use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Command as Process, ExitCode, Stdio};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::{EndpointInfo, RunDir};
use orbweave_net::ipc::IpcStream;
use orbweave_registry::cli::{self, Invocation};
use serde_json::{Value, json};

use crate::catalogue::Catalogue;
use crate::error::{Outcome, outcome_from_value};
use crate::role::{CliOptions, ClientOptions};
use crate::server::{HELLO, OPEN, RUN};

pub const LAUNCH_WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub enum ConnectError {
    NotRunning,
    Failed(String),
}

impl ConnectError {
    pub fn exit_code(&self) -> u8 {
        match self {
            ConnectError::NotRunning => 3,
            ConnectError::Failed(_) => 1,
        }
    }

    pub fn message(&self) -> String {
        match self {
            ConnectError::NotRunning => "orbweave is not running; start it or drop --no-launch".into(),
            ConnectError::Failed(message) => message.clone(),
        }
    }
}

pub struct Connection {
    writer: IpcStream,
    reader: BufReader<IpcStream>,
    next_id: u64,
}

impl Connection {
    pub fn open(endpoint: &EndpointInfo, hello: &Value) -> io::Result<Connection> {
        let stream = IpcStream::connect(&endpoint.ipc)?;
        let reader = BufReader::new(stream.try_clone()?);
        let mut connection = Connection { writer: stream, reader, next_id: 0 };
        connection.send(&json!({ "jsonrpc": "2.0", "method": HELLO, "params": hello }))?;
        Ok(connection)
    }

    pub fn send(&mut self, message: &Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
        line.push(b'\n');
        self.writer.write_all(&line)?;
        self.writer.flush()
    }

    pub fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line)? == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the browser closed the connection"));
            }
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = message.get("error") {
                let text = error.get("message").and_then(Value::as_str).unwrap_or("request failed");
                return Err(io::Error::other(text.to_owned()));
            }
            return Ok(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    pub fn into_stream(self) -> (IpcStream, BufReader<IpcStream>) {
        (self.writer, self.reader)
    }
}

pub fn run_dir() -> RunDir {
    RunDir::default_location()
}

fn spawn_browser() -> io::Result<Child> {
    let exe = std::env::current_exe()?;
    let mut process = Process::new(exe);
    process.args(["serve", "--agents-only"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        process.process_group(0);
    }
    process.spawn()
}

pub fn wait_for_endpoint(dir: &RunDir, limit: Duration, mut child: Option<&mut Child>) -> Result<EndpointInfo, ConnectError> {
    let started = Instant::now();
    loop {
        if let Ok(Some(endpoint)) = dir.live_endpoint() {
            return Ok(endpoint);
        }
        if let Some(child) = child.as_deref_mut()
            && let Ok(Some(status)) = child.try_wait()
            && dir.live_endpoint().ok().flatten().is_none()
            && !dir.lock_is_held().unwrap_or(false)
        {
            return Err(ConnectError::Failed(format!("the browser exited during start-up ({status})")));
        }
        if started.elapsed() > limit {
            return Err(ConnectError::Failed("the browser did not become ready in time".into()));
        }
        std::thread::sleep(POLL);
    }
}

pub fn ensure_running(no_launch: bool) -> Result<EndpointInfo, ConnectError> {
    let dir = run_dir();
    if let Ok(Some(endpoint)) = dir.live_endpoint() {
        return Ok(endpoint);
    }
    if dir.lock_is_held().unwrap_or(false) {
        return wait_for_endpoint(&dir, LAUNCH_WAIT, None);
    }
    if no_launch {
        return Err(ConnectError::NotRunning);
    }
    let mut child = spawn_browser().map_err(|error| ConnectError::Failed(format!("cannot start the browser: {error}")))?;
    wait_for_endpoint(&dir, LAUNCH_WAIT, Some(&mut child))
}

pub fn hello(client: &str, options: &ClientOptions) -> Value {
    json!({ "client": client, "agent": options.agent, "human": options.human })
}

pub fn call(options: &ClientOptions, id: &str, args: Value) -> Result<Outcome, ConnectError> {
    let endpoint = ensure_running(options.no_launch)?;
    let mut connection = Connection::open(&endpoint, &hello("cli", options)).map_err(|e| ConnectError::Failed(e.to_string()))?;
    let result = connection.request(RUN, json!({ "id": id, "args": args })).map_err(|e| ConnectError::Failed(e.to_string()))?;
    Ok(outcome_from_value(&result))
}

pub fn render(catalogue: &Catalogue, id: &str, value: &Value, json_output: bool) -> String {
    if json_output {
        return value.to_string();
    }
    match catalogue.texts.get(id) {
        Some(text) => text(value),
        None => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

pub fn run(options: CliOptions) -> ExitCode {
    let catalogue = Catalogue::load();
    let invocation = match cli::parse(&catalogue.registry, &options.words) {
        Ok(invocation) => invocation,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let (id, args) = match invocation {
        Invocation::Print(text) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Invocation::Run { id, args } => (id, args),
    };
    let args = match (catalogue.registry.get(id), std::env::current_dir()) {
        (Some(spec), Ok(cwd)) => absolute_paths(&spec.params, args, &cwd),
        _ => args,
    };
    match call(&options.client, id, args) {
        Err(error) => {
            eprintln!("{}", error.message());
            ExitCode::from(error.exit_code())
        }
        Ok(Ok(value)) => {
            let text = render(&catalogue, id, &value, options.client.json);
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Ok(Err(failure)) => {
            eprintln!("{}", failure.line());
            ExitCode::from(failure.exit_code())
        }
    }
}

pub fn absolute_paths(fields: &[orbweave_registry::Field], mut args: Value, cwd: &std::path::Path) -> Value {
    let resolve = |value: &mut Value| {
        if let Some(raw) = value.as_str()
            && !raw.is_empty()
            && std::path::Path::new(raw).is_relative()
        {
            *value = Value::String(cwd.join(raw).display().to_string());
        }
    };
    for field in fields {
        let Some(value) = args.get_mut(field.name) else { continue };
        match &field.shape {
            orbweave_registry::Shape::Str { format: Some("path"), .. } => resolve(value),
            orbweave_registry::Shape::Array { items, .. }
                if matches!(**items, orbweave_registry::Shape::Str { format: Some("path"), .. }) =>
            {
                if let Some(list) = value.as_array_mut() {
                    list.iter_mut().for_each(resolve);
                }
            }
            _ => {}
        }
    }
    args
}

pub fn handoff(dir: &RunDir, urls: &[String]) -> ExitCode {
    let endpoint = match wait_for_endpoint(dir, LAUNCH_WAIT, None) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            eprintln!("orbweave: another instance holds the lock but is not ready: {}", error.message());
            return ExitCode::from(1);
        }
    };
    let options = ClientOptions { human: true, ..ClientOptions::default() };
    let result = Connection::open(&endpoint, &hello("handoff", &options)).and_then(|mut c| c.request(OPEN, json!({ "urls": urls })));
    match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("orbweave: handing the URLs to the running browser failed: {error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use orbweave_registry::{Field, Shape};
    use serde_json::json;

    use super::absolute_paths;

    #[test]
    fn relative_path_arguments_resolve_against_the_cli_directory() {
        let fields = vec![
            Field::optional("path", "Output", Shape::formatted("path")),
            Field::optional("files", "Uploads", Shape::array(Shape::formatted("path"))),
            Field::optional("name", "Plain text", Shape::string()),
        ];
        let cwd = std::env::temp_dir().join("work");
        let absolute = std::env::temp_dir().join("b.txt").display().to_string();
        let args = json!({ "path": "shot.png", "files": ["a.txt", absolute], "name": "x.txt" });
        let resolved = absolute_paths(&fields, args, &cwd);
        let inside = |name: &str| cwd.join(name).display().to_string();
        assert_eq!(resolved, json!({ "path": inside("shot.png"), "files": [inside("a.txt"), absolute], "name": "x.txt" }));
    }
}
