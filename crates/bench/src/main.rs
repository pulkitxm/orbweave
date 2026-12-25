mod browsers;
mod machine;
mod probe;
mod report;
mod server;
mod spawn;
mod stats;
mod suites;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value, json};

use browsers::{Browser, Setup};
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

const USAGE: &str = "usage: bench <preflight|size|startup|idle|memory|sleep|agent|all|report> [options]

options:
  --runs N            measured repetitions per scenario and browser
  --warmup N          discarded launches before measuring (startup, agent)
  --duration S        idle sampling window in seconds (default 60)
  --settle S          seconds to wait after pages load (default 15 idle, 10 memory)
  --window S          memory sampling window in seconds (default 10)
  --tabs LIST         tab counts, such as 1,10,30 (memory) or 20 (sleep)
  --sleep-after S     bench tab sleep timer in seconds (sleep suite, default 30)
  --browsers LIST     orbweave,orbweave-open,chrome (default: all that are present)
  --app PATH          orbweave release binary (default: <target>/release/orbweave)
  --chrome PATH       Chrome app bundle (default: /Applications/Google Chrome.app)
  --out DIR           results directory (default: bench/results)
  --seed N            seed for the interleaved order
  --strict            refuse to run unless the reference machine preflight passes
report <dir> [--html]  print the results in a directory as markdown or HTML tables";

pub struct Options {
    pub suite: String,
    pub runs: Option<usize>,
    pub warmup: Option<usize>,
    pub duration_s: u64,
    pub settle_s: Option<u64>,
    pub window_s: u64,
    pub tabs: Option<Vec<usize>>,
    pub sleep_after_s: u64,
    pub browsers: Option<Vec<Browser>>,
    pub app: Option<PathBuf>,
    pub chrome: PathBuf,
    pub out: Option<PathBuf>,
    pub seed: Option<u64>,
    pub strict: bool,
    pub html: bool,
    pub rest: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        suite: String::new(),
        runs: None,
        warmup: None,
        duration_s: 60,
        settle_s: None,
        window_s: 10,
        tabs: None,
        sleep_after_s: 30,
        browsers: None,
        app: None,
        chrome: PathBuf::from("/Applications/Google Chrome.app"),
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
            "--duration" => options.duration_s = number(value("--duration")?, "--duration")?,
            "--settle" => options.settle_s = Some(number(value("--settle")?, "--settle")?),
            "--window" => options.window_s = number(value("--window")?, "--window")?,
            "--sleep-after" => options.sleep_after_s = number(value("--sleep-after")?, "--sleep-after")?,
            "--tabs" => {
                let list = value("--tabs")?;
                let tabs = list
                    .split(',')
                    .map(|t| t.trim().parse::<usize>().map_err(|_| format!("bad tab count {t}")))
                    .collect::<Result<Vec<_>, _>>()?;
                options.tabs = Some(tabs);
            }
            "--browsers" => {
                let list = value("--browsers")?;
                let browsers = list
                    .split(',')
                    .map(|b| Browser::parse(b.trim()).ok_or_else(|| format!("unknown browser {b}")))
                    .collect::<Result<Vec<_>, _>>()?;
                options.browsers = Some(browsers);
            }
            "--app" => options.app = Some(PathBuf::from(value("--app")?)),
            "--chrome" => options.chrome = PathBuf::from(value("--chrome")?),
            "--out" => options.out = Some(PathBuf::from(value("--out")?)),
            "--seed" => options.seed = Some(number(value("--seed")?, "--seed")?),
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
    pub setup: Setup,
    pub server: Server,
    pub browsers: Vec<Browser>,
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

    pub fn config(&self, extra: Value) -> Value {
        let mut base = json!({
            "seed": self.seed,
            "browsers": self.browsers.iter().map(|b| b.id()).collect::<Vec<_>>(),
            "corpus": corpus_digest(&self.root.join("bench/corpus")),
            "chrome_flags": browsers::CHROME_FLAGS,
            "orbweave_mode": "hidden test mode (offscreen window, occlusion detection off), bench log on, update checks and backups off, fresh data directory per launch",
            "chrome_mode": "opened with open -g -n, fresh temporary --user-data-dir per launch, offscreen window",
        });
        if let (Value::Object(base), Value::Object(extra)) = (&mut base, extra) {
            base.extend(extra);
        }
        base
    }

    pub fn browser_info(&self) -> Vec<Value> {
        let orbweave = machine::output(&self.setup.app.display().to_string(), &["--version"]).unwrap_or_default();
        self.browsers
            .iter()
            .map(|b| match b {
                Browser::Chrome => {
                    json!({"id": "chrome", "version": machine::app_version(&self.options.chrome), "launch": "open -g -n -a"})
                }
                Browser::Orbweave => json!({"id": "orbweave", "version": orbweave, "launch": "direct exec"}),
                Browser::OrbweaveOpen => {
                    json!({"id": "orbweave-open", "version": orbweave, "launch": "open -g -n -a (arm64 bundle assembled by the harness)"})
                }
            })
            .collect()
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

    pub fn finish(&self, run: &report::Run) -> Result<PathBuf, String> {
        let path = run.write(&self.out).map_err(|e| format!("cannot write results: {e}"))?;
        println!("{}", report::markdown(&run.to_json()));
        println!("wrote {}", path.display());
        Ok(path)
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

fn default_app(root: &Path) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    target.join("release/orbweave")
}

fn report_dir(options: &Options) -> Result<(), String> {
    let dir = options.rest.first().ok_or("report expects a results directory")?;
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    for path in paths {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let doc: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if options.html { println!("{}", report::html_table(&doc)) } else { println!("{}", report::markdown(&doc)) }
    }
    Ok(())
}

fn run(options: Options) -> Result<(), String> {
    if options.suite == "report" {
        return report_dir(&options);
    }
    if !cfg!(target_os = "macos") {
        return Err("the harness measures macOS only for now".into());
    }
    let root = workspace_root();
    let preflight = machine::preflight(options.strict);
    if !preflight.passed {
        let failed = preflight.value["failed"].to_string();
        if options.strict {
            return Err(format!("preflight failed in strict mode: {failed}"));
        }
        eprintln!("bench: warning: preflight failed {failed}; results are development-machine numbers");
    }
    if options.suite == "preflight" {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"machine": machine::info(), "preflight": preflight.value})).unwrap_or_default()
        );
        return Ok(());
    }
    let app = options.app.clone().unwrap_or_else(|| default_app(&root));
    if !app.is_file() {
        return Err(format!("no orbweave binary at {}; build it with cargo build --release -p orbweave or pass --app", app.display()));
    }
    let work = std::env::temp_dir().join(format!("orbweave-bench-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let work = std::fs::canonicalize(&work).map_err(|e| e.to_string())?;
    let chrome = options.chrome.join("Contents/Info.plist").is_file().then(|| options.chrome.clone());
    let mut browsers = options.browsers.clone().unwrap_or_else(|| vec![Browser::Orbweave, Browser::OrbweaveOpen, Browser::Chrome]);
    if chrome.is_none() {
        browsers.retain(|b| *b != Browser::Chrome);
    }
    let bundle = if browsers.contains(&Browser::OrbweaveOpen) || options.suite == "size" || options.suite == "all" {
        Some(browsers::assemble_bundle(&app, &root, &work)?)
    } else {
        None
    };
    let server = Server::start(root.join("bench/corpus")).map_err(|e| format!("cannot start the corpus server: {e}"))?;
    let seed = options.seed.unwrap_or_else(|| orbweave_sys::now_ms() as u64);
    let out = options.out.clone().unwrap_or_else(|| root.join("bench/results"));
    let ctx = Ctx {
        root,
        out,
        setup: Setup { app, bundle, chrome, work: work.clone() },
        server,
        browsers,
        machine: machine::info(),
        preflight: preflight.value,
        seed,
        options,
    };
    let suites: Vec<&str> = match ctx.options.suite.as_str() {
        "all" => vec!["size", "startup", "idle", "memory", "sleep", "agent"],
        other => vec![other],
    };
    let mut result = Ok(());
    for suite in suites {
        let outcome = match suite {
            "size" => suites::size::run(&ctx),
            "startup" => suites::startup::run(&ctx),
            "idle" => suites::idle::run(&ctx),
            "memory" => suites::memory::run(&ctx),
            "sleep" => suites::sleep::run(&ctx),
            "agent" => suites::agent::run(&ctx),
            other => Err(format!("unknown suite {other}\n{USAGE}")),
        };
        if let Err(error) = outcome {
            result = Err(error);
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    let _ = std::fs::remove_dir_all(&work);
    result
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
    fn options_are_parsed() {
        let options = parse(&words("memory --runs 3 --tabs 1,10,30 --browsers orbweave,chrome --strict --duration 5")).unwrap();
        assert_eq!(options.suite, "memory");
        assert_eq!(options.runs, Some(3));
        assert_eq!(options.tabs, Some(vec![1, 10, 30]));
        assert_eq!(options.browsers, Some(vec![Browser::Orbweave, Browser::Chrome]));
        assert!(options.strict);
        assert_eq!(options.duration_s, 5);
        assert!(parse(&words("memory --runs many")).is_err());
        assert!(parse(&words("memory --browsers safari")).is_err());
        assert!(parse(&words("--runs 3")).is_err());
        assert!(parse(&words("idle --bogus")).is_err());
        let report = parse(&words("report bench/results/x --html")).unwrap();
        assert_eq!(report.rest, vec!["bench/results/x".to_string()]);
        assert!(report.html);
    }

    #[test]
    fn the_corpus_is_small_and_local() {
        let dir = workspace_root().join("bench/corpus");
        let digest = corpus_digest(&dir);
        assert!(digest["bytes"].as_u64().unwrap() < 2_000_000);
        for page in CORPUS {
            let text = std::fs::read_to_string(dir.join(page)).unwrap();
            assert!(text.contains("/beacon.js"), "{page}");
            assert!(!text.contains("http://") && !text.contains("https://"), "{page} links outside the corpus");
        }
    }
}
