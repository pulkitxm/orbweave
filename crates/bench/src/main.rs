mod browsers;
mod keys;
mod machine;
mod probe;
mod report;
mod server;
mod spawn;
mod stats;
mod suites;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

use browsers::{Browser, Installed, Setup};
use server::Server;

pub const CORPUS: [&str; 10] = [
    "article-1.html",
    "docs.html",
    "shop.html",
    "news.html",
    "table.html",
    "forum.html",
    "article-2.html",
    "search.html",
    "dashboard.html",
    "article-3.html",
];

const SUITES: [&str; 11] = ["size", "startup", "tabs", "load", "idle", "memory", "sleep", "crowd", "agent", "busy", "rest"];
const SOAK: &str = "soak";

pub const BLANK: &str = "blank-ntp.html";

const USAGE: &str = "usage: bench <preflight|size|startup|tabs|load|idle|memory|sleep|crowd|agent|busy|rest|soak|all|report> [options]

suites:
  preflight           print the machine and whether it is quiet enough to measure
  size                size of the orbweave binary (and app bundles on macOS)
  startup             warm start, and cold start with --cold
  tabs                opening a tab in a running browser
  load                page load times over the local corpus
  idle                CPU use at rest, and CPU time used to get there
  memory              memory with a number of open tabs
  sleep               orbweave memory before and after its tabs go to sleep
  crowd               orbweave start, tab opening and rest with 300 tabs in the profile
  agent               orbweave command latency over the CLI and MCP
  busy                agents at work next to a person who types and switches tabs
  rest                CPU use and wakeups with 1, 20 and 100 awake tabs
  soak                the busy work in a loop, with what is left after each cycle (not in all)
  all                 every suite above but soak
  report DIR [--html] print the results in a directory again as tables

options:
  --runs N            measured repetitions per scenario and browser
  --warmup N          discarded launches before measuring (startup, agent)
  --cold N            cold starts per browser; drops the file cache, needs root or passwordless sudo
  --opens N           tabs opened per run (tabs, crowd, default 5)
  --pages N           corpus pages to use (load, idle, default 10)
  --duration S        idle sampling window in seconds (default 60)
  --agents LIST       agents at work at once (busy, soak uses the largest, default 1,5,10,20)
  --think MS          pause of an agent between two commands (busy, soak, default 250)
  --settle S          seconds to wait after pages load (default 15 idle, 10 memory)
  --window S          memory sampling window in seconds (default 10)
  --tabs LIST         tab counts, such as 1,10,30 (memory), 20 (sleep) or 300 (crowd, sleeping tabs in busy and soak)
  --own-sites         open every tab from its own site, N.localhost (memory, sleep)
  --sleep-after S     bench tab sleep timer in seconds (sleep, default 30)
  --browsers LIST     orbweave,chromium,chrome,firefox,brave,epiphany,orbweave-open (default: all)
  --browser-path B=P  use the browser B at the path P
  --app PATH          orbweave release binary (default: <target>/release/orbweave)
  --out DIR           results directory (default: <target>/bench-results)
  --seed N            seed for the interleaved order
  --strict            refuse to run unless the preflight passes";

pub struct Options {
    pub suite: String,
    pub runs: Option<usize>,
    pub warmup: Option<usize>,
    pub cold: usize,
    pub opens: usize,
    pub pages: usize,
    pub duration_s: u64,
    pub settle_s: Option<u64>,
    pub window_s: u64,
    pub tabs: Option<Vec<usize>>,
    pub agents: Vec<usize>,
    pub think_ms: usize,
    pub sleep_after_s: u64,
    pub own_sites: bool,
    pub browsers: Option<Vec<Browser>>,
    pub browser_paths: Vec<(Browser, PathBuf)>,
    pub app: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub seed: Option<u64>,
    pub strict: bool,
    pub html: bool,
    pub rest: Vec<String>,
}

fn counts(list: &str, what: &str) -> Result<Vec<usize>, String> {
    list.split(',').map(|n| n.trim().parse::<usize>().map_err(|_| format!("bad {what} count {n}"))).collect()
}

pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        suite: String::new(),
        runs: None,
        warmup: None,
        cold: 0,
        opens: 5,
        pages: CORPUS.len(),
        duration_s: 60,
        settle_s: None,
        window_s: 10,
        tabs: None,
        agents: vec![1, 5, 10, 20],
        think_ms: 250,
        sleep_after_s: 30,
        own_sites: false,
        browsers: None,
        browser_paths: Vec::new(),
        app: None,
        out: None,
        seed: None,
        strict: false,
        html: false,
        rest: Vec::new(),
    };
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let mut value = |name: &str| words.next().cloned().ok_or_else(|| format!("{name} expects a value"));
        let number = |text: String, name: &str| text.parse::<u64>().map_err(|_| format!("{name} expects a number, got {text}"));
        match word.as_str() {
            "--runs" => options.runs = Some(number(value("--runs")?, "--runs")? as usize),
            "--warmup" => options.warmup = Some(number(value("--warmup")?, "--warmup")? as usize),
            "--cold" => options.cold = number(value("--cold")?, "--cold")? as usize,
            "--opens" => options.opens = number(value("--opens")?, "--opens")?.max(1) as usize,
            "--pages" => options.pages = (number(value("--pages")?, "--pages")? as usize).clamp(1, CORPUS.len()),
            "--duration" => options.duration_s = number(value("--duration")?, "--duration")?,
            "--settle" => options.settle_s = Some(number(value("--settle")?, "--settle")?),
            "--window" => options.window_s = number(value("--window")?, "--window")?,
            "--sleep-after" => options.sleep_after_s = number(value("--sleep-after")?, "--sleep-after")?,
            "--tabs" => options.tabs = Some(counts(&value("--tabs")?, "tab")?),
            "--agents" => options.agents = counts(&value("--agents")?, "agent")?,
            "--think" => options.think_ms = number(value("--think")?, "--think")? as usize,
            "--browsers" => {
                let list = value("--browsers")?;
                let browsers = list
                    .split(',')
                    .map(|b| Browser::parse(b.trim()).ok_or_else(|| format!("unknown browser {b}")))
                    .collect::<Result<Vec<_>, _>>()?;
                options.browsers = Some(browsers);
            }
            "--app" => options.app = Some(PathBuf::from(value("--app")?)),
            "--browser-path" => {
                let text = value("--browser-path")?;
                let (name, path) = text.split_once('=').ok_or("--browser-path expects browser=path")?;
                let browser = Browser::parse(name).filter(|b| !b.is_orbweave()).ok_or_else(|| format!("unknown browser {name}"))?;
                options.browser_paths.push((browser, PathBuf::from(path)));
            }
            "--out" => options.out = Some(PathBuf::from(value("--out")?)),
            "--seed" => options.seed = Some(number(value("--seed")?, "--seed")?),
            "--own-sites" => options.own_sites = true,
            "--strict" => options.strict = true,
            "--html" => options.html = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if options.suite.is_empty() => options.suite = other.to_owned(),
            other => options.rest.push(other.to_owned()),
        }
    }
    if options.suite.is_empty() {
        return Err("no suite given".into());
    }
    Ok(options)
}

pub struct Ctx {
    pub root: PathBuf,
    pub out: PathBuf,
    pub started_secs: i64,
    pub setup: Setup,
    pub server: Server,
    pub browsers: Vec<Browser>,
    pub missing: Vec<(Browser, String)>,
    pub browser_info: Vec<Value>,
    pub options: Options,
    pub machine: Value,
    pub preflight: Value,
    pub seed: u64,
}

impl Ctx {
    pub fn runs(&self, default: usize) -> usize {
        self.options.runs.unwrap_or(default).max(1)
    }

    pub fn warmup(&self, default: usize) -> usize {
        self.options.warmup.unwrap_or(default)
    }

    pub fn has(&self, browser: Browser) -> bool {
        self.browsers.contains(&browser)
    }

    pub fn compared(&self) -> Vec<Browser> {
        self.browsers.iter().copied().filter(|b| *b != Browser::OrbweaveOpen).collect()
    }

    pub fn new_run(&self, suite: &str, browsers: &[Browser], config: Value) -> report::Run {
        let mut base = json!({
            "seed": self.seed,
            "browsers": browsers.iter().map(|b| b.id()).collect::<Vec<_>>(),
            "corpus": corpus_digest(&self.root.join("bench/corpus")),
            "memory_measure": probe::MEMORY_MEASURE,
            "window": if cfg!(target_os = "macos") {
                "no windows on screen: orbweave in hidden mode, the others headless"
            } else {
                "normal windows on the current display"
            },
        });
        if let (Value::Object(base), Value::Object(extra)) = (&mut base, config) {
            base.extend(extra);
        }
        let mut run = report::Run::new(suite, self.started_secs, self.machine.clone(), self.preflight.clone(), base);
        run.browsers = self.browser_info.iter().filter(|info| browsers.iter().any(|b| info["id"] == b.id())).cloned().collect();
        for (browser, why) in &self.missing {
            run.skip(suite, browser.id(), why);
        }
        run
    }

    pub fn urls(&self, tag: &str, tabs: usize) -> Vec<String> {
        if tabs <= 1 {
            return vec![self.server.url(BLANK, tag, 0)];
        }
        (0..tabs).map(|i| self.tab_url(tag, i)).collect()
    }

    pub fn tab_url(&self, tag: &str, index: usize) -> String {
        let host = if self.options.own_sites { format!("{index}.localhost") } else { server::HOST.to_owned() };
        self.server.url_at(&host, self.page(index), tag, index)
    }

    pub fn page(&self, index: usize) -> &'static str {
        CORPUS[index % CORPUS.len()]
    }

    pub fn shuffled(&self, round: usize, items: &[Browser]) -> Vec<Browser> {
        let mut order = items.to_vec();
        stats::Rng::new(self.seed ^ (round as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)).shuffle(&mut order);
        order
    }

    pub fn tag(&self, label: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        format!("{label}{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }

    pub fn finish(&self, run: &report::Run) -> Result<(), String> {
        let path = run.write(&self.out).map_err(|e| format!("cannot write results: {e}"))?;
        println!("{}", report::markdown(&run.to_json()));
        println!("wrote {}", path.display());
        if run.is_empty() { Err(format!("the {} suite measured nothing", run.suite)) } else { Ok(()) }
    }
}

pub fn corpus_digest(dir: &Path) -> Value {
    let mut files = Vec::new();
    collect(dir, &mut files);
    files.sort();
    let mut bytes = 0u64;
    let mut all = Vec::new();
    for file in &files {
        if let Ok(data) = std::fs::read(file) {
            bytes += data.len() as u64;
            all.extend_from_slice(file.strip_prefix(dir).unwrap_or(file).display().to_string().as_bytes());
            all.extend_from_slice(&data);
        }
    }
    let hex: String = orbweave_sys::sha256(&all).iter().map(|b| format!("{b:02x}")).collect();
    json!({"files": files.len(), "bytes": bytes, "sha256": hex})
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).map(Path::to_path_buf).unwrap_or_default()
}

fn target_dir(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from)
}

fn report_dir(options: &Options) -> Result<(), String> {
    let dir = options.rest.first().ok_or("report expects a results directory")?;
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    for path in paths {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let doc: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if options.html {
            println!("<h3>{}</h3>\n{}", report::escape(doc["suite"].as_str().unwrap_or("")), report::comparison_html(&doc));
        } else {
            println!("{}", report::markdown(&doc));
        }
    }
    Ok(())
}

fn run(options: Options) -> Result<(), String> {
    if options.suite == "report" {
        return report_dir(&options);
    }
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Err("the harness measures macOS and Linux".into());
    }
    if !SUITES.contains(&options.suite.as_str()) && !["all", "preflight", SOAK].contains(&options.suite.as_str()) {
        return Err(format!("unknown suite {}\n{USAGE}", options.suite));
    }
    let root = workspace_root();
    let preflight = machine::preflight(options.strict);
    if !preflight.passed {
        let failed = preflight.value["failed"].to_string();
        if options.strict {
            return Err(format!("preflight failed in strict mode: {failed}"));
        }
        eprintln!("bench: warning: preflight failed {failed}; the results are not from a quiet machine");
    }
    if options.suite == "preflight" {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"machine": machine::info(), "preflight": preflight.value})).unwrap_or_default()
        );
        return Ok(());
    }
    if cfg!(target_os = "linux") && std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return Err("no display: run in a desktop session, or under xvfb-run to try the harness".into());
    }
    let app = options.app.clone().unwrap_or_else(|| target_dir(&root).join("release/orbweave"));
    if !app.is_file() {
        return Err(format!("no orbweave binary at {}; build it with cargo build --release -p orbweave or pass --app", app.display()));
    }
    let app = std::fs::canonicalize(&app).map_err(|e| e.to_string())?;
    let work = std::env::temp_dir().join(format!("orbweave-bench-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let work = std::fs::canonicalize(&work).map_err(|e| e.to_string())?;
    let result = measure(options, root, app, work.clone(), preflight.value);
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn detect(options: &Options) -> (Vec<Browser>, Vec<Installed>, Vec<(Browser, String)>) {
    let search: Vec<PathBuf> = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    let wanted = options
        .browsers
        .clone()
        .unwrap_or_else(|| Browser::ALL.into_iter().filter(|b| cfg!(target_os = "macos") || *b != Browser::OrbweaveOpen).collect());
    let (mut present, mut installed, mut missing) = (Vec::new(), Vec::new(), Vec::new());
    for browser in wanted {
        if browser == Browser::OrbweaveOpen && !cfg!(target_os = "macos") {
            missing.push((browser, "only exists on macOS".into()));
            continue;
        }
        if !browser.is_orbweave() {
            let given = options.browser_paths.iter().find(|(b, _)| *b == browser).map(|(_, path)| path.as_path());
            match browsers::find(browser, given, &search) {
                Ok(path) => installed.push(Installed { browser, path }),
                Err(why) => {
                    missing.push((browser, why));
                    continue;
                }
            }
        }
        present.push(browser);
    }
    (present, installed, missing)
}

fn copy_app(app: &Path, work: &Path) -> std::io::Result<PathBuf> {
    let built_in = work.join(app.parent().and_then(Path::file_name).unwrap_or_default());
    std::fs::create_dir_all(&built_in)?;
    let copy = built_in.join(app.file_name().unwrap_or_default());
    std::fs::copy(app, &copy)?;
    Ok(copy)
}

fn measure(options: Options, root: PathBuf, app: PathBuf, work: PathBuf, preflight: Value) -> Result<(), String> {
    let (browsers, competitors, missing) = detect(&options);
    for (browser, why) in &missing {
        eprintln!("bench: skipping {}: {why}", browser.id());
    }
    let app = copy_app(&app, &work).map_err(|e| format!("cannot copy {}: {e}", app.display()))?;
    let bundle = if cfg!(target_os = "macos") && (browsers.contains(&Browser::OrbweaveOpen) || ["size", "all"].contains(&&*options.suite)) {
        Some(browsers::assemble_bundle(&app, &root, &work)?)
    } else {
        None
    };
    let setup = Setup { app, bundle, competitors, work };
    let browser_info = browsers.iter().map(|b| json!({"id": b.id(), "version": setup.version(*b)})).collect();
    let server = Server::start(root.join("bench/corpus")).map_err(|e| format!("cannot start the corpus server: {e}"))?;
    let ctx = Ctx {
        out: options.out.clone().unwrap_or_else(|| target_dir(&root).join("bench-results")),
        started_secs: orbweave_sys::now_secs(),
        root,
        setup,
        server,
        browsers,
        missing,
        browser_info,
        machine: machine::info(),
        preflight,
        seed: options.seed.unwrap_or_else(|| orbweave_sys::now_ms() as u64),
        options,
    };
    let suites = if ctx.options.suite == "all" { SUITES.to_vec() } else { vec![ctx.options.suite.as_str()] };
    let mut failures = Vec::new();
    for suite in suites {
        let outcome = match suite {
            "size" => suites::size::run(&ctx),
            "startup" => suites::startup::run(&ctx),
            "tabs" => suites::tabs::run(&ctx),
            "load" => suites::load::run(&ctx),
            "idle" => suites::idle::run(&ctx),
            "memory" => suites::memory::run(&ctx),
            "sleep" => suites::sleep::run(&ctx),
            "crowd" => suites::crowd::run(&ctx),
            "busy" => suites::busy::run(&ctx),
            "rest" => suites::busy::rest(&ctx),
            SOAK => suites::busy::soak(&ctx),
            _ => suites::agent::run(&ctx),
        };
        failures.extend(outcome.err());
    }
    if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") || args.is_empty() {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let outcome = parse(&args).and_then(run);
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bench: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_browser_runs_from_a_copy_in_the_work_folder() {
        let dir = std::env::temp_dir().join(format!("orbweave-bench-copy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("target/release")).unwrap();
        std::fs::write(dir.join("target/release/orbweave"), b"binary").unwrap();
        let copy = copy_app(&dir.join("target/release/orbweave"), &dir.join("work")).unwrap();
        assert_eq!(copy, dir.join("work/release/orbweave"));
        assert_eq!(std::fs::read(&copy).unwrap(), b"binary");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn options_are_parsed() {
        let options = parse(&words("memory --runs 3 --tabs 1,10,30 --browsers orbweave,chrome --strict --duration 5")).unwrap();
        assert_eq!(options.suite, "memory");
        assert_eq!(options.runs, Some(3));
        assert_eq!(options.tabs, Some(vec![1, 10, 30]));
        assert_eq!(options.browsers, Some(vec![Browser::Orbweave, Browser::Chrome]));
        assert!(options.strict);
        assert!(!options.own_sites);
        let busy = parse(&words("busy --agents 1,20 --think 0")).unwrap();
        assert_eq!((busy.agents, busy.think_ms), (vec![1, 20], 0));
        assert!(parse(&words("busy --agents many")).is_err());
        assert!(parse(&words("sleep --own-sites")).unwrap().own_sites);
        assert_eq!(options.duration_s, 5);
        assert!(parse(&words("memory --runs many")).is_err());
        assert!(parse(&words("memory --browsers safari")).is_err());
        assert!(parse(&words("--runs 3")).is_err());
        assert!(parse(&words("idle --bogus")).is_err());
        let options = parse(&words("load --pages 99 --cold 2 --browser-path firefox=/opt/ff/firefox")).unwrap();
        assert_eq!((options.pages, options.cold), (CORPUS.len(), 2));
        assert_eq!(options.browser_paths, vec![(Browser::Firefox, PathBuf::from("/opt/ff/firefox"))]);
        assert!(parse(&words("load --browser-path orbweave=/x")).is_err());
        let report = parse(&words("report bench/results/x --html")).unwrap();
        assert_eq!(report.rest, vec!["bench/results/x".to_string()]);
        assert!(report.html);
    }

    #[test]
    fn the_corpus_is_small_and_local() {
        let dir = workspace_root().join("bench/corpus");
        let digest = corpus_digest(&dir);
        assert!(digest["bytes"].as_u64().unwrap() < 1_000_000);
        for page in CORPUS {
            let text = std::fs::read_to_string(dir.join(page)).unwrap();
            assert!(text.contains("/beacon.js"), "{page}");
            assert!(!text.contains("http://") && !text.contains("https://"), "{page} links outside the corpus");
        }
    }
}
