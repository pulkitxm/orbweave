pub mod bridge;
pub mod remote;
pub mod term;

use std::borrow::Cow;
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::process::{Child, Command as Process, ExitCode, Stdio};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::{EndpointInfo, RunDir};
use orbweave_net::ipc::IpcStream;
use orbweave_registry::cli::{self, Invocation};
use serde_json::{Value, json};

use crate::catalogue::Catalogue;
use crate::commands::data::default_browser;
use crate::commands::surfaces::skills;
use crate::error::{CommandError, Outcome, outcome_from_value};
use crate::role::{CliOptions, ClientOptions, LaunchOptions};
use crate::server::{HELLO, OPEN, RUN};

pub const LAUNCH_WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(10);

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
    let exe = orbweave_sys::paths::current_exe()?;
    let mut process = Process::new(exe);
    if let Some(path) = orbweave_sys::paths::selected_data_dir() {
        process.arg("--data-dir").arg(path);
    }
    if let Some(name) = orbweave_sys::paths::instance() {
        process.args(["--instance", name]);
    }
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
    if let Some(url) = &options.remote {
        return remote::call(options, url, id, args);
    }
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

fn printable(text: &str, terminal: bool) -> Cow<'_, str> {
    let hidden = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
    if !terminal || !text.contains(hidden) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace("\r\n", "\n").replace(hidden, "\u{fffd}"))
}

fn complain(text: &str) {
    eprintln!("{}", printable(text, io::stderr().is_terminal()));
}

pub const SETUP: &str = "setup";
pub const FOLLOW_FLAG: &str = "--follow";
pub const LOCAL_COMMANDS: &[&str] = &["skills.install", "skills.uninstall"];

pub fn expand_setup(words: &[String]) -> Vec<String> {
    if words.first().map(String::as_str) != Some(SETUP) {
        return words.to_vec();
    }
    let mut expanded: Vec<String> = ["skills", "install", "--agent", "all", "--mcp"].iter().map(|word| (*word).to_owned()).collect();
    expanded.extend(words[1..].iter().cloned());
    expanded
}

pub const LIST_FILE_COMMANDS: &[&str] = &["parallel"];

pub fn expand_list_files(words: &[String], cwd: &std::path::Path) -> Result<Vec<String>, String> {
    let saves_macro = words.iter().take(2).eq(["macro", "save"]);
    if !saves_macro && !words.first().is_some_and(|word| LIST_FILE_COMMANDS.contains(&word.as_str())) {
        return Ok(words.to_vec());
    }
    let mut expanded = Vec::with_capacity(words.len());
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_owned())),
            None => (word.as_str(), None),
        };
        if !matches!(flag, "--urls" | "--steps") {
            expanded.push(word.clone());
            continue;
        }
        let Some(value) = inline.or_else(|| rest.next().cloned()) else {
            expanded.push(word.clone());
            continue;
        };
        let path = cwd.join(&value);
        let file = !value.contains("://") && !value.trim_start().starts_with(['{', '[']) && path.is_file();
        if !file {
            expanded.extend([flag.to_owned(), value]);
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let items: Vec<String> = if flag == "--urls" {
            text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).map(str::to_owned).collect()
        } else {
            let steps = crate::commands::env::macros::parse_steps(&Value::String(text), cwd)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if saves_macro { vec![Value::Array(steps).to_string()] } else { steps.iter().map(Value::to_string).collect() }
        };
        if items.is_empty() {
            return Err(format!("{} lists nothing for {flag}", path.display()));
        }
        for item in items {
            expanded.extend([flag.to_owned(), item]);
        }
    }
    Ok(expanded)
}

pub fn follow_words(words: &[String]) -> Option<Vec<String>> {
    if words.first().map(String::as_str) != Some("events") || !words.iter().any(|word| word == FOLLOW_FLAG) {
        return None;
    }
    let rest: Vec<String> = words[1..].iter().filter(|word| *word != FOLLOW_FLAG && *word != "read" && *word != "wait").cloned().collect();
    let mut expanded = vec!["events".to_owned(), "wait".to_owned()];
    expanded.extend(rest);
    Some(expanded)
}

fn run_local(catalogue: &Catalogue, options: &CliOptions, id: &str, args: &Value) -> ExitCode {
    if !options.client.human {
        let error = CommandError::denied("skills install and uninstall change files for the user and run only from their terminal")
            .with_hint("ask the user to run orbweave skills install");
        eprintln!("{}", error.line());
        return ExitCode::from(error.code.exit_code());
    }
    let places = skills::Places::current();
    let opts = skills::options_from(args);
    let actions =
        if id == "skills.install" { skills::install(&catalogue.registry, &opts, &places) } else { skills::uninstall(&opts, &places) };
    let value = json!({ "actions": actions });
    println!("{}", render(catalogue, id, &value, options.client.json));
    ExitCode::SUCCESS
}

fn follow(catalogue: &Catalogue, options: &CliOptions, words: &[String]) -> ExitCode {
    let (id, mut args) = match cli::parse(&catalogue.registry, words) {
        Ok(Invocation::Run { id, args }) => (id, args),
        Ok(Invocation::Print(text)) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    args["timeout"] = json!(crate::commands::surfaces::stream::WAIT_LIMIT_MS);
    let mut stdout = io::stdout();
    loop {
        let outcome = match call(&options.client, id, args.clone()) {
            Ok(outcome) => outcome,
            Err(error) => {
                complain(&error.message());
                return ExitCode::from(error.exit_code());
            }
        };
        let value = match outcome {
            Ok(value) => value,
            Err(failure) => {
                complain(&failure.line());
                return ExitCode::from(failure.exit_code());
            }
        };
        for event in value["events"].as_array().into_iter().flatten() {
            let line = if options.client.json {
                event.to_string()
            } else {
                render(catalogue, "events.read", &json!({ "events": [event], "cursor": "" }), false)
            };
            if writeln!(stdout, "{}", printable(&line, stdout.is_terminal())).and_then(|()| stdout.flush()).is_err() {
                return ExitCode::SUCCESS;
            }
        }
        if let Some(cursor) = value["cursor"].as_str() {
            args["since"] = json!(cursor);
        }
    }
}

pub fn run(options: CliOptions) -> ExitCode {
    let catalogue = Catalogue::load();
    let words = expand_setup(&options.words);
    if words.first().map(String::as_str) == Some("term") {
        return term::run(&options, &words[1..]);
    }
    if let Some(words) = follow_words(&words) {
        return follow(&catalogue, &options, &words);
    }
    let words = match std::env::current_dir().map_err(|error| error.to_string()).and_then(|cwd| expand_list_files(&words, &cwd)) {
        Ok(words) => words,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let invocation = match cli::parse(&catalogue.registry, &words) {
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
    if LOCAL_COMMANDS.contains(&id) && options.client.remote.is_none() {
        return run_local(&catalogue, &options, id, &args);
    }
    if let Some(code) = default_browser::run_local(id, &options.client, |value| render(&catalogue, id, value, options.client.json)) {
        return code;
    }
    match call(&options.client, id, args) {
        Err(error) => {
            complain(&error.message());
            ExitCode::from(error.exit_code())
        }
        Ok(Ok(value)) => {
            let text = render(&catalogue, id, &value, options.client.json);
            if !text.is_empty() {
                println!("{}", printable(&text, io::stdout().is_terminal()));
            }
            ExitCode::SUCCESS
        }
        Ok(Err(failure)) => {
            complain(&failure.line());
            ExitCode::from(failure.exit_code())
        }
    }
}

pub fn absolute_paths(fields: &[orbweave_registry::Field], mut args: Value, cwd: &std::path::Path) -> Value {
    let resolve = |value: &mut Value| {
        if let Some(raw) = value.as_str().filter(|raw| !raw.is_empty()) {
            let path = crate::commands::browse::navigation::expand_home(raw);
            *value = Value::String(cwd.join(path).display().to_string());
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

pub fn handoff(dir: &RunDir, launch: &LaunchOptions) -> ExitCode {
    let endpoint = match wait_for_endpoint(dir, LAUNCH_WAIT, None) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            eprintln!("orbweave: another instance holds the lock but is not ready: {}", error.message());
            return ExitCode::from(1);
        }
    };
    let options = ClientOptions { human: true, ..ClientOptions::default() };
    let open = json!({ "urls": launch.urls, "newWindow": launch.new_window });
    let result = Connection::open(&endpoint, &hello("handoff", &options)).and_then(|mut c| c.request(OPEN, open));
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

    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn page_text_cannot_send_codes_to_the_terminal() {
        let catalogue = Catalogue::load();
        let title = "Bank\x1b]0;x\x07\x1b[2J\r\u{9b}31m\u{7f}\u{8}\nnext\tcell";
        let value = json!({ "tabs": [{ "tab": "t1", "title": title, "url": "https://a.test/" }], "text": title });
        for id in ["tab.list", "page.text", "events.read"] {
            for as_json in [false, true] {
                let shown = printable(&render(&catalogue, id, &value, as_json), true).into_owned();
                assert!(!shown.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\t')), "{shown:?}");
            }
        }
        assert_eq!(printable("a\r\nb\tc é 漢\n", true), "a\nb\tc é 漢\n");
        assert_eq!(printable(title, false), title);
    }

    #[test]
    fn parallel_reads_urls_and_steps_from_files() {
        let dir = std::env::temp_dir().join(format!("ow-list-files-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("prs.txt"), "# pull requests\nhttps://a.test/pull/1\n\n  https://a.test/pull/2  \n").unwrap();
        std::fs::write(
            dir.join("extract.yaml"),
            "- tool: extract\n  fields:\n    title: css:h1@text\n    state: css:.State@text\n  as: pr\n- tool: page.info\n",
        )
        .unwrap();
        let expanded =
            expand_list_files(&words("parallel --urls prs.txt --steps=extract.yaml --concurrency 6 --urls https://b.test"), &dir).unwrap();
        let registry = Catalogue::load().registry;
        let Ok(Invocation::Run { id, args }) = cli::parse(&registry, &expanded) else { panic!("{expanded:?} did not parse") };
        assert_eq!(id, "parallel");
        assert_eq!(args["urls"], json!(["https://a.test/pull/1", "https://a.test/pull/2", "https://b.test"]));
        assert_eq!(args["steps"][0]["fields"]["title"], json!("css:h1@text"));
        assert_eq!(args["steps"][0]["as"], json!("pr"));
        assert_eq!(args["steps"][1]["tool"], json!("page.info"));
        assert_eq!(args["concurrency"], json!(6));

        let saved = expand_list_files(&words("macro save pr --steps extract.yaml"), &dir).unwrap();
        let Ok(Invocation::Run { id, args }) = cli::parse(&registry, &saved) else { panic!("{saved:?} did not parse") };
        assert_eq!((id, &args["steps"][1]["tool"]), ("macro.save", &json!("page.info")));

        let inline = words(r#"parallel --urls https://a.test --steps {"tool":"page.info"}"#);
        assert_eq!(expand_list_files(&inline, &dir).unwrap(), inline);
        assert_eq!(expand_list_files(&words("tabs list --urls prs.txt"), &dir).unwrap(), words("tabs list --urls prs.txt"));
        std::fs::write(dir.join("empty.txt"), "# nothing\n").unwrap();
        assert!(expand_list_files(&words("parallel --urls empty.txt"), &dir).unwrap_err().contains("lists nothing"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn setup_installs_everything() {
        assert_eq!(expand_setup(&words("setup --dry-run")), words("skills install --agent all --mcp --dry-run"));
        assert_eq!(expand_setup(&words("tabs list")), words("tabs list"));
    }

    #[test]
    fn follow_turns_events_into_a_wait_loop() {
        assert_eq!(follow_words(&words("events --follow --types load")), Some(words("events wait --types load")));
        assert_eq!(follow_words(&words("events read --follow")), Some(words("events wait")));
        assert_eq!(follow_words(&words("events read")), None);
    }

    #[test]
    fn local_commands_are_registry_commands() {
        let catalogue = Catalogue::load();
        for id in LOCAL_COMMANDS {
            assert!(catalogue.registry.get(id).is_some(), "{id}");
        }
    }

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
        let home = orbweave_sys::paths::home_dir().join("shot.png").display().to_string();
        assert_eq!(absolute_paths(&fields, json!({ "path": "~/shot.png" }), &cwd), json!({ "path": home }));
        let registry = Catalogue::load().registry;
        for line in [
            "vault import a.csv",
            "vault export a.csv",
            "tab save --output a.csv",
            "import arc --file a.csv",
            "backup target add folder a.csv",
        ] {
            let Ok(Invocation::Run { id, args }) = cli::parse(&registry, &words(line)) else { panic!("{line} did not parse") };
            let resolved = absolute_paths(&registry.get(id).unwrap().params, args, &cwd);
            assert!(resolved.to_string().contains(&json!(inside("a.csv")).to_string()), "{line}: {resolved}");
        }
    }
}
