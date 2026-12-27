use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use orbweave_core::filters::{self, Converter, PageRules};
use orbweave_core::settings::Settings;
use orbweave_core::settings_browse::{self, COOKIE_NOTICES, FilterList, WebRtc};
use orbweave_platform::{App, Autoplay, DangerousSites, Protections, UserScript, World};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{js_literal, text};
use super::{spec, tab_param};
use crate::browser::Browser;
use crate::command::{Command, Ctx};
use crate::commands::browse::zoom::site_key;
use crate::error::{CommandError, ErrorCode};

pub const DOWNLOADS_ENV: &str = "ORBWEAVE_FILTER_DOWNLOADS";
const NOT_DOWNLOADED: &str = "not downloaded yet";
const FOLDER: &str = "filters";
const MAX_LIST_BYTES: u64 = 16 * 1024 * 1024;
const DANGEROUS_HOURS: u32 = 11;
const DANGEROUS_LISTS: [(&str, &str); 2] = [
    ("urlhaus-malware", "https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-agh.txt"),
    ("phishing", "https://malware-filter.gitlab.io/malware-filter/phishing-filter.txt"),
];
const TEST_LISTS_ENV: &str = "ORBWEAVE_TEST_DANGEROUS_LISTS";
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const HOUR_MS: i64 = 3_600_000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ListStat {
    pub name: String,
    pub rules: usize,
    pub converted: usize,
    pub skipped: usize,
    pub updated_ms: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct Shields {
    pub ids: Vec<String>,
    pub cosmetic_ids: Vec<String>,
    pub notice_ids: Vec<String>,
    pub pages: ListPages,
    pub notice_pages: ListPages,
    pub loads: u64,
    pub stats: Vec<ListStat>,
    pub updating: bool,
    pub sites: HashMap<String, Option<String>>,
    pub dangerous: Dangerous,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ListPages {
    hiding: Option<String>,
    scriptlets: Option<String>,
    neutral: Option<String>,
    parameters: Option<String>,
    policies: Option<String>,
}

#[derive(Debug, Default)]
pub struct Dangerous {
    loads: u64,
    updating: bool,
    installed: bool,
    stats: Vec<ListStat>,
}

pub fn commands() -> Vec<Command> {
    vec![shields_status(), shields_site(), shields_update()]
}

fn folder(browser: &Browser) -> PathBuf {
    browser.persist.dir().join(FOLDER)
}

fn list_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.txt"))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub fn site_enabled(browser: &Browser, site: Option<&str>) -> bool {
    let privacy = &browser.settings.privacy;
    (privacy.block_trackers || privacy.block_cookie_notices) && site.is_none_or(|site| !privacy.shields_off.iter().any(|off| off == site))
}

fn applied_ids(privacy: &settings_browse::Privacy, shields: &Shields) -> Vec<String> {
    let mut ids = Vec::new();
    if privacy.block_trackers {
        ids.extend(shields.ids.iter().cloned());
        if privacy.cosmetic_filtering {
            ids.extend(shields.cosmetic_ids.iter().cloned());
        }
    }
    if privacy.block_cookie_notices {
        ids.extend(shields.notice_ids.iter().cloned());
    }
    ids
}

pub fn tab_lists(browser: &Browser, tab: &str) -> Vec<(String, String)> {
    let site = site_key(&browser.tab_url(tab));
    if !site_enabled(browser, site.as_deref()) {
        return Vec::new();
    }
    applied_ids(&browser.settings.privacy, &browser.env.shields).into_iter().map(|id| (id, String::new())).collect()
}

pub fn ready(browser: &Browser) -> bool {
    let shields = &browser.env.shields;
    let listed = [&shields.ids, &shields.cosmetic_ids, &shields.notice_ids].iter().any(|ids| !ids.is_empty());
    listed || shields.pages != ListPages::default() || shields.notice_pages != ListPages::default()
}

#[derive(Default)]
struct Prepared {
    network: Vec<(String, String)>,
    cosmetic: Vec<(String, String)>,
    notices: Vec<(String, String)>,
    pages: ListPages,
    notice_pages: ListPages,
    stats: Vec<ListStat>,
}

fn listed(rules: &[Value], off: &[Value]) -> Option<String> {
    if rules.is_empty() {
        return None;
    }
    let mut sites: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut everywhere = Vec::new();
    let mut kept = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        match rule["in"].as_array() {
            Some(names) => names.iter().filter_map(Value::as_str).for_each(|name| sites.entry(name).or_default().push(index)),
            None => everywhere.push(index),
        }
        let mut rule = rule.clone();
        if let Some(fields) = rule.as_object_mut() {
            fields.remove("in");
        }
        kept.push(rule.to_string());
    }
    let sites: BTreeMap<&str, Vec<usize>> = sites.into_iter().collect();
    let index = json!({ "sites": sites, "everywhere": everywhere, "off": off });
    let [index, lines] = [index.to_string(), kept.join("\n")].map(|text| js_literal(&json!(text)));
    Some(format!("{}({index}, {lines})", LIST_SITES.trim_end()))
}

impl ListPages {
    fn new(rules: &PageRules) -> Self {
        let run = |script: &str, rules: &[Value], off: &[Value]| Some(format!("{}({});\n", script.trim_end(), listed(rules, off)?));
        Self {
            hiding: run(LIST_HIDING, &rules.hiding, &rules.hiding_off),
            scriptlets: run(LIST_SCRIPTLETS, &rules.scripts, &rules.scripts_off),
            neutral: run(LIST_NEUTRAL, &rules.neutral, &rules.scripts_off),
            policies: listed(&rules.policies, &rules.scripts_off).map(|policies| {
                let exceptions = listed(&rules.policies_off, &[]).unwrap_or_else(|| "[]".to_owned());
                format!("{}({policies}, {exceptions});\n", LIST_POLICIES.trim_end())
            }),
            parameters: listed(&rules.parameters, &rules.scripts_off).map(|rules| {
                let config = format!("{{ names: [], prefixes: [], redirectors: [], rules: {rules} }}");
                format!("{}({config});\n", LINKS.trim_end())
            }),
        }
    }

    fn scripts(&self, privacy: &settings_browse::Privacy, hiding: bool) -> Vec<UserScript> {
        let cleans = privacy.clean_links && cfg!(any(target_os = "linux", target_os = "windows"));
        [
            (self.policies.as_ref(), World::Agent),
            (self.scriptlets.as_ref(), World::Page),
            (self.neutral.as_ref(), World::Agent),
            (self.hiding.as_ref().filter(|_| hiding), World::Agent),
            (self.parameters.as_ref().filter(|_| cleans), World::Agent),
        ]
        .into_iter()
        .filter_map(|(source, world)| Some(UserScript { source: where_shielded(source?, &privacy.shields_off), world, all_frames: true }))
        .collect()
    }
}

fn applied_pages(privacy: &settings_browse::Privacy, shields: &Shields) -> Vec<UserScript> {
    let mut scripts = Vec::new();
    if privacy.block_trackers {
        scripts.extend(shields.pages.scripts(privacy, privacy.cosmetic_filtering));
    }
    if privacy.block_cookie_notices {
        scripts.extend(shields.notice_pages.scripts(privacy, true));
    }
    scripts
}

pub fn list_scripts(browser: &Browser) -> Vec<UserScript> {
    applied_pages(&browser.settings.privacy, &browser.env.shields)
}

fn list_id(name: &str, kind: &str, index: usize, json: &str) -> String {
    let digest = orbweave_sys::sha256(json.as_bytes());
    let short: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    format!("shields-{name}-{kind}{index}-{short}")
}

fn prepare_lists(dir: &Path, lists: &[FilterList], updated: &HashMap<String, i64>) -> Prepared {
    let mut prepared = Prepared::default();
    let wanted: Vec<&FilterList> = lists.iter().filter(|list| list.enabled && valid_name(&list.name)).collect();
    let texts: Vec<Option<String>> = wanted.iter().map(|list| std::fs::read_to_string(list_path(dir, &list.name)).ok()).collect();
    let converter = Converter::new(&texts.iter().flatten().map(String::as_str).collect::<Vec<_>>());
    let (mut pages, mut notice_pages) = (PageRules::default(), PageRules::default());
    for (list, text) in wanted.into_iter().zip(&texts) {
        let mut stat = ListStat { name: list.name.clone(), updated_ms: updated.get(&list.name).copied(), ..ListStat::default() };
        match text.as_ref().map(|text| converter.convert(text)) {
            Some(converted) => {
                stat.rules = converted.report.total();
                stat.converted = converted.report.converted();
                stat.skipped = converted.report.skipped();
                let notices = list.name == COOKIE_NOTICES;
                for (kind, lists) in [("n", converted.network), ("c", converted.cosmetic)] {
                    let target = match (notices, kind) {
                        (true, _) => &mut prepared.notices,
                        (false, "n") => &mut prepared.network,
                        (false, _) => &mut prepared.cosmetic,
                    };
                    for (index, rules) in lists.iter().enumerate() {
                        let json = serde_json::to_string(rules).unwrap_or_else(|_| "[]".into());
                        target.push((list_id(&list.name, kind, index, &json), json));
                    }
                }
                if notices { notice_pages.join(converted.pages) } else { pages.join(converted.pages) }
            }
            None => stat.error = Some(NOT_DOWNLOADED.into()),
        }
        prepared.stats.push(stat);
    }
    prepared.pages = ListPages::new(&pages);
    prepared.notice_pages = ListPages::new(&notice_pages);
    prepared
}

fn modified_ms(path: &Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

fn tag_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.etag"))
}

fn saved_tag(dir: &Path, list: &FilterList) -> Option<String> {
    let saved = std::fs::read_to_string(tag_path(dir, &list.name)).ok().filter(|_| list_path(dir, &list.name).is_file())?;
    saved.split_once('\n').filter(|(url, _)| *url == list.url).map(|(_, tag)| tag.to_owned())
}

fn save_tag(dir: &Path, list: &FilterList, tag: Option<&str>) -> std::io::Result<()> {
    let path = tag_path(dir, &list.name);
    match tag {
        Some(tag) => std::fs::write(path, format!("{}\n{tag}", list.url)),
        None if path.exists() => std::fs::remove_file(path),
        None => Ok(()),
    }
}

fn download(dir: &Path, list: &FilterList, usable: fn(&str) -> bool) -> Result<(), String> {
    if !list.url.starts_with("https://") {
        return Err("filter lists must use https".into());
    }
    let mut request = orbweave_sys::https::Request::new(list.url.clone());
    request.timeout = FETCH_TIMEOUT;
    request.if_none_match = saved_tag(dir, list);
    let response = orbweave_sys::https::get(&request, MAX_LIST_BYTES).map_err(|error| format!("{error:?}"))?;
    let path = list_path(dir, &list.name);
    if response.status == 304 {
        let file = std::fs::File::options().write(true).open(&path).map_err(|error| error.to_string())?;
        return file.set_modified(SystemTime::now()).map_err(|error| error.to_string());
    }
    if response.status != 200 {
        return Err(format!("the list server answered {}", response.status));
    }
    let tag = response.header("etag").map(str::to_owned);
    let text = String::from_utf8(response.body).map_err(|_| "the list is not text".to_string())?;
    if !usable(&text) {
        return Err("the list has no rules orbweave can use".into());
    }
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let partial = path.with_extension("part");
    std::fs::write(&partial, text)
        .and_then(|()| std::fs::rename(&partial, &path))
        .and_then(|()| save_tag(dir, list, tag.as_deref()))
        .map_err(|error| error.to_string())
}

fn downloads_allowed() -> bool {
    std::env::var(DOWNLOADS_ENV).map_or(true, |value| value != "off")
}

fn is_web_page(text: &str) -> bool {
    text.trim_start_matches('\u{feff}').trim_start().starts_with('<')
}

fn has_rules(text: &str) -> bool {
    !is_web_page(text) && filters::convert(text).report.converted() > 0
}

fn has_sites(text: &str) -> bool {
    !is_web_page(text) && !DangerousSites::read(text).is_empty()
}

fn dangerous_url(url: &str) -> String {
    let elsewhere = std::env::var(TEST_LISTS_ENV).ok().filter(|_| cfg!(debug_assertions));
    elsewhere.map_or_else(|| url.to_owned(), |base| format!("{base}{}", &url[url.rfind('/').unwrap_or(0)..]))
}

fn dangerous_lists(privacy: &settings_browse::Privacy) -> Vec<FilterList> {
    if !privacy.safe_browsing || !cfg!(any(target_os = "linux", target_os = "windows")) {
        return Vec::new();
    }
    DANGEROUS_LISTS.map(|(name, url)| FilterList { name: name.into(), url: dangerous_url(url), enabled: true }).into()
}

fn stale(dir: &Path, lists: &[FilterList], hours: u32) -> bool {
    let now = orbweave_core::now_ms();
    lists
        .iter()
        .filter(|list| list.enabled)
        .any(|list| modified_ms(&list_path(dir, &list.name)).is_none_or(|at| now - at > i64::from(hours.max(1)) * HOUR_MS))
}

const GLOBAL_PRIVACY_CONTROL: &str = "(() => { try { Object.defineProperty(Navigator.prototype, \"globalPrivacyControl\", { get() { return true; }, configurable: true, enumerable: true }); } catch (_) {} })();";

const FARBLE: &str = include_str!("js/farble.js");
const FRAMED_WORKERS: &str = include_str!("js/framed_workers.js");
const LINKS: &str = include_str!("js/links.js");
const LIST_HIDING: &str = include_str!("js/list_hiding.js");
const LIST_NEUTRAL: &str = include_str!("js/list_neutral.js");
const LIST_POLICIES: &str = include_str!("js/list_policies.js");
const LIST_SCRIPTLETS: &str = include_str!("js/list_scriptlets.js");
const LIST_SITES: &str = include_str!("js/list_sites.js");
const REFERRER: &str = include_str!("js/referrer.js");
const SPELLING: &str = include_str!("js/spelling.js");
const SHIELDED: &str = include_str!("js/shielded.js");
const WEBRTC: &str = include_str!("js/webrtc.js");
const AUTOPLAY: &str = include_str!("js/autoplay.js");

fn space_key(space: &str) -> [u32; 2] {
    static SESSION: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let session = SESSION.get_or_init(orbweave_sys::random_u64);
    let digest = orbweave_sys::sha256(format!("{session:016x} {space}").as_bytes());
    let word = |index: usize| u32::from_le_bytes(std::array::from_fn(|byte| digest[index * 4 + byte]));
    [word(0), word(1)]
}

fn where_shielded(script: &str, unshielded: &[String]) -> String {
    if unshielded.is_empty() {
        return script.to_owned();
    }
    format!("if ({}({})) {script}", SHIELDED.trim_end(), js_literal(&json!({ "off": unshielded })))
}

fn guard_scripts(os: &str, privacy: &settings_browse::Privacy) -> Vec<String> {
    let mut scripts = Vec::new();
    if os != "linux" && privacy.webrtc == WebRtc::ProxiedOnly {
        scripts.push(super::js::installer(WEBRTC, &json!({ "iceTransportPolicy": "relay" })));
    }
    if os == "windows" && privacy.autoplay == settings_browse::Autoplay::Block {
        scripts.push(super::js::installer(AUTOPLAY, &json!({})));
    }
    scripts.iter().map(|script| where_shielded(script, &privacy.shields_off)).collect()
}

pub fn page_scripts(settings: &Settings, space: &str) -> Vec<UserScript> {
    let guards = guard_scripts(std::env::consts::OS, &settings.privacy);
    let unshielded = &settings.privacy.shields_off;
    let mut scripts: Vec<UserScript> =
        guards.into_iter().map(|source| UserScript { source, world: World::Page, all_frames: true }).collect();
    if settings.privacy.fingerprint_protection {
        let config = json!({ "key": space_key(space), "signal": settings.privacy.global_privacy_control });
        let source = where_shielded(&super::js::installer(FARBLE, &config), unshielded);
        scripts.push(UserScript { source, world: World::Page, all_frames: true });
    }
    if cfg!(target_os = "linux") && settings.privacy.block_third_party_cookies {
        let source = where_shielded(&super::js::installer(FRAMED_WORKERS, &json!({})), unshielded);
        scripts.push(UserScript { source, world: World::Page, all_frames: true });
    }
    if settings.privacy.global_privacy_control {
        scripts.push(UserScript { source: GLOBAL_PRIVACY_CONTROL.into(), world: World::Page, all_frames: true });
    }
    if cfg!(any(target_os = "linux", target_os = "windows")) && settings.privacy.clean_links {
        let config = json!({
            "names": orbweave_platform::TRACKING_PARAMETERS,
            "prefixes": orbweave_platform::TRACKING_PREFIXES,
            "redirectors": orbweave_platform::TRACKING_REDIRECTORS,
        });
        let source = where_shielded(&super::js::installer(LINKS, &config), unshielded);
        scripts.push(UserScript { source, world: World::Agent, all_frames: true });
    }
    if cfg!(target_os = "windows") && settings.privacy.trim_referrer {
        let config = json!({ "lax": orbweave_platform::LAX_POLICIES, "policy": orbweave_platform::TRIMMED_POLICY });
        scripts.push(UserScript { source: super::js::installer(REFERRER, &config), world: World::Agent, all_frames: true });
    }
    if cfg!(target_os = "windows") && !settings.general.spell_check {
        scripts.push(UserScript { source: super::js::installer(SPELLING, &json!({})), world: World::Agent, all_frames: true });
    }
    scripts
}

fn wanted_protections(settings: &Settings) -> Protections {
    let privacy = &settings.privacy;
    Protections {
        block_third_party_cookies: privacy.block_third_party_cookies,
        safe_browsing: privacy.safe_browsing,
        trim_referrer: privacy.trim_referrer,
        separate_caches: privacy.separate_caches,
        https_upgrade: privacy.https_upgrade,
        global_privacy_control: privacy.global_privacy_control,
        fingerprint_protection: privacy.fingerprint_protection,
        spell_check: settings.general.spell_check,
        webrtc_proxied_only: privacy.webrtc == WebRtc::ProxiedOnly,
        autoplay: match privacy.autoplay {
            settings_browse::Autoplay::Allow => Autoplay::Allow,
            settings_browse::Autoplay::BlockAudible => Autoplay::BlockAudible,
            settings_browse::Autoplay::Block => Autoplay::Block,
        },
    }
}

pub fn before_engine_starts(settings: &Settings) {
    orbweave_platform::set_protections(wanted_protections(settings));
}

pub fn apply_privacy(browser: &mut Browser, app: &mut App) {
    orbweave_platform::set_link_cleaning(browser.settings.privacy.clean_links);
    orbweave_platform::set_unshielded_sites(&browser.settings.privacy.shields_off);
    let protections = wanted_protections(&browser.settings);
    let before = orbweave_platform::protections();
    if protections == before {
        return;
    }
    orbweave_platform::set_protections(protections);
    if protections.safe_browsing != before.safe_browsing {
        load_dangerous(browser, app);
    }
    for tab in browser.tabs.live_ids() {
        if let Some(webview) = browser.tabs.webview(&tab) {
            app.env_protect(webview);
        }
    }
}

fn protection_state(os: &str, setting: &str, enabled: bool) -> &'static str {
    match (os, setting) {
        ("macos", "privacy.block_third_party_cookies") => "fixed_on",
        ("linux", "privacy.webrtc") => "fixed_on",
        ("macos" | "linux" | "windows", _) if enabled => "on",
        ("macos" | "linux" | "windows", _) => "off",
        _ => "unsupported",
    }
}

fn protection_values(settings: &Settings) -> Vec<Value> {
    [
        ("privacy.block_third_party_cookies", settings.privacy.block_third_party_cookies),
        ("privacy.safe_browsing", settings.privacy.safe_browsing),
        ("privacy.trim_referrer", settings.privacy.trim_referrer),
        ("privacy.https_upgrade", settings.privacy.https_upgrade),
        ("general.spell_check", settings.general.spell_check),
        ("privacy.webrtc", settings.privacy.webrtc == WebRtc::ProxiedOnly),
        ("privacy.autoplay", settings.privacy.autoplay != settings_browse::Autoplay::Allow),
    ]
    .into_iter()
    .map(|(setting, enabled)| json!({ "setting": setting, "state": protection_state(std::env::consts::OS, setting, enabled) }))
    .collect()
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    apply_privacy(browser, app);
    let lists = browser.settings.privacy.active_lists();
    if lists.is_empty() {
        return;
    }
    let dir = folder(browser);
    let refresh = downloads_allowed() && stale(&dir, &lists, browser.settings.privacy.filter_update_hours);
    load(browser, app, refresh);
}

pub fn load_dangerous(browser: &mut Browser, _app: &mut App) {
    let lists = dangerous_lists(&browser.settings.privacy);
    let state = &mut browser.env.shields.dangerous;
    state.loads += 1;
    if lists.is_empty() {
        state.installed = false;
        state.stats.clear();
        orbweave_platform::set_dangerous_sites(None);
        return;
    }
    let (load, dir, proxy) = (state.loads, folder(browser), browser.proxy());
    std::thread::spawn(move || {
        let read = |list: &FilterList| {
            let path = list_path(&dir, &list.name);
            let sites = std::fs::read_to_string(&path).map(|text| DangerousSites::read(&text));
            let error = sites.is_err().then(|| NOT_DOWNLOADED.to_owned());
            let sites = sites.unwrap_or_default();
            let (name, rules) = (list.name.clone(), sites.len());
            (ListStat { name, rules, converted: rules, skipped: 0, updated_ms: modified_ms(&path), error }, sites)
        };
        let (stats, sites): (Vec<ListStat>, Vec<DangerousSites>) = lists.iter().map(read).unzip();
        let sites = DangerousSites::joined(&sites);
        proxy.send(Box::new(move |app| {
            crate::browser::with(app, move |browser, app| install_dangerous(browser, app, load, stats, sites));
        }));
    });
}

fn install_dangerous(browser: &mut Browser, app: &mut App, load: u64, mut stats: Vec<ListStat>, sites: DangerousSites) {
    let state = &mut browser.env.shields.dangerous;
    if state.loads != load {
        return;
    }
    keep_errors(&mut stats, &state.stats);
    state.stats = stats;
    let first = !std::mem::replace(&mut state.installed, true);
    orbweave_platform::set_dangerous_sites(Some(sites));
    if first {
        for tab in browser.tabs.live_ids() {
            let url = browser.tab_url(&tab);
            if let Some(webview) = browser.tabs.webview(&tab).filter(|webview| orbweave_platform::opens_dangerous_site(*webview, &url)) {
                super::dangerous::blocked(browser, app, webview, &url);
            }
        }
    }
    update_dangerous(browser);
}

fn update_dangerous(browser: &mut Browser) {
    let dir = folder(browser);
    let mut lists = dangerous_lists(&browser.settings.privacy);
    lists.retain(|list| stale(&dir, std::slice::from_ref(list), DANGEROUS_HOURS));
    let state = &mut browser.env.shields.dangerous;
    if lists.is_empty() || state.updating || !downloads_allowed() {
        return;
    }
    state.updating = true;
    let proxy = browser.proxy();
    std::thread::spawn(move || {
        let results: Vec<(String, Option<String>)> =
            lists.iter().map(|list| (list.name.clone(), download(&dir, list, has_sites).err())).collect();
        proxy.send(Box::new(move |app| {
            crate::browser::with(app, move |browser, app| {
                let state = &mut browser.env.shields.dangerous;
                state.updating = false;
                note_errors(&mut state.stats, &results);
                if results.iter().any(|(_, error)| error.is_none()) {
                    load_dangerous(browser, app);
                }
            });
        }));
    });
}

pub fn check_hourly(browser: &mut Browser) {
    browser.timers.after(
        Duration::from_secs(3600),
        Box::new(|browser, app| {
            let privacy = &browser.settings.privacy;
            if stale(&folder(browser), &privacy.active_lists(), privacy.filter_update_hours) {
                update(browser, app);
            }
            update_dangerous(browser);
            check_hourly(browser);
        }),
    );
}

fn load(browser: &mut Browser, _app: &mut App, then_update: bool) {
    let dir = folder(browser);
    let lists = browser.settings.privacy.active_lists();
    browser.env.shields.loads += 1;
    let load = browser.env.shields.loads;
    let proxy = browser.proxy();
    std::thread::spawn(move || {
        let updated: HashMap<String, i64> =
            lists.iter().filter_map(|list| modified_ms(&list_path(&dir, &list.name)).map(|at| (list.name.clone(), at))).collect();
        let prepared = prepare_lists(&dir, &lists, &updated);
        proxy.send(Box::new(move |app| {
            crate::browser::with(app, move |browser, app| install(browser, app, load, prepared, then_update));
        }));
    });
}

fn keep_errors(stats: &mut [ListStat], before: &[ListStat]) {
    for stat in stats.iter_mut().filter(|stat| stat.error.is_none()) {
        let error = before.iter().find(|old| old.name == stat.name).and_then(|old| old.error.clone());
        stat.error = error.filter(|error| error != NOT_DOWNLOADED);
    }
}

fn note_errors(stats: &mut Vec<ListStat>, results: &[(String, Option<String>)]) {
    for (name, error) in results {
        if let Some(stat) = stats.iter_mut().find(|stat| &stat.name == name) {
            stat.error = error.clone();
        } else {
            stats.push(ListStat { name: name.clone(), error: error.clone(), ..ListStat::default() });
        }
    }
}

fn install(browser: &mut Browser, app: &mut App, load: u64, prepared: Prepared, then_update: bool) {
    if browser.env.shields.loads != load {
        return;
    }
    let mut stats = prepared.stats;
    keep_errors(&mut stats, &browser.env.shields.stats);
    browser.env.shields.stats = stats;
    let network_ids: Vec<String> = prepared.network.iter().map(|(id, _)| id.clone()).collect();
    let cosmetic_ids: Vec<String> = prepared.cosmetic.iter().map(|(id, _)| id.clone()).collect();
    let notice_ids: Vec<String> = prepared.notices.iter().map(|(id, _)| id.clone()).collect();
    let (pages, notice_pages) = (prepared.pages, prepared.notice_pages);
    let mut all = prepared.network;
    all.extend(prepared.cosmetic);
    all.extend(prepared.notices);
    if all.is_empty() {
        browser.env.shields.ids.clear();
        browser.env.shields.cosmetic_ids.clear();
        browser.env.shields.notice_ids.clear();
        browser.env.shields.pages = pages;
        browser.env.shields.notice_pages = notice_pages;
        refresh_all(browser, app);
        if then_update {
            update(browser, app);
        }
        return;
    }
    app.env_prepare_rules(
        all,
        Box::new(move |app, result| {
            crate::browser::with(app, move |browser, app| {
                if browser.env.shields.loads != load {
                    return;
                }
                match result {
                    Ok(()) => {
                        browser.env.shields.ids = network_ids;
                        browser.env.shields.cosmetic_ids = cosmetic_ids;
                        browser.env.shields.notice_ids = notice_ids;
                        browser.env.shields.pages = pages;
                        browser.env.shields.notice_pages = notice_pages;
                        refresh_all(browser, app);
                    }
                    Err(error) => {
                        for stat in &mut browser.env.shields.stats {
                            stat.error = Some(format!("the engine rejected the list: {error}"));
                        }
                    }
                }
                if then_update {
                    update(browser, app);
                }
            });
        }),
    );
}

pub fn refresh_all(browser: &mut Browser, app: &mut App) {
    for tab in browser.tabs.live_ids() {
        super::network::refresh_rules(browser, app, &tab, None);
        super::push_config(browser, app, &tab);
    }
}

pub fn update(browser: &mut Browser, _app: &mut App) {
    if browser.env.shields.updating || !downloads_allowed() {
        return;
    }
    browser.env.shields.updating = true;
    let dir = folder(browser);
    let lists: Vec<FilterList> = browser.settings.privacy.active_lists().into_iter().filter(|list| valid_name(&list.name)).collect();
    let proxy = browser.proxy();
    std::thread::spawn(move || {
        let results: Vec<(String, Option<String>)> =
            lists.iter().map(|list| (list.name.clone(), download(&dir, list, has_rules).err())).collect();
        proxy.send(Box::new(move |app| {
            crate::browser::with(app, move |browser, app| {
                browser.env.shields.updating = false;
                note_errors(&mut browser.env.shields.stats, &results);
                browser.events.emit(
                    "shields_updated",
                    json!({ "lists": results.iter().map(|(name, error)| json!({ "name": name, "error": error })).collect::<Vec<_>>() }),
                );
                let missed = newly_listed(&browser.settings.privacy.active_lists(), &results);
                if missed || results.iter().any(|(_, error)| error.is_none()) {
                    load(browser, app, missed);
                }
            });
        }));
    });
}

fn newly_listed(lists: &[FilterList], results: &[(String, Option<String>)]) -> bool {
    lists.iter().any(|list| valid_name(&list.name) && !results.iter().any(|(name, _)| *name == list.name))
}

pub fn on_navigation(browser: &mut Browser, app: &mut App, tab: &str, url: &str) {
    let site = site_key(url);
    let previous = browser.env.shields.sites.insert(tab.to_owned(), site.clone());
    let Some(previous) = previous else {
        return;
    };
    if previous == site {
        return;
    }
    let off = &browser.settings.privacy.shields_off;
    let touched = |site: &Option<String>| site.as_ref().is_some_and(|site| off.contains(site));
    if touched(&previous) || touched(&site) {
        super::network::refresh_rules(browser, app, tab, None);
    }
}

fn stat_json(stat: &ListStat, list: Option<&FilterList>) -> Value {
    json!({
        "name": stat.name,
        "url": list.map(|list| list.url.clone()),
        "rules": stat.rules,
        "converted": stat.converted,
        "skipped": stat.skipped,
        "updated": stat.updated_ms,
        "error": stat.error,
    })
}

pub fn status_value(browser: &Browser, site: Option<String>) -> Value {
    let mut active = browser.settings.privacy.active_lists();
    active.extend(dangerous_lists(&browser.settings.privacy));
    let forget = &browser.settings.privacy.forget_on_close;
    let shields = &browser.env.shields;
    let stats = shields.stats.iter().chain(&shields.dangerous.stats);
    let lists: Vec<Value> = stats.map(|stat| stat_json(stat, active.iter().find(|list| list.name == stat.name))).collect();
    json!({
        "enabled": browser.settings.privacy.block_trackers,
        "ready": ready(browser),
        "supported": cfg!(any(target_os = "macos", target_os = "linux", target_os = "windows")),
        "updating": shields.updating || shields.dangerous.updating,
        "cosmetic": browser.settings.privacy.cosmetic_filtering,
        "cookieNotices": browser.settings.privacy.block_cookie_notices,
        "lists": lists,
        "forgetOnClose": site.as_ref().is_some_and(|site| forget.contains(site)),
        "sitesForgotten": forget,
        "site": site,
        "siteEnabled": site_enabled(browser, site.as_deref()),
        "sitesOff": browser.settings.privacy.shields_off,
        "protections": protection_values(&browser.settings),
    })
}

pub fn site_arg(ctx: &Ctx<'_>, args: &Value) -> Result<Option<String>, CommandError> {
    if let Some(site) = text(args, "site") {
        return Ok(Some(site_key(&format!("https://{site}/")).unwrap_or_else(|| site.to_ascii_lowercase())));
    }
    let tab = match text(args, "tab") {
        Some(tab) => Some(tab.to_owned()),
        None => super::util::caller_tab(ctx.browser, ctx.caller),
    };
    Ok(tab.and_then(|tab| site_key(&ctx.browser.tab_url(&tab))))
}

pub fn status_shape() -> Shape {
    Shape::object(vec![
        Field::required("enabled", "Tracker and ad blocking is on", Shape::Bool),
        Field::required("ready", "Filter lists are compiled and applied to tabs", Shape::Bool),
        Field::required("supported", "This platform can apply filter lists", Shape::Bool),
        Field::required("updating", "Lists are being downloaded", Shape::Bool),
        Field::required("cosmetic", "Element hiding rules are applied", Shape::Bool),
        Field::required("cookieNotices", "Cookie notices are blocked", Shape::Bool),
        Field::required(
            "lists",
            "Filter lists with their rule counts",
            Shape::array(Shape::object(vec![
                Field::required("name", "List name", Shape::string()),
                Field::optional("url", "Where the list is downloaded from", Shape::string()),
                Field::required("rules", "Rules in the list", Shape::integer()),
                Field::required("converted", "Rules the engine applies", Shape::integer()),
                Field::required("skipped", "Rules the engine cannot express", Shape::integer()),
                Field::optional("updated", "When the list was downloaded, in Unix milliseconds", Shape::integer()),
                Field::optional("error", "Why the list is not applied", Shape::string()),
            ])),
        ),
        Field::optional("site", "Site of the tab or the site asked about", Shape::string()),
        Field::required("siteEnabled", "Shields are up on that site", Shape::Bool),
        Field::required("sitesOff", "Sites with Shields down", Shape::array(Shape::string())),
        Field::required("forgetOnClose", "That site's cookies and storage are removed when its last tab closes", Shape::Bool),
        Field::required("sitesForgotten", "Sites forgotten when their last tab closes", Shape::array(Shape::string())),
        Field::required(
            "protections",
            "Engine protections and what this platform does with their settings",
            Shape::array(Shape::object(vec![
                Field::required("setting", "Setting that controls it", Shape::string()),
                Field::required(
                    "state",
                    "on or off as set, fixed_on when the engine cannot turn it off, unsupported when it has none",
                    Shape::one_of(&["on", "off", "fixed_on", "unsupported"]),
                ),
            ])),
        ),
    ])
}

fn shields_status() -> Command {
    let spec = spec(
        "shields.status",
        "Shields status",
        "Show tracker and ad blocking: filter lists, rule counts and whether Shields are up on a site",
        "Use to explain why a page element or request is blocked, or to check that blocking works",
        "network",
        &["shields", "status"],
        &[],
        vec![tab_param(), Field::optional("site", "Site such as example.com instead of a tab", Shape::string())],
        status_shape(),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Shields for the current tab", args: "{}", cli: "shields status" },
            Example { summary: "Shields for a site", args: r#"{"site":"example.com"}"#, cli: "shields status --site example.com" },
        ],
    );
    Command::new(spec, |ctx, args, responder| match site_arg(ctx, &args) {
        Ok(site) => responder.ok(status_value(ctx.browser, site)),
        Err(error) => responder.fail(error),
    })
    .with_text(status_text)
}

pub fn status_text(value: &Value) -> String {
    let mut lines = vec![format!(
        "shields {} ({})",
        if value["enabled"] == json!(true) { "on" } else { "off" },
        if value["ready"] == json!(true) { "lists applied" } else { "lists not applied yet" }
    )];
    if let Some(site) = value["site"].as_str() {
        lines.push(format!("{site}: {}", if value["siteEnabled"] == json!(true) { "shields up" } else { "shields down" }));
        if value["forgetOnClose"] == json!(true) {
            lines.push(format!("{site}: forgotten when its last tab closes"));
        }
    }
    for list in value["lists"].as_array().into_iter().flatten() {
        let mut line = format!("{} {} of {} rules", list["name"].as_str().unwrap_or_default(), list["converted"], list["rules"]);
        if let Some(error) = list["error"].as_str() {
            line.push_str(&format!(" ({error})"));
        }
        lines.push(line);
    }
    for protection in value["protections"].as_array().into_iter().flatten() {
        let field = |name: &str| protection[name].as_str().unwrap_or_default().replace("fixed_on", "always on");
        lines.push(format!("{}: {}", field("setting"), field("state")));
    }
    lines.join("\n")
}

fn shields_site() -> Command {
    let spec = spec(
        "shields.site",
        "Shields for a site",
        "Turn tracker and ad blocking off or back on for one site",
        "Use when a site breaks with blocking on and the user wants it allowed, or to restore Shields",
        "network",
        &["shields", "site"],
        &["site"],
        vec![
            Field::optional("site", "Site such as example.com; defaults to the current tab's site", Shape::string()),
            tab_param(),
            Field::required("state", "down allows trackers and ads on the site, up blocks them again", Shape::one_of(&["up", "down"])),
        ],
        status_shape(),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example {
                summary: "Allow ads on a site",
                args: r#"{"site":"example.com","state":"down"}"#,
                cli: "shields site example.com --state down",
            },
            Example {
                summary: "Block them again",
                args: r#"{"site":"example.com","state":"up"}"#,
                cli: "shields site example.com --state up",
            },
        ],
    );
    Command::new(spec, |ctx, args, responder| {
        let site = match site_arg(ctx, &args) {
            Ok(Some(site)) => site,
            Ok(None) => return responder.fail(CommandError::new(ErrorCode::NotFound, "name a site or a tab with a web page")),
            Err(error) => return responder.fail(error),
        };
        let enabled = text(&args, "state") != Some("down");
        let mut settings = ctx.browser.settings.clone();
        settings.privacy.shields_off.retain(|off| off != &site);
        if !enabled {
            settings.privacy.shields_off.push(site.clone());
            settings.privacy.shields_off.sort();
        }
        ctx.browser.settings = settings;
        ctx.browser.changed();
        ctx.browser.events.emit("settings.changed", json!({ "key": "privacy.shields_off" }));
        apply_privacy(ctx.browser, ctx.app);
        refresh_all(ctx.browser, ctx.app);
        responder.ok(status_value(ctx.browser, Some(site)));
    })
    .with_text(status_text)
}

fn shields_update() -> Command {
    let spec = spec(
        "shields.update",
        "Update filter lists",
        "Download the filter lists again and apply the new rules",
        "Use when blocking misses something new, or after adding a filter list in settings",
        "network",
        &["shields", "update"],
        &[],
        Vec::new(),
        Shape::object(vec![Field::required("updating", "A download is running", Shape::Bool)]),
        Permission::Manage,
        Effects::WRITE,
        &[Example { summary: "Refresh the lists", args: "{}", cli: "shields update" }],
    );
    Command::new(spec, |ctx, _args, responder| {
        update(ctx.browser, ctx.app);
        responder.ok(json!({ "updating": ctx.browser.env.shields.updating }));
    })
    .with_text(|value| if value["updating"] == json!(true) { "updating filter lists".into() } else { "filter lists are up to date".into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_names_are_safe_file_names() {
        assert!(valid_name("easylist"));
        assert!(valid_name("my-list_2"));
        assert!(!valid_name("../etc"));
        assert!(!valid_name(""));
    }

    #[test]
    fn a_web_page_never_replaces_a_list() {
        let page = "\n<!DOCTYPE html>\n<html>\n<head><title>Back soon</title></head>\n<p>maintenance.example.com</p>\n</html>\n";
        assert!(!has_rules(page));
        assert!(!has_sites(page));
        assert!(has_rules("[Adblock Plus 2.0]\n! Title: list\n||ads.example.com^\n"));
        assert!(has_rules("||ads.example.com^\n"));
        assert!(has_sites("||bad.example.com^\n"));
    }

    #[test]
    fn a_saved_tag_belongs_to_one_address_and_a_saved_list() {
        let dir = std::env::temp_dir().join(format!("orbweave-tags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let list = FilterList { name: "sites".into(), url: "https://lists.test/sites.txt".into(), enabled: true };
        save_tag(&dir, &list, Some("W/\"1\"")).expect("saved");
        assert_eq!(saved_tag(&dir, &list), None, "there is no list to keep");
        std::fs::write(list_path(&dir, "sites"), "bad.test\n").expect("a list");
        assert_eq!(saved_tag(&dir, &list).as_deref(), Some("W/\"1\""));
        assert_eq!(saved_tag(&dir, &FilterList { url: "https://other.test/sites.txt".into(), ..list.clone() }), None);
        save_tag(&dir, &list, None).expect("forgotten");
        assert_eq!(saved_tag(&dir, &list), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protections_report_what_the_platform_does_with_them() {
        let cookies = "privacy.block_third_party_cookies";
        assert_eq!(protection_state("macos", cookies, false), "fixed_on");
        assert_eq!(protection_state("linux", cookies, false), "off");
        assert_eq!(protection_state("macos", "privacy.safe_browsing", true), "on");
        assert_eq!(protection_state("linux", "privacy.safe_browsing", true), "on");
        assert_eq!(protection_state("linux", "general.spell_check", true), "on");
        assert_eq!(protection_state("windows", "privacy.trim_referrer", true), "on");
        assert_eq!(protection_state("windows", cookies, false), "off");
        assert_eq!(protection_state("windows", "privacy.safe_browsing", false), "off");
        assert_eq!(protection_state("windows", "general.spell_check", false), "off");
        assert_eq!(protection_state("linux", "privacy.webrtc", false), "fixed_on");
        assert_eq!(protection_state("macos", "privacy.webrtc", true), "on");
        assert_eq!(protection_state("windows", "privacy.webrtc", false), "off");
        assert_eq!(protection_state("linux", "privacy.autoplay", true), "on");
        for os in ["macos", "linux", "windows"] {
            assert_eq!(protection_state(os, "privacy.https_upgrade", true), "on");
            assert_eq!(protection_state(os, "privacy.https_upgrade", false), "off");
        }
    }

    #[test]
    fn cookie_notice_rules_follow_their_own_switch() {
        let ids = |name: &str| vec![name.to_owned()];
        let shields = Shields { ids: ids("n"), cosmetic_ids: ids("c"), notice_ids: ids("k"), ..Shields::default() };
        let mut privacy = settings_browse::Privacy::default();
        assert_eq!(applied_ids(&privacy, &shields), ["n", "c"]);
        privacy.block_cookie_notices = true;
        privacy.cosmetic_filtering = false;
        assert_eq!(applied_ids(&privacy, &shields), ["n", "k"]);
        privacy.block_trackers = false;
        assert_eq!(applied_ids(&privacy, &shields), ["k"]);
        privacy.block_cookie_notices = false;
        assert!(applied_ids(&privacy, &shields).is_empty());
    }

    #[test]
    fn page_scripts_of_lists_follow_their_switches() {
        let pages = |text: &str| ListPages::new(&filters::convert(text).pages);
        assert_eq!(pages("||ads.test^\n##.ad\n"), ListPages::default(), "plain rules need no script");
        let shields = Shields {
            pages: pages("a.test##p:has-text(x)\na.test##+js(aopr, y)\n/z.js$script,redirect=noop.js\n"),
            notice_pages: pages("b.test##p:has-text(\u{2028}x)\n"),
            ..Shields::default()
        };
        let mut privacy = settings_browse::Privacy::default();
        let worlds =
            |privacy: &settings_browse::Privacy| applied_pages(privacy, &shields).iter().map(|script| script.world).collect::<Vec<_>>();
        assert_eq!(worlds(&privacy), [World::Page, World::Agent, World::Agent]);
        privacy.cosmetic_filtering = false;
        privacy.block_cookie_notices = true;
        assert_eq!(worlds(&privacy), [World::Page, World::Agent, World::Agent]);
        privacy.block_trackers = false;
        let scripts = applied_pages(&privacy, &shields);
        assert_eq!(scripts.len(), 1);
        assert!(scripts[0].source.contains("b.test") && !scripts[0].source.contains('\u{2028}'));
        privacy.shields_off = vec!["example.com".into()];
        assert!(applied_pages(&privacy, &shields)[0].source.starts_with("if ((function"));
        for source in [LIST_HIDING, LIST_NEUTRAL, LIST_POLICIES, LIST_SCRIPTLETS, LIST_SITES] {
            assert!(!source.lines().any(|line| line.trim_start().starts_with("//")) && !source.contains('\u{2014}'));
        }
    }

    #[test]
    fn every_space_has_its_own_stable_fingerprint_keys() {
        assert_eq!(space_key("s_a"), space_key("s_a"));
        assert_ne!(space_key("s_a"), space_key("s_b"));
        let settings = Settings::default();
        let farbled = |space: &str| page_scripts(&settings, space).into_iter().find(|script| script.source.contains("getImageData"));
        assert!(farbled("s_a").is_some_and(|script| script.world == World::Page && script.all_frames));
        assert_ne!(farbled("s_a").map(|script| script.source), farbled("s_b").map(|script| script.source));
        for source in [FARBLE, FRAMED_WORKERS] {
            assert!(!source.lines().any(|line| line.trim_start().starts_with("//")) && !source.contains('\u{2014}'));
        }
    }

    #[test]
    fn a_list_added_during_a_download_is_downloaded_next() {
        let lists = settings_browse::Privacy { block_cookie_notices: true, ..Default::default() }.active_lists();
        let result = |name: &str| (name.to_owned(), None);
        assert!(newly_listed(&lists, &[result("easylist"), result("easyprivacy")]));
        assert!(!newly_listed(&lists, &[result("easylist"), result("easyprivacy"), result(COOKIE_NOTICES)]));
    }

    #[test]
    fn guard_scripts_run_only_where_the_engine_has_no_setting() {
        let mut privacy = settings_browse::Privacy::default();
        for os in ["macos", "windows", "linux"] {
            assert!(guard_scripts(os, &privacy).is_empty(), "{os} adds no script by default");
        }
        privacy.webrtc = WebRtc::ProxiedOnly;
        privacy.autoplay = settings_browse::Autoplay::Block;
        assert_eq!(["macos", "windows", "linux"].map(|os| guard_scripts(os, &privacy).len()), [1, 2, 0]);
        assert!(guard_scripts("macos", &privacy)[0].starts_with("(function"));
        privacy.shields_off = vec!["example.com".into()];
        let guarded = guard_scripts("macos", &privacy).remove(0);
        assert!(guarded.starts_with("if ((function") && guarded.contains(r#"({"off":["example.com"]})) (function"#), "{guarded}");
    }

    #[test]
    fn lists_are_prepared_from_downloaded_files_with_stable_ids() {
        let dir = std::env::temp_dir().join(format!("ow-shields-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(list_path(&dir, "easylist"), "||ads.test^\n##.ad\n||ads.test^$permissions=camera=()\n").expect("write");
        let lists = vec![
            FilterList { name: "easylist".into(), url: "https://a.test/l.txt".into(), enabled: true },
            FilterList { name: "missing".into(), url: "https://a.test/m.txt".into(), enabled: true },
            FilterList { name: "off".into(), url: "https://a.test/o.txt".into(), enabled: false },
        ];
        let first = prepare_lists(&dir, &lists, &HashMap::new());
        let again = prepare_lists(&dir, &lists, &HashMap::new());
        assert_eq!(first.network.len(), 1);
        assert_eq!(first.cosmetic.len(), 1);
        assert_eq!(first.network[0].0, again.network[0].0);
        assert!(first.network[0].0.starts_with("shields-easylist-n0-"));
        assert_eq!(first.stats.len(), 2);
        assert_eq!((first.stats[0].rules, first.stats[0].converted, first.stats[0].skipped), (3, 2, 1));
        assert_eq!(first.stats[1].error.as_deref(), Some("not downloaded yet"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lists_older_than_the_update_interval_are_stale() {
        let dir = std::env::temp_dir().join(format!("ow-shields-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).expect("dir");
        let lists = vec![FilterList { name: "easylist".into(), url: "https://a.test/l.txt".into(), enabled: true }];
        assert!(stale(&dir, &lists, 24));
        std::fs::write(list_path(&dir, "easylist"), "||ads.test^\n").expect("write");
        assert!(!stale(&dir, &lists, 24));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
