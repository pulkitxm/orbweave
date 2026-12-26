use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use orbweave_core::AgentAccess;
use orbweave_platform::slices::env::{BarStyle, HighlightBox, Overlay, RecorderOptions, Ripple, VideoFormat};
use orbweave_platform::{App, Rect, WebViewId, World};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{self, flag, int, num, text};
use super::{spec, tab_param};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::page::common::space_access;
use crate::error::{CommandError, ErrorCode};

pub const FORMATS: &[&str] = &["mp4", "webm", "gif"];
pub const CAPTIONS: &[&str] = &["auto", "manual", "off"];
pub const CHROME: &[&str] = &["none", "minimal", "window"];
pub const PACES: &[&str] = &["human", "fast"];
pub const PATHS: &[&str] = &["eased", "direct"];
pub const POSITIONS: &[&str] = &["bottom", "top"];
const WAITING: Duration = Duration::from_millis(200);
const RIPPLE_MS: u128 = 600;
const IDLE_CAP_MS: u64 = 400;
const GLIDE_MS: u128 = 450;
const HIGHLIGHT_MS: u128 = 900;
const KEYS_MS: u128 = 1200;
const AUTO_CAPTION_MS: u128 = 1800;
const FIRST_FRAME_POLL: Duration = Duration::from_millis(15);
const START_LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq)]
pub struct Demo {
    pub pace: String,
    pub cursor_path: String,
    pub typing_speed: u64,
}

impl Default for Demo {
    fn default() -> Self {
        Demo { pace: "fast".into(), cursor_path: "eased".into(), typing_speed: 0 }
    }
}

impl Demo {
    pub fn human(&self) -> bool {
        self.pace == "human"
    }

    pub fn step_delay(&self) -> u64 {
        if self.human() { 650 } else { 0 }
    }
}

#[derive(Debug, Clone)]
struct Glide {
    from: (f64, f64),
    to: (f64, f64),
    start: Instant,
}

#[derive(Debug)]
pub struct Recording {
    pub id: String,
    pub tab: String,
    pub owner: Option<String>,
    webview: WebViewId,
    platform: u32,
    pub path: PathBuf,
    format: &'static str,
    interval: Duration,
    viewport: (f64, f64),
    cursor: bool,
    ripples_on: bool,
    keys_on: bool,
    captions: String,
    compress: bool,
    bar: BarStyle,
    url: String,
    glide: Option<Glide>,
    ripples: Vec<((f64, f64), Instant)>,
    caption: Option<(String, Option<Instant>, bool)>,
    keys: Option<(String, Instant)>,
    highlight: Option<(Rect, Option<String>, Instant)>,
    started: Instant,
    last_append: Option<Instant>,
    last_pts: u64,
    inflight: bool,
    pub stopping: bool,
    pub markers: Vec<(String, u64)>,
    errors: u32,
}

#[derive(Debug, Default)]
pub struct Recordings {
    pub items: BTreeMap<String, Recording>,
    next: u64,
}

impl Recordings {
    pub fn on_tab<'a>(&'a mut self, tab: &'a str) -> impl Iterator<Item = &'a mut Recording> + 'a {
        self.items.values_mut().filter(move |recording| recording.tab == tab && !recording.stopping)
    }
}

fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

fn elapsed(since: Instant, now: Instant) -> u128 {
    now.saturating_duration_since(since).as_millis()
}

impl Recording {
    fn cursor_at(&self, now: Instant) -> Option<(f64, f64)> {
        let glide = self.glide.as_ref()?;
        let t = elapsed(glide.start, now) as f64 / GLIDE_MS as f64;
        let k = ease(t);
        Some((glide.from.0 + (glide.to.0 - glide.from.0) * k, glide.from.1 + (glide.to.1 - glide.from.1) * k))
    }

    fn move_to(&mut self, point: (f64, f64), direct: bool, now: Instant) -> Instant {
        let from = self.cursor_at(now).unwrap_or((self.viewport.0 / 2.0, self.viewport.1 * 0.6));
        let start = if direct { now.checked_sub(Duration::from_millis(GLIDE_MS as u64)).unwrap_or(now) } else { now };
        self.glide = Some(Glide { from, to: point, start });
        if direct { now } else { now + Duration::from_millis(GLIDE_MS as u64) }
    }

    fn overlay(&mut self, now: Instant) -> Overlay {
        self.ripples.retain(|(_, start)| now < *start || elapsed(*start, now) < RIPPLE_MS);
        let ripples = if self.ripples_on {
            self.ripples
                .iter()
                .filter(|(_, start)| now >= *start)
                .map(|((x, y), start)| Ripple { x: *x, y: *y, progress: elapsed(*start, now) as f64 / RIPPLE_MS as f64 })
                .collect()
        } else {
            Vec::new()
        };
        if self.caption.as_ref().is_some_and(|(_, until, _)| until.is_some_and(|until| now >= until)) {
            self.caption = None;
        }
        if self.keys.as_ref().is_some_and(|(_, at)| elapsed(*at, now) >= KEYS_MS) {
            self.keys = None;
        }
        if self.highlight.as_ref().is_some_and(|(_, _, at)| elapsed(*at, now) >= HIGHLIGHT_MS) {
            self.highlight = None;
        }
        Overlay {
            viewport: self.viewport,
            cursor: if self.cursor { self.cursor_at(now) } else { None },
            ripples,
            caption: self.caption.as_ref().map(|(text, _, _)| text.clone()),
            caption_top: self.caption.as_ref().is_some_and(|(_, _, top)| *top),
            keys: if self.keys_on { self.keys.as_ref().map(|(text, _)| text.clone()) } else { None },
            highlight: self.highlight.as_ref().map(|(rect, label, _)| HighlightBox { rect: *rect, label: label.clone() }),
            bar: self.bar,
            url: self.url.clone(),
        }
    }

    fn next_pts(&self, now: Instant) -> u64 {
        match self.last_append {
            None => 0,
            Some(last) => {
                let gap = elapsed(last, now) as u64;
                let gap = if self.compress { gap.min(IDLE_CAP_MS.max(self.interval.as_millis() as u64)) } else { gap };
                self.last_pts + gap.max(1)
            }
        }
    }

    fn duration_ms(&self) -> u64 {
        if self.last_append.is_none() { 0 } else { self.last_pts + self.interval.as_millis() as u64 }
    }

    fn auto_caption(&mut self, text: String, now: Instant) {
        if self.captions == "auto" && self.caption.as_ref().is_none_or(|(_, until, _)| until.is_some()) {
            self.caption = Some((text, Some(now + Duration::from_millis(AUTO_CAPTION_MS as u64)), false));
        }
    }
}

pub fn commands() -> Vec<Command> {
    vec![record_start(), record_stop(), caption(), demo_mode(), marker()]
}

fn record_start() -> Command {
    let spec = spec(
        "record.start",
        "Start recording",
        "Record a tab as an MP4 or GIF with the agent cursor, click ripples and captions drawn on",
        "Use to make a demo video or PR evidence of a flow; frames come from the page only",
        "recording",
        &["record", "start"],
        &[],
        vec![
            tab_param(),
            Field::optional("tabs", "Record several tabs, one file each", Shape::array(Shape::string())),
            Field::optional("format", "mp4, webm or gif; mp4 becomes webm on Linux without an H.264 encoder", Shape::one_of(FORMATS))
                .with_default(json!("mp4")),
            Field::optional("fps", "Frames per second", Shape::int_range(1, 60)).with_default(json!(15)),
            Field::optional(
                "size",
                "Output size in pixels; defaults to the viewport size",
                Shape::object(vec![
                    Field::required("width", "Pixels", Shape::int_range(16, 3840)),
                    Field::optional("height", "Pixels; follows the viewport aspect when left out", Shape::int_range(16, 2160)),
                ]),
            ),
            Field::optional("cursor", "Draw the agent cursor", Shape::Bool).with_default(json!(true)),
            Field::optional("ripples", "Draw click ripples", Shape::Bool).with_default(json!(true)),
            Field::optional("keys", "Draw key presses", Shape::Bool).with_default(json!(false)),
            Field::optional(
                "captions",
                "auto captions each action, manual only shows caption calls, off hides them",
                Shape::one_of(CAPTIONS),
            )
            .with_default(json!("auto")),
            Field::optional("compressIdle", "Trim pauses to about 400 ms", Shape::Bool).with_default(json!(true)),
            Field::optional("chrome", "Frame around the page: none, minimal URL bar or a window", Shape::one_of(CHROME))
                .with_default(json!("none")),
            Field::optional("path", "Output file; relative paths go in the agent folder", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("recording", "Recording id", Shape::string()),
            Field::required("recordings", "Every recording started, one per tab", Shape::array(Shape::string())),
            Field::required("path", "File the first recording writes", Shape::string()),
            Field::required("format", "Container the file really has: mp4, webm or gif", Shape::one_of(FORMATS)),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example { summary: "Record the current tab", args: "{}", cli: "record start" },
            Example {
                summary: "A GIF with key presses in a window frame",
                args: r#"{"format":"gif","keys":true,"chrome":"window"}"#,
                cli: "record start --format gif --keys --chrome window",
            },
        ],
    );
    Command::new(spec, start_handler).with_text(|value| {
        format!("recording {} to {}", value["recording"].as_str().unwrap_or_default(), value["path"].as_str().unwrap_or_default())
    })
}

struct StartPlan {
    tab: String,
    webview: WebViewId,
    owner: Option<String>,
    path: PathBuf,
    format: VideoFormat,
    fps: u32,
    size: Option<(u32, Option<u32>)>,
    args: Value,
}

fn start_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    if let Err(error) = util::resolve_tabs(ctx.browser, ctx.caller, &args, Permission::Sensitive) {
        return responder.fail(error);
    }
    let until = Instant::now() + START_LIMIT;
    let wanted = match text(&args, "format").unwrap_or("mp4") {
        "gif" => VideoFormat::Gif,
        "webm" => VideoFormat::Webm,
        _ => VideoFormat::Mp4,
    };
    let caller = ctx.caller.clone();
    ctx.app.env_video_format(
        wanted,
        Box::new(move |app, format| {
            crate::browser::with(app, move |browser, app| match format {
                Ok(format) => start_tabs(browser, app, &caller, format, args, until, responder),
                Err(error) => {
                    let error = CommandError::unsupported(format!("recording could not start: {error}"));
                    responder.fail(if wanted == VideoFormat::Webm { error.with_hint("record start --format mp4") } else { error });
                }
            });
        }),
    );
}

fn start_tabs(
    browser: &mut Browser,
    app: &mut App,
    caller: &Caller,
    format: VideoFormat,
    args: Value,
    until: Instant,
    responder: Responder,
) {
    let tabs = match util::resolve_tabs(browser, caller, &args, Permission::Sensitive) {
        Ok(tabs) => tabs,
        Err(error) => return responder.fail(error),
    };
    let extension = extension(format);
    let mut plans = Vec::new();
    for (index, tab) in tabs.iter().enumerate() {
        if browser.state.find_tab(tab).is_none() {
            return responder.fail(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
        }
        let webview = match util::live_webview(browser, tab) {
            Ok(webview) => webview,
            Err(error) => return responder.fail(error),
        };
        if browser.env.recordings.items.values().any(|recording| &recording.tab == tab && !recording.stopping) {
            return responder
                .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is already being recorded")).with_hint("record_stop"));
        }
        let requested = text(&args, "path").map(|path| {
            let path = with_container(path, extension);
            if index == 0 { path } else { suffixed(&path, tab) }
        });
        let path =
            match util::recording_path(browser, caller, requested.as_deref(), &format!("recording-{}-{tab}.{extension}", util::stamp())) {
                Ok(path) => path,
                Err(error) => return responder.fail(error),
            };
        let size = args
            .get("size")
            .and_then(|size| Some((clamp_side(size.get("width")?.as_u64()?), size.get("height").and_then(Value::as_u64).map(clamp_side))));
        plans.push(StartPlan {
            tab: tab.clone(),
            webview,
            owner: caller.agent_id().map(str::to_owned),
            path,
            format,
            fps: int(&args, "fps").unwrap_or(15).clamp(1, 60) as u32,
            size,
            args: args.clone(),
        });
    }
    start_next(browser, app, plans, extension, Vec::new(), until, responder);
}

pub const MAX_SIDE: u32 = 3840;
const MIN_SIDE: u32 = 16;

pub fn clamp_side(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(MAX_SIDE).clamp(MIN_SIDE, MAX_SIDE)
}

fn frame_size(width: f64, height: f64) -> (u32, u32) {
    let side = |value: f64| if value.is_finite() { clamp_side(value.round().max(0.0) as u64) } else { MIN_SIDE };
    (side(width), side(height))
}

fn extension(format: VideoFormat) -> &'static str {
    match format {
        VideoFormat::Mp4 => "mp4",
        VideoFormat::Webm => "webm",
        VideoFormat::Gif => "gif",
    }
}

fn with_container(path: &str, extension: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, given)) if FORMATS.iter().any(|format| given.eq_ignore_ascii_case(format)) => format!("{stem}.{extension}"),
        _ => path.to_owned(),
    }
}

fn suffixed(path: &str, tab: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}-{tab}.{ext}"),
        None => format!("{path}-{tab}"),
    }
}

fn answer_when_rolling(
    browser: &mut Browser,
    app: &mut App,
    started: Vec<(String, String)>,
    format: &'static str,
    responder: Responder,
    deadline: Instant,
) {
    let recordings = &browser.env.recordings.items;
    let waiting =
        started.iter().any(|(id, _)| recordings.get(id).is_some_and(|recording| recording.last_append.is_none() && !recording.stopping));
    if waiting && Instant::now() < deadline {
        browser.timers.after(
            FIRST_FRAME_POLL,
            Box::new(move |browser: &mut Browser, app: &mut App| answer_when_rolling(browser, app, started, format, responder, deadline)),
        );
        return;
    }
    let silent = started
        .iter()
        .filter_map(|(id, _)| recordings.get(id))
        .find(|recording| recording.last_append.is_none() && !recording.stopping && (recording.inflight || recording.errors > 0));
    if let Some(recording) = silent {
        let error = format!("recording could not start: no frame of {} was written in time", recording.tab);
        for (id, _) in started {
            finish_when_idle(browser, app, id, Responder::discard(), 0);
        }
        return responder.fail(CommandError::new(ErrorCode::Timeout, error).with_hint("record start --format gif"));
    }
    let first = started.first().cloned().unwrap_or_default();
    responder.ok(
        json!({ "recording": first.0, "recordings": started.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(), "path": first.1, "format": format }),
    );
}

fn start_next(
    browser: &mut Browser,
    app: &mut App,
    mut plans: Vec<StartPlan>,
    format: &'static str,
    mut started: Vec<(String, String)>,
    until: Instant,
    responder: Responder,
) {
    if plans.is_empty() {
        return answer_when_rolling(browser, app, started, format, responder, until);
    }
    let plan = plans.remove(0);
    let webview = plan.webview;
    util::eval(
        app,
        webview,
        World::Agent,
        "return { width: innerWidth, height: innerHeight, url: location.href };",
        Box::new(move |browser: &mut Browser, app: &mut App, result| {
            let page = match result {
                Ok(page) => page,
                Err(error) => {
                    for (id, _) in started {
                        finish_when_idle(browser, app, id, Responder::discard(), 0);
                    }
                    return responder
                        .fail(CommandError::new(ErrorCode::NotActionable, format!("{} did not report its size: {error}", plan.tab)));
                }
            };
            match begin(browser, app, plan, &page) {
                Ok(entry) => {
                    started.push(entry);
                    start_next(browser, app, plans, format, started, until, responder);
                }
                Err(error) => {
                    for (id, _) in started {
                        finish_when_idle(browser, app, id, Responder::discard(), 0);
                    }
                    responder.fail(error);
                }
            }
        }),
    );
}

fn begin(browser: &mut Browser, app: &mut App, plan: StartPlan, page: &Value) -> Result<(String, String), CommandError> {
    let viewport = (page["width"].as_f64().unwrap_or(1280.0).max(16.0), page["height"].as_f64().unwrap_or(800.0).max(16.0));
    let bar = match text(&plan.args, "chrome").unwrap_or("none") {
        "minimal" => BarStyle::Minimal,
        "window" => BarStyle::Window,
        _ => BarStyle::None,
    };
    let (width, explicit_height) = match plan.size {
        Some((width, height)) => (f64::from(width), height.map(f64::from)),
        None => (viewport.0.min(1920.0), None),
    };
    let scale = width / viewport.0;
    let bar_px = if bar == BarStyle::None { 0.0 } else { 40.0 * scale };
    let height = explicit_height.unwrap_or(viewport.1 * scale + bar_px);
    let (frame_width, frame_height) = frame_size(width, height);
    let options = RecorderOptions { path: plan.path.clone(), format: plan.format, width: frame_width, height: frame_height, fps: plan.fps };
    let platform =
        app.env_record_start(options).map_err(|error| CommandError::unsupported(format!("recording could not start: {error}")))?;
    let id = {
        let recordings = &mut browser.env.recordings;
        recordings.next += 1;
        format!("v{}", recordings.next)
    };
    let interval = Duration::from_millis(u64::from(1000 / plan.fps.max(1)).max(16));
    let recording = Recording {
        id: id.clone(),
        tab: plan.tab.clone(),
        owner: plan.owner,
        webview: plan.webview,
        platform,
        path: plan.path.clone(),
        format: extension(plan.format),
        interval,
        viewport,
        cursor: flag(&plan.args, "cursor") != Some(false),
        ripples_on: flag(&plan.args, "ripples") != Some(false),
        keys_on: flag(&plan.args, "keys") == Some(true),
        captions: text(&plan.args, "captions").unwrap_or("auto").to_owned(),
        compress: flag(&plan.args, "compressIdle") != Some(false),
        bar,
        url: page["url"].as_str().unwrap_or_default().to_owned(),
        glide: None,
        ripples: Vec::new(),
        caption: None,
        keys: None,
        highlight: None,
        started: Instant::now(),
        last_append: None,
        last_pts: 0,
        inflight: false,
        stopping: false,
        markers: Vec::new(),
        errors: 0,
    };
    browser.env.recordings.items.insert(id.clone(), recording);
    super::push_config(browser, app, &plan.tab);
    browser.events.emit("recording_started", json!({ "recording": id, "tab": plan.tab, "path": plan.path.display().to_string() }));
    tick(browser, app, id.clone());
    Ok((id, plan.path.display().to_string()))
}

fn schedule(browser: &mut Browser, id: String, delay: Duration) {
    browser.timers.after(delay, Box::new(move |browser: &mut Browser, app: &mut App| tick(browser, app, id)));
}

#[derive(Clone, Copy, PartialEq)]
enum Standing {
    Rolling,
    Waiting,
    Over,
}

fn standing(browser: &Browser, recording: &Recording) -> Standing {
    let Some(agent) = &recording.owner else {
        return Standing::Rolling;
    };
    let Some((space, tab)) = browser.state.find_tab(&recording.tab) else {
        return Standing::Waiting;
    };
    let own = tab.owner.as_ref().map_or(tab.background, |owner| owner == agent);
    if !own || browser.agents.is_stopped(agent) {
        Standing::Over
    } else if browser.agents.is_paused(agent) || space_access(browser, &space.id) == AgentAccess::Off {
        Standing::Waiting
    } else {
        Standing::Rolling
    }
}

fn tick(browser: &mut Browser, app: &mut App, id: String) {
    let now = Instant::now();
    match browser.env.recordings.items.get(&id).filter(|recording| !recording.stopping).map(|recording| standing(browser, recording)) {
        None => return,
        Some(Standing::Over) => return finish_when_idle(browser, app, id, Responder::discard(), 0),
        Some(Standing::Waiting) => return schedule(browser, id, WAITING),
        Some(Standing::Rolling) => {}
    }
    let Some(recording) = browser.env.recordings.items.get_mut(&id) else {
        return;
    };
    let interval = recording.interval;
    if recording.inflight || browser.tabs.webview(&recording.tab) != Some(recording.webview) {
        schedule(browser, id, interval);
        return;
    }
    recording.inflight = true;
    let overlay = recording.overlay(now);
    let pts = recording.next_pts(now);
    let skip = recording.compress && recording.last_append.is_some();
    let (platform, webview) = (recording.platform, recording.webview);
    let frame_id = id.clone();
    app.env_record_frame(
        platform,
        webview,
        overlay,
        pts,
        skip,
        Box::new(move |app, result| {
            crate::browser::with(app, move |browser, _app| {
                if let Some(recording) = browser.env.recordings.items.get_mut(&frame_id) {
                    recording.inflight = false;
                    match result {
                        Ok(true) => {
                            recording.last_append = Some(now);
                            recording.last_pts = pts;
                        }
                        Ok(false) => {}
                        Err(_) => recording.errors += 1,
                    }
                }
            });
        }),
    );
    schedule(browser, id, interval);
}

fn record_stop() -> Command {
    let spec = spec(
        "record.stop",
        "Stop recording",
        "Finish a recording and return the file, duration, poster frame and chapters",
        "Use when the flow you are recording is done",
        "recording",
        &["record", "stop"],
        &[],
        vec![Field::optional("id", "Recording id; defaults to your latest recording", Shape::string())],
        Shape::object(vec![
            Field::required("recording", "Recording id", Shape::string()),
            Field::required("path", "Video file", Shape::string()),
            Field::required("format", "Container the file really has: mp4, webm or gif", Shape::one_of(FORMATS)),
            Field::required("durationMs", "Length of the video", Shape::integer()),
            Field::required("size", "File size in bytes", Shape::integer()),
            Field::required("frames", "Frames written", Shape::integer()),
            Field::optional("poster", "Poster frame JPEG", Shape::string()),
            Field::required(
                "chapters",
                "Markers with their time",
                Shape::array(Shape::object(vec![
                    Field::required("label", "Marker label", Shape::string()),
                    Field::required("atMs", "Time in the video", Shape::integer()),
                ])),
            ),
        ]),
        Permission::Read,
        Effects::WRITE,
        &[
            Example { summary: "Stop the latest recording", args: "{}", cli: "record stop" },
            Example { summary: "Stop one recording", args: r#"{"id":"v2"}"#, cli: "record stop --id v2" },
        ],
    );
    Command::new(spec, stop_handler).with_text(|value| {
        let mut lines = vec![
            format!(
                "{} {} {} {}",
                value["path"].as_str().unwrap_or_default(),
                util::clock(value["durationMs"].as_u64().unwrap_or(0)),
                util::human_size(value["size"].as_u64().unwrap_or(0)),
                value["poster"].as_str().map(|poster| format!("poster {poster}")).unwrap_or_default()
            )
            .trim_end()
            .to_owned(),
        ];
        for chapter in value["chapters"].as_array().cloned().unwrap_or_default() {
            lines.push(format!("{} {}", util::clock(chapter["atMs"].as_u64().unwrap_or(0)), chapter["label"].as_str().unwrap_or_default()));
        }
        lines.join("\n")
    })
}

fn caller_recording(browser: &Browser, owner: Option<&str>, id: Option<&str>) -> Result<String, CommandError> {
    let recordings = &browser.env.recordings.items;
    if let Some(id) = id {
        return recordings
            .get(id)
            .filter(|recording| owner.is_none() || recording.owner.as_deref() == owner)
            .map(|recording| recording.id.clone())
            .ok_or_else(|| CommandError::not_found(format!("no recording {id}")).with_hint("record_start"));
    }
    recordings
        .values()
        .filter(|recording| !recording.stopping && (owner.is_none() || recording.owner.as_deref() == owner))
        .max_by_key(|recording| recording.started)
        .map(|recording| recording.id.clone())
        .ok_or_else(|| CommandError::not_found("nothing is being recorded").with_hint("record_start"))
}

fn stop_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = match caller_recording(ctx.browser, ctx.caller.agent_id(), text(&args, "id")) {
        Ok(id) => id,
        Err(error) => return responder.fail(error),
    };
    finish_when_idle(ctx.browser, ctx.app, id, responder, 0);
}

fn finish_when_idle(browser: &mut Browser, app: &mut App, id: String, responder: Responder, waited: u32) {
    let Some(recording) = browser.env.recordings.items.get_mut(&id) else {
        return responder.fail(CommandError::not_found(format!("no recording {id}")));
    };
    recording.stopping = true;
    if recording.inflight && waited < 100 {
        browser.timers.after(
            Duration::from_millis(30),
            Box::new(move |browser: &mut Browser, app: &mut App| finish_when_idle(browser, app, id, responder, waited + 1)),
        );
        return;
    }
    let Some(recording) = browser.env.recordings.items.remove(&id) else {
        return responder.fail(CommandError::not_found(format!("no recording {id}")));
    };
    let poster = recording.path.with_extension("poster.jpg");
    let duration = recording.duration_ms();
    let chapters: Vec<Value> = recording.markers.iter().map(|(label, at)| json!({ "label": label, "atMs": at })).collect();
    let path = recording.path.clone();
    let format = recording.format;
    let tab = recording.tab.clone();
    super::push_config(browser, app, &tab);
    app.env_record_finish(
        recording.platform,
        Some(poster),
        Box::new(move |app, result| {
            crate::browser::with(app, move |browser, _app| match result {
                Ok(summary) => {
                    let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(summary.bytes);
                    browser.events.emit("recording_finished", json!({ "recording": id, "tab": tab, "path": path.display().to_string() }));
                    responder.ok(json!({
                        "recording": id,
                        "path": path.display().to_string(),
                        "format": format,
                        "durationMs": duration,
                        "size": size,
                        "frames": summary.frames,
                        "poster": summary.poster.map(|poster| poster.display().to_string()),
                        "chapters": chapters,
                    }));
                }
                Err(error) => {
                    responder.fail(CommandError::new(ErrorCode::NotActionable, format!("the recording could not be finished: {error}")))
                }
            });
        }),
    );
}

fn caption() -> Command {
    let spec = spec(
        "caption",
        "Show a caption",
        "Draw a caption onto the recording of a tab",
        "Use while recording to explain the next step in the video",
        "recording",
        &["caption"],
        &["text"],
        vec![
            Field::required("text", "Caption text", Shape::text(1, 200)),
            Field::optional("duration", "Milliseconds to show it; 0 keeps it until the next caption", Shape::int_range(0, 600_000))
                .with_default(json!(2500)),
            Field::optional("position", "bottom or top", Shape::one_of(POSITIONS)).with_default(json!("bottom")),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("ok", "The caption shows", Shape::Bool),
            Field::required("recordings", "Recordings that show it", Shape::array(Shape::string())),
        ]),
        Permission::Interact,
        Effects::WRITE,
        &[
            Example {
                summary: "Caption the next step",
                args: r#"{"text":"Creating the project"}"#,
                cli: r#"caption "Creating the project""#,
            },
            Example {
                summary: "A title at the top",
                args: r#"{"text":"Checkout","position":"top","duration":0}"#,
                cli: "caption Checkout --position top --duration 0",
            },
        ],
    );
    Command::new(spec, caption_handler).with_text(|value| {
        format!(
            "caption on {}",
            value["recordings"]
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                .unwrap_or_default()
        )
    })
}

fn tab_recordings(ctx: &mut Ctx<'_>, args: &Value) -> Result<Vec<String>, CommandError> {
    let owner = ctx.caller.agent_id().map(str::to_owned);
    let explicit = text(args, "tab").map(str::to_owned);
    let current = explicit.clone().or_else(|| util::caller_tab(ctx.browser, ctx.caller));
    let ids: Vec<String> = ctx
        .browser
        .env
        .recordings
        .items
        .values()
        .filter(|recording| !recording.stopping && (owner.is_none() || recording.owner == owner))
        .filter(|recording| match (&explicit, &current) {
            (Some(tab), _) => &recording.tab == tab,
            (None, Some(tab)) => &recording.tab == tab || recording.owner == owner,
            (None, None) => owner.is_none() || recording.owner == owner,
        })
        .map(|recording| recording.id.clone())
        .collect();
    if ids.is_empty() {
        return Err(CommandError::new(ErrorCode::NotActionable, "no recording is running for this tab").with_hint("record_start"));
    }
    Ok(ids)
}

fn caption_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let ids = match tab_recordings(ctx, &args) {
        Ok(ids) => ids,
        Err(error) => return responder.fail(error),
    };
    let now = Instant::now();
    let duration = int(&args, "duration").unwrap_or(2500).max(0) as u64;
    let top = text(&args, "position") == Some("top");
    let caption = text(&args, "text").unwrap_or_default().to_owned();
    for id in &ids {
        if let Some(recording) = ctx.browser.env.recordings.items.get_mut(id)
            && recording.captions != "off"
        {
            let until = (duration > 0).then(|| now + Duration::from_millis(duration));
            recording.caption = Some((caption.clone(), until, top));
        }
    }
    responder.ok(json!({ "ok": true, "recordings": ids }));
}

fn marker() -> Command {
    let spec = spec(
        "marker",
        "Add a chapter marker",
        "Mark the current moment of a recording or trace as a chapter",
        "Use between the parts of a recorded flow so the video gets chapters",
        "recording",
        &["marker"],
        &["label"],
        vec![Field::required("label", "Chapter name", Shape::text(1, 120)), tab_param()],
        Shape::object(vec![
            Field::required("ok", "The marker was added", Shape::Bool),
            Field::required("atMs", "Time in the video", Shape::integer()),
        ]),
        Permission::Interact,
        Effects::WRITE,
        &[Example { summary: "Mark the checkout step", args: r#"{"label":"Checkout"}"#, cli: "marker Checkout" }],
    );
    Command::new(spec, marker_handler).with_text(|value| format!("marker at {}", util::clock(value["atMs"].as_u64().unwrap_or(0))))
}

fn marker_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let label = text(&args, "label").unwrap_or_default().to_owned();
    let traced = super::trace::mark(ctx.browser, ctx.caller, &label);
    let ids = match tab_recordings(ctx, &args) {
        Ok(ids) => ids,
        Err(_) if traced => return responder.ok(json!({ "ok": true, "atMs": 0 })),
        Err(error) => return responder.fail(error.with_hint("record_start or trace_start")),
    };
    let now = Instant::now();
    let mut at = 0;
    for id in &ids {
        if let Some(recording) = ctx.browser.env.recordings.items.get_mut(id) {
            at = recording.next_pts(now);
            recording.markers.push((label.clone(), at));
            if recording.captions == "auto" {
                recording.caption = Some((label.clone(), Some(now + Duration::from_millis(AUTO_CAPTION_MS as u64)), true));
            }
        }
    }
    responder.ok(json!({ "ok": true, "atMs": at }));
}

fn demo_mode() -> Command {
    let spec = spec(
        "demo.mode",
        "Demo pacing",
        "Slow agent actions to human pace with eased cursor moves, for recordings",
        "Use before recording a demo so the video is easy to follow; fast turns it off",
        "recording",
        &["demo", "mode"],
        &[],
        vec![
            Field::optional("pace", "human waits between actions, fast does not", Shape::one_of(PACES)).with_default(json!("human")),
            Field::optional("cursorPath", "eased glides the cursor, direct jumps", Shape::one_of(PATHS)).with_default(json!("eased")),
            Field::optional("typingSpeed", "Milliseconds per typed character in macro replay", Shape::int_range(0, 1000))
                .with_default(json!(60)),
        ],
        Shape::object(vec![
            Field::required("ok", "Demo pacing changed", Shape::Bool),
            Field::required("pace", "Active pace", Shape::string()),
            Field::required("cursorPath", "Active cursor path", Shape::string()),
            Field::required("typingSpeed", "Milliseconds per character", Shape::integer()),
        ]),
        Permission::Manage,
        Effects { idempotent: true, ..Effects::WRITE },
        &[
            Example { summary: "Human pace", args: r#"{"pace":"human"}"#, cli: "demo mode --pace human" },
            Example { summary: "Back to full speed", args: r#"{"pace":"fast"}"#, cli: "demo mode --pace fast" },
        ],
    );
    Command::new(spec, demo_handler).with_text(|value| {
        format!(
            "demo pace {}, cursor {}, {} ms per key",
            value["pace"].as_str().unwrap_or_default(),
            value["cursorPath"].as_str().unwrap_or_default(),
            value["typingSpeed"]
        )
    })
}

fn demo_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let demo = Demo {
        pace: text(&args, "pace").unwrap_or("human").to_owned(),
        cursor_path: text(&args, "cursorPath").unwrap_or("eased").to_owned(),
        typing_speed: int(&args, "typingSpeed").unwrap_or(60).max(0) as u64,
    };
    let value = json!({ "ok": true, "pace": demo.pace, "cursorPath": demo.cursor_path, "typingSpeed": demo.typing_speed });
    ctx.browser.env.demo = demo;
    responder.ok(value);
}

fn rect_of(value: &Value) -> Option<Rect> {
    Some(Rect::new(value.get("x")?.as_f64()?, value.get("y")?.as_f64()?, value.get("width")?.as_f64()?, value.get("height")?.as_f64()?))
}

fn center(rect: &Rect) -> (f64, f64) {
    (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

pub fn on_input(browser: &mut Browser, _app: &mut App, tab: &str, record: &Value) {
    let direct = browser.env.demo.cursor_path == "direct";
    let now = Instant::now();
    for recording in browser.env.recordings.on_tab(tab) {
        let kind = record["kind"].as_str().unwrap_or_default();
        let rect = rect_of(&record["rect"]);
        let point = match (num(record, "x"), num(record, "y")) {
            (Some(x), Some(y)) if x > 0.0 || y > 0.0 => Some((x, y)),
            _ => rect.as_ref().map(center),
        };
        match kind {
            "click" | "check" => {
                if let Some(point) = point {
                    let arrive = recording.move_to(point, direct, now);
                    recording.ripples.push((point, arrive));
                }
                let label = record["label"].as_str().unwrap_or_default().to_owned();
                if let Some(rect) = rect {
                    recording.highlight = Some((rect, (!label.is_empty()).then(|| label.clone()), now));
                }
                if !label.is_empty() {
                    recording.auto_caption(format!("Click {label}"), now);
                }
            }
            "fill" | "select" => {
                if let Some(point) = point {
                    recording.move_to(point, direct, now);
                }
                if let Some(rect) = rect {
                    recording.highlight = Some((rect, None, now));
                }
                let field = record["field"].as_str().unwrap_or("field").replace('_', " ");
                let caption = if kind == "select" {
                    format!(
                        "Choose {}",
                        record["labels"]
                            .as_array()
                            .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                            .unwrap_or_default()
                    )
                } else {
                    format!("Fill {field}")
                };
                recording.auto_caption(caption, now);
            }
            "key" => {
                let key = record["key"].as_str().unwrap_or_default();
                let named = record["named"] == true;
                let text = match (&recording.keys, named) {
                    (Some((previous, at)), false)
                        if elapsed(*at, now) < KEYS_MS && !previous.contains(' ') && previous.chars().count() < 24 =>
                    {
                        format!("{previous}{key}")
                    }
                    _ => key.to_owned(),
                };
                recording.keys = Some((text, now));
            }
            _ => {}
        }
    }
}

pub fn on_navigation(browser: &mut Browser, tab: &str, url: &str) {
    let now = Instant::now();
    let short = util::host_of(url).unwrap_or_else(|| url.to_owned());
    for recording in browser.env.recordings.on_tab(tab) {
        recording.url = url.to_owned();
        recording.auto_caption(format!("Open {short}"), now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording() -> Recording {
        Recording {
            id: "v1".into(),
            tab: "t1".into(),
            owner: None,
            webview: WebViewId(1),
            platform: 1,
            path: PathBuf::from("a.mp4"),
            format: "mp4",
            interval: Duration::from_millis(66),
            viewport: (1000.0, 600.0),
            cursor: true,
            ripples_on: true,
            keys_on: true,
            captions: "auto".into(),
            compress: true,
            bar: BarStyle::None,
            url: String::new(),
            glide: None,
            ripples: Vec::new(),
            caption: None,
            keys: None,
            highlight: None,
            started: Instant::now(),
            last_append: None,
            last_pts: 0,
            inflight: false,
            stopping: false,
            markers: Vec::new(),
            errors: 0,
        }
    }

    #[test]
    fn frame_sides_are_clamped_for_the_encoder() {
        assert_eq!(clamp_side(100_000), MAX_SIDE);
        assert_eq!(clamp_side(3), 16);
        assert_eq!(clamp_side(1280), 1280);
        assert_eq!(frame_size(f64::NAN, 1e12), (16, MAX_SIDE));
        assert_eq!(frame_size(1279.6, 800.2), (1280, 800));
    }

    #[test]
    fn file_names_follow_the_real_container() {
        assert_eq!(with_container("demo.mp4", "webm"), "demo.webm");
        assert_eq!(with_container("out/demo.MP4", "mp4"), "out/demo.mp4");
        assert_eq!(with_container("v1.2 demo", "webm"), "v1.2 demo");
        assert_eq!(with_container("demo", "webm"), "demo");
    }

    #[test]
    fn easing_runs_from_zero_to_one() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.5).abs() < 1e-9);
        assert!(ease(0.25) < 0.25);
    }

    #[test]
    fn the_cursor_glides_to_its_target() {
        let mut rec = recording();
        let now = Instant::now();
        rec.move_to((100.0, 100.0), false, now);
        let start = rec.cursor_at(now).unwrap();
        assert_eq!(start, (500.0, 360.0));
        let end = rec.cursor_at(now + Duration::from_millis(600)).unwrap();
        assert_eq!(end, (100.0, 100.0));
        rec.move_to((10.0, 20.0), true, now);
        assert_eq!(rec.cursor_at(now).unwrap(), (10.0, 20.0));
    }

    #[test]
    fn idle_gaps_are_capped_when_compressing() {
        let mut rec = recording();
        let now = Instant::now();
        assert_eq!(rec.next_pts(now), 0);
        rec.last_append = Some(now);
        rec.last_pts = 1000;
        assert_eq!(rec.next_pts(now + Duration::from_secs(10)), 1400);
        rec.compress = false;
        assert_eq!(rec.next_pts(now + Duration::from_secs(10)), 11_000);
    }

    #[test]
    fn overlays_expire_ripples_keys_and_auto_captions() {
        let mut rec = recording();
        let now = Instant::now();
        rec.ripples.push(((10.0, 10.0), now));
        rec.keys = Some(("Enter".into(), now));
        rec.auto_caption("Click Save".into(), now);
        let overlay = rec.overlay(now + Duration::from_millis(100));
        assert_eq!(overlay.ripples.len(), 1);
        assert_eq!(overlay.keys.as_deref(), Some("Enter"));
        assert_eq!(overlay.caption.as_deref(), Some("Click Save"));
        let later = rec.overlay(now + Duration::from_secs(5));
        assert!(later.ripples.is_empty());
        assert!(later.keys.is_none());
        assert!(later.caption.is_none());
    }

    #[test]
    fn manual_captions_are_not_replaced_by_auto_ones() {
        let mut rec = recording();
        let now = Instant::now();
        rec.caption = Some(("Intro".into(), None, true));
        rec.auto_caption("Click Save".into(), now);
        assert_eq!(rec.caption.as_ref().unwrap().0, "Intro");
    }

    #[test]
    fn demo_pace_sets_step_delay() {
        assert_eq!(Demo::default().step_delay(), 0);
        assert_eq!(Demo { pace: "human".into(), ..Demo::default() }.step_delay(), 650);
    }
}
