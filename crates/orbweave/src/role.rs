pub const HIDDEN_ENV: &str = "ORBWEAVE_HIDDEN";
pub const AGENT_ENV: &str = "ORBWEAVE_AGENT";
pub const WATCH_PID_ENV: &str = "ORBWEAVE_WATCH_PID";
pub const URL_ENV: &str = "ORBWEAVE_URL";
pub const TOKEN_FILE_ENV: &str = "ORBWEAVE_TOKEN_FILE";

const AGENT_MARKERS: &[(&str, &str)] = &[
    ("CLAUDECODE", "claude-code"),
    ("CLAUDE_CODE_ENTRYPOINT", "claude-code"),
    ("CODEX_SANDBOX", "codex"),
    ("CODEX_THREAD_ID", "codex"),
    ("CURSOR_AGENT", "cursor"),
    ("GEMINI_CLI", "gemini"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub urls: Vec<String>,
    pub new_window: bool,
    pub hidden: bool,
    pub agents_only: bool,
    pub headless: Option<String>,
    pub listen: Option<String>,
    pub listen_auth: Option<String>,
    pub listen_scope: Option<String>,
    pub instance: Option<String>,
    pub data_dir: Option<String>,
    pub watch_pid: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientOptions {
    pub json: bool,
    pub no_launch: bool,
    pub agent: Option<String>,
    pub human: bool,
    pub instance: Option<String>,
    pub data_dir: Option<String>,
    pub remote: Option<String>,
    pub token_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub words: Vec<String>,
    pub client: ClientOptions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOptions {
    pub profile: String,
    pub packs: Vec<String>,
    pub client: ClientOptions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    Browser(LaunchOptions),
    Cli(CliOptions),
    Mcp(McpOptions),
    Version,
}

pub trait Environment {
    fn var(&self, key: &str) -> Option<String>;
    fn interactive(&self) -> bool;
}

pub struct ProcessEnvironment;

impl Environment for ProcessEnvironment {
    fn var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|value| !value.is_empty())
    }

    fn interactive(&self) -> bool {
        use std::io::IsTerminal;
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
    }
}

pub fn looks_like_url(word: &str) -> bool {
    word.contains("://") || word.starts_with("about:") || word.starts_with("data:")
}

pub fn address(word: &str) -> Option<String> {
    if looks_like_url(word) {
        return Some(word.to_owned());
    }
    let path = std::path::Path::new(word);
    (word.contains(['/', '\\', '.']) && path.is_file()).then(|| orbweave_platform::file_url(path)).flatten()
}

fn truthy(value: Option<String>) -> bool {
    value.is_some_and(|v| !matches!(v.as_str(), "0" | "false" | "no" | "off"))
}

pub fn parse(args: &[String], env: &dyn Environment) -> Result<Role, String> {
    let mut client = ClientOptions::default();
    let mut hidden = truthy(env.var(HIDDEN_ENV));
    let mut new_window = false;
    let mut rest: Vec<String> = Vec::new();
    let mut index = 0;
    let mut leading = true;
    while index < args.len() {
        let word = args[index].as_str();
        index += 1;
        let mut value = |name: &str| -> Result<String, String> {
            let value = args.get(index).cloned().ok_or_else(|| format!("--{name} expects a value"))?;
            index += 1;
            Ok(value)
        };
        match word {
            "--json" => client.json = true,
            "--no-launch" => client.no_launch = true,
            "--hidden" => hidden = true,
            "--new-window" if leading => new_window = true,
            "--version" | "-V" if leading => return Ok(Role::Version),
            "--agent" if leading => client.agent = Some(value("agent")?),
            "--instance" if leading => client.instance = Some(value("instance")?),
            "--data-dir" if leading => client.data_dir = Some(value("data-dir")?),
            "--remote" if leading => client.remote = Some(value("remote")?),
            "--token-file" if leading => client.token_file = Some(value("token-file")?),
            _ => {
                if !word.starts_with('-') {
                    leading = false;
                }
                rest.push(word.to_owned());
            }
        }
    }
    if client.agent.is_none() {
        client.agent = env.var(AGENT_ENV);
    }
    if client.remote.is_none() {
        client.remote = env.var(URL_ENV);
    }
    if client.token_file.is_none() {
        client.token_file = env.var(TOKEN_FILE_ENV);
    }
    if client.agent.is_none() {
        client.agent = AGENT_MARKERS.iter().find(|(key, _)| env.var(key).is_some()).map(|(_, name)| (*name).to_owned());
    }
    client.human = client.agent.is_none() && env.interactive();
    let watch_pid = env.var(WATCH_PID_ENV).and_then(|pid| pid.parse().ok());
    let browser = |urls: Vec<String>| LaunchOptions {
        urls,
        new_window,
        hidden,
        instance: client.instance.clone(),
        data_dir: client.data_dir.clone(),
        watch_pid,
        ..LaunchOptions::default()
    };
    match rest.first().map(String::as_str) {
        None => Ok(Role::Browser(browser(Vec::new()))),
        Some("version") if rest.len() == 1 => Ok(Role::Version),
        Some(first) if address(first).is_some() => {
            Ok(Role::Browser(browser(rest.into_iter().map(|word| address(&word).unwrap_or(word)).collect())))
        }
        Some("serve") => serve(&rest[1..], browser(Vec::new())),
        Some(first) if first == "--headless" || first.starts_with("--headless=") => serve(&rest, browser(Vec::new())),
        Some("mcp") => mcp(&rest[1..], client),
        Some(_) => Ok(Role::Cli(CliOptions { words: rest, client })),
    }
}

pub fn instance_of(role: &Role) -> Option<&str> {
    match role {
        Role::Browser(options) => options.instance.as_deref(),
        Role::Cli(options) => options.client.instance.as_deref(),
        Role::Mcp(options) => options.client.instance.as_deref(),
        Role::Version => None,
    }
}

pub fn data_dir_of(role: &Role) -> Option<&str> {
    match role {
        Role::Browser(options) => options.data_dir.as_deref(),
        Role::Cli(options) => options.client.data_dir.as_deref(),
        Role::Mcp(options) => options.client.data_dir.as_deref(),
        Role::Version => None,
    }
}

pub fn prepare(role: Role) -> Result<Role, String> {
    if let Some(path) = data_dir_of(&role) {
        orbweave_sys::paths::select_data_dir(std::path::Path::new(path))?;
    }
    if let Some(name) = instance_of(&role) {
        orbweave_sys::paths::select_instance(name)?;
    }
    Ok(role)
}

fn serve(args: &[String], mut options: LaunchOptions) -> Result<Role, String> {
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        index += 1;
        match word {
            "--agents-only" => options.agents_only = true,
            "--instance" => {
                options.instance = Some(args.get(index).cloned().ok_or("--instance expects a name")?);
                index += 1;
            }
            "--headless" => {
                options.agents_only = true;
                options.headless = Some("auto".into());
            }
            "--listen" => {
                options.listen = Some(args.get(index).cloned().ok_or("--listen expects an address")?);
                index += 1;
            }
            "--auth" => {
                let auth = args.get(index).cloned().ok_or("--auth expects token-env:NAME or token-file:PATH")?;
                if !auth.starts_with("token-env:") && !auth.starts_with("token-file:") {
                    return Err(format!("unknown --auth {auth}; use token-env:NAME or token-file:PATH"));
                }
                options.listen_auth = Some(auth);
                index += 1;
            }
            "--scope" => {
                let scope = args.get(index).cloned().ok_or("--scope expects read, interact or full")?;
                if !matches!(scope.as_str(), "read" | "interact" | "full") {
                    return Err(format!("unknown --scope {scope}; use read, interact or full"));
                }
                options.listen_scope = Some(scope);
                index += 1;
            }
            other => match other.strip_prefix("--headless=") {
                Some(mode) => {
                    options.agents_only = true;
                    options.headless = Some(mode.to_owned());
                }
                None => options.urls.push(address(other).ok_or_else(|| format!("unknown serve flag {other}"))?),
            },
        }
    }
    Ok(Role::Browser(options))
}

fn mcp(args: &[String], client: ClientOptions) -> Result<Role, String> {
    let mut options = McpOptions { profile: "core".into(), packs: Vec::new(), client };
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        index += 1;
        let mut value = || -> Result<String, String> {
            let value = args.get(index).cloned().ok_or_else(|| format!("{word} expects a value"))?;
            index += 1;
            Ok(value)
        };
        match word {
            "--profile" => options.profile = value()?,
            "--packs" => options.packs.extend(value()?.split(',').map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned)),
            other => return Err(format!("unknown mcp flag {other}")),
        }
    }
    if !matches!(options.profile.as_str(), "core" | "full") {
        return Err(format!("unknown profile {}; use core or full", options.profile));
    }
    Ok(Role::Mcp(options))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct FakeEnv {
        vars: HashMap<&'static str, &'static str>,
        interactive: bool,
    }

    impl Environment for FakeEnv {
        fn var(&self, key: &str) -> Option<String> {
            self.vars.get(key).map(|v| (*v).to_owned())
        }

        fn interactive(&self) -> bool {
            self.interactive
        }
    }

    fn env(vars: &[(&'static str, &'static str)], interactive: bool) -> FakeEnv {
        FakeEnv { vars: vars.iter().copied().collect(), interactive }
    }

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn no_arguments_starts_the_browser() {
        assert_eq!(parse(&[], &env(&[], true)), Ok(Role::Browser(LaunchOptions::default())));
    }

    #[test]
    fn a_bare_url_starts_or_hands_off_to_the_browser() {
        let Ok(Role::Browser(options)) = parse(&words("https://example.com"), &env(&[], true)) else { panic!("browser") };
        assert_eq!(options.urls, vec!["https://example.com".to_string()]);
    }

    #[test]
    fn a_file_opens_in_the_browser_and_a_missing_one_is_a_command() {
        let path = std::env::temp_dir().join(format!("ow page {}.html", orbweave_sys::random_u64()));
        std::fs::write(&path, "<p>hello").expect("a page");
        let word = path.to_string_lossy().into_owned();
        let Ok(Role::Browser(options)) = parse(std::slice::from_ref(&word), &env(&[], true)) else { panic!("browser") };
        assert_eq!(options.urls.len(), 1);
        assert!(options.urls[0].starts_with("file:///") && options.urls[0].contains("/ow%20page%20"), "{:?}", options.urls);
        std::fs::remove_file(&path).expect("removed");
        assert!(matches!(parse(&[word], &env(&[], true)), Ok(Role::Cli(_))));
    }

    #[test]
    fn a_new_window_can_be_asked_for_with_or_without_addresses() {
        for (line, urls) in [("--new-window", 0), ("--new-window https://a.test", 1)] {
            let Ok(Role::Browser(options)) = parse(&words(line), &env(&[], true)) else { panic!("browser") };
            assert!(options.new_window && options.urls.len() == urls, "{options:?}");
        }
    }

    #[test]
    fn hidden_mode_comes_from_the_flag_or_the_environment() {
        let Ok(Role::Browser(options)) = parse(&words("--hidden"), &env(&[], true)) else { panic!("browser") };
        assert!(options.hidden);
        let Ok(Role::Browser(options)) = parse(&[], &env(&[(HIDDEN_ENV, "1"), (WATCH_PID_ENV, "42")], true)) else { panic!("browser") };
        assert!(options.hidden);
        assert_eq!(options.watch_pid, Some(42));
    }

    #[test]
    fn serve_flags_configure_agent_only_and_headless_runs() {
        let Ok(Role::Browser(options)) = parse(&words("serve --agents-only"), &env(&[], false)) else { panic!("browser") };
        assert!(options.agents_only);
        assert_eq!(options.headless, None);
        let Ok(Role::Browser(options)) = parse(&words("serve --headless=xvfb --listen 0.0.0.0:7777"), &env(&[], false)) else {
            panic!("browser")
        };
        assert_eq!(options.headless.as_deref(), Some("xvfb"));
        assert_eq!(options.listen.as_deref(), Some("0.0.0.0:7777"));
        let Ok(Role::Browser(options)) =
            parse(&words("serve --listen 0.0.0.0:7777 --auth token-env:OW_TOKEN --scope interact"), &env(&[], false))
        else {
            panic!("browser")
        };
        assert_eq!(options.listen_auth.as_deref(), Some("token-env:OW_TOKEN"));
        assert_eq!(options.listen_scope.as_deref(), Some("interact"));
        assert!(parse(&words("serve --auth basic"), &env(&[], false)).is_err());
        assert!(parse(&words("serve --scope admin"), &env(&[], false)).is_err());
        assert!(parse(&words("serve --bogus"), &env(&[], false)).is_err());
        let Ok(Role::Browser(options)) = parse(&words("--headless"), &env(&[], false)) else { panic!("browser") };
        assert_eq!(options.headless.as_deref(), Some("auto"));
    }

    #[test]
    fn command_words_make_a_cli_call_with_global_flags_removed() {
        let Ok(Role::Cli(cli)) = parse(&words("--agent codex tab open https://a.test --json"), &env(&[], true)) else { panic!("cli") };
        assert_eq!(cli.words, words("tab open https://a.test"));
        assert!(cli.client.json);
        assert_eq!(cli.client.agent.as_deref(), Some("codex"));
        assert!(!cli.client.human);
    }

    #[test]
    fn agent_flags_after_the_command_belong_to_the_command() {
        let Ok(Role::Cli(cli)) = parse(&words("skills install --agent claude"), &env(&[], true)) else { panic!("cli") };
        assert_eq!(cli.words, words("skills install --agent claude"));
        assert_eq!(cli.client.agent, None);
        assert!(cli.client.human);
    }

    #[test]
    fn agent_environments_are_never_human() {
        let Ok(Role::Cli(cli)) = parse(&words("tabs list"), &env(&[("CODEX_SANDBOX", "1")], true)) else { panic!("cli") };
        assert!(!cli.client.human);
        assert_eq!(cli.client.agent.as_deref(), Some("codex"));
        let Ok(Role::Cli(cli)) = parse(&words("tabs list"), &env(&[], false)) else { panic!("cli") };
        assert!(!cli.client.human);
        let Ok(Role::Cli(cli)) = parse(&words("tabs list"), &env(&[(AGENT_ENV, "ci")], true)) else { panic!("cli") };
        assert_eq!(cli.client.agent.as_deref(), Some("ci"));
    }

    #[test]
    fn a_data_dir_comes_from_the_global_flag() {
        let role = parse(&words("--data-dir /srv/orbweave backup run --schedule s1"), &env(&[], false)).unwrap();
        assert_eq!(data_dir_of(&role), Some("/srv/orbweave"));
        let role = parse(&words("--data-dir /srv/orbweave serve --agents-only"), &env(&[], false)).unwrap();
        assert_eq!(data_dir_of(&role), Some("/srv/orbweave"));
        assert_eq!(data_dir_of(&parse(&words("tabs list"), &env(&[], false)).unwrap()), None);
        assert!(prepare(parse(&words("--data-dir relative tabs list"), &env(&[], false)).unwrap()).is_err());
    }

    #[test]
    fn instances_come_from_the_global_flag_or_serve() {
        let role = parse(&words("--instance work tabs list"), &env(&[], false)).unwrap();
        assert_eq!(instance_of(&role), Some("work"));
        let role = parse(&words("serve --agents-only --instance ci"), &env(&[], false)).unwrap();
        assert_eq!(instance_of(&role), Some("ci"));
        let role = parse(&words("--instance work mcp"), &env(&[], false)).unwrap();
        assert_eq!(instance_of(&role), Some("work"));
        assert_eq!(instance_of(&parse(&words("tabs list"), &env(&[], false)).unwrap()), None);
    }

    #[test]
    fn mcp_takes_a_profile_and_packs() {
        let Ok(Role::Mcp(mcp)) = parse(&words("mcp --profile core --packs forms,network"), &env(&[], false)) else { panic!("mcp") };
        assert_eq!(mcp.profile, "core");
        assert_eq!(mcp.packs, vec!["forms".to_string(), "network".to_string()]);
        assert!(parse(&words("mcp --profile tiny"), &env(&[], false)).is_err());
    }

    #[test]
    fn version_is_printed_without_a_browser() {
        assert_eq!(parse(&words("--version"), &env(&[], true)), Ok(Role::Version));
        assert_eq!(parse(&words("version"), &env(&[], true)), Ok(Role::Version));
    }
}
