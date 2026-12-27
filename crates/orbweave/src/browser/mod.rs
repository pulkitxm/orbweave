pub mod agents;
pub mod events;
pub mod hosts;
pub mod idle;
mod patch;
pub mod persist;
pub mod tabs;
pub mod timers;
pub mod windows;

use std::cell::RefCell;
use std::process::ExitCode;
use std::sync::Arc;

use orbweave_core::{Settings, State};
use orbweave_net::endpoint::{InstanceLock, LockError, RunDir, wait_for_exit};
use orbweave_net::ipc::IpcListener;
use orbweave_platform::{App, Event, Proxy, WebViewId};

use crate::catalogue::Catalogue;
use crate::command::Surface;
use crate::commands::{browse, data, env, page, surfaces};
use crate::role::LaunchOptions;

pub struct Boot {
    pub run_dir: RunDir,
    pub lock: Option<InstanceLock>,
    pub listener: Option<IpcListener>,
}

pub struct Browser {
    pub options: LaunchOptions,
    pub catalogue: Arc<Catalogue>,
    pub boot: Boot,
    pub proxy: Option<Proxy>,
    pub state: State,
    pub settings: Settings,
    pub dark: bool,
    pub windows: windows::Windows,
    pub tabs: tabs::Tabs,
    pub hosts: hosts::Hosts,
    pub agents: agents::Agents,
    pub events: events::Events,
    pub timers: timers::Timers,
    pub idle: idle::Idle,
    pub persist: persist::Persist,
    pub browse: browse::State,
    pub data: data::State,
    pub surfaces: surfaces::State,
    pub page: page::State,
    pub env: env::State,
    pub quitting: bool,
}

type Deferred = Box<dyn FnOnce(&mut Browser, &mut App)>;

thread_local! {
    static BROWSER: RefCell<Option<Browser>> = const { RefCell::new(None) };
    static DEFERRED: RefCell<Vec<Deferred>> = const { RefCell::new(Vec::new()) };
}

pub fn install(browser: Browser) {
    BROWSER.set(Some(browser));
}

pub fn with(app: &mut App, job: impl FnOnce(&mut Browser, &mut App) + 'static) {
    BROWSER.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            DEFERRED.with_borrow_mut(|queue| queue.push(Box::new(job)));
            return;
        };
        let Some(browser) = slot.as_mut() else {
            return;
        };
        idle::watch(browser, app, job);
        while let Some(next) = DEFERRED.with_borrow_mut(|queue| (!queue.is_empty()).then(|| queue.remove(0))) {
            idle::watch(browser, app, next);
        }
        browser.flush(app);
    });
}

pub fn handle(app: &mut App, event: Event) {
    with(app, move |browser, app| browser.on_event(app, event));
}

pub fn launch(options: LaunchOptions) -> ExitCode {
    let options = env::headless::prepare(options);
    orbweave_platform::set_hidden(options.hidden);
    orbweave_sys::keychain::allow_prompts(keychain_prompts(&options));
    let run_dir = RunDir::default_location();
    if let Err(error) = run_dir.ensure() {
        eprintln!("orbweave: cannot create {}: {error}", run_dir.path().display());
        return ExitCode::from(1);
    }
    let lock = match run_dir.acquire_lock() {
        Ok(lock) => lock,
        Err(LockError::AlreadyRunning) => return crate::client::handoff(&run_dir, &options),
        Err(LockError::Io(error)) => {
            eprintln!("orbweave: instance lock failed: {error}");
            return ExitCode::from(1);
        }
    };
    let listener = match IpcListener::bind(&run_dir.ipc_endpoint()) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("orbweave: cannot listen on {}: {error}", run_dir.ipc_endpoint());
            return ExitCode::from(1);
        }
    };
    if let Some(pid) = options.watch_pid {
        watch_parent(pid);
    }
    let boot = Boot { run_dir, lock: Some(lock), listener: Some(listener) };
    let browser = Browser::new(options, boot);
    env::shields::before_engine_starts(&browser.settings);
    install(browser);
    orbweave_platform::set_chrome_resolver(Box::new(|path| orbweave_ui::asset(path).map(|(mime, body)| (mime.to_owned(), body.to_vec()))));
    orbweave_platform::run(handle)
}

pub fn keychain_prompts(options: &LaunchOptions) -> bool {
    !options.hidden
}

fn watch_parent(pid: u32) {
    let spawned = std::thread::Builder::new().name("watch-parent".into()).spawn(move || {
        wait_for_exit(pid);
        std::process::exit(0);
    });
    if let Err(error) = spawned {
        eprintln!("orbweave: cannot watch the parent process: {error}");
    }
}

impl Browser {
    pub fn new(options: LaunchOptions, boot: Boot) -> Self {
        let mut persist = persist::Persist::new(orbweave_sys::paths::data_dir());
        let (mut state, settings) = persist.load();
        let mut tabs = tabs::Tabs::default();
        tabs.adopt(&mut state);
        Browser {
            options,
            catalogue: Arc::new(Catalogue::load()),
            boot,
            proxy: None,
            state,
            settings,
            dark: false,
            windows: windows::Windows::default(),
            tabs,
            hosts: hosts::Hosts::default(),
            agents: agents::Agents::default(),
            events: events::Events::default(),
            timers: timers::Timers::default(),
            idle: idle::Idle::default(),
            persist,
            browse: browse::State::default(),
            data: data::State::default(),
            surfaces: surfaces::State::default(),
            page: page::State::default(),
            env: env::State::default(),
            quitting: false,
        }
    }

    pub fn proxy(&self) -> Proxy {
        match &self.proxy {
            Some(proxy) => proxy.clone(),
            None => panic!("the platform proxy is used before the app is ready"),
        }
    }

    pub fn changed(&mut self) {
        self.windows.mark_dirty();
        self.persist.mark_dirty();
        self.idle.stir();
    }

    fn start(&mut self, app: &mut App) {
        let proxy = app.proxy();
        self.timers.start(proxy.clone());
        self.proxy = Some(proxy);
        browse::on_start(self, app);
        data::on_start(self, app);
        page::on_start(self, app);
        env::on_start(self, app);
        if !self.options.agents_only {
            windows::open_main(self, app);
            let urls = std::mem::take(&mut self.options.urls);
            self.open_urls(app, urls, Surface::Handoff);
            browse::lifecycle::wake_restored(self, app);
        }
        surfaces::on_start(self, app);
    }

    pub fn open_urls(&mut self, app: &mut App, urls: Vec<String>, surface: Surface) {
        windows::open_urls(self, app, urls, surface);
    }

    pub fn quit(&mut self, app: &mut App) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        if self.page.vault_queue.busy() {
            browse::lifecycle::save_sessions(self, app);
            persist::flush(self);
            return browse::window::toast(self, app, "Saving your passwords and cards before orbweave closes");
        }
        self.leave(app);
    }

    pub fn leave(&mut self, app: &mut App) {
        surfaces::on_quit(self, app);
        browse::on_quit(self);
        browse::lifecycle::save_sessions(self, app);
        persist::flush(self);
        data::update::on_quit(self);
        app.quit();
    }

    fn flush(&mut self, app: &mut App) {
        windows::flush(self, app);
        persist::schedule(self);
    }

    fn bench_observe(&self, event: &Event) {
        let (ev, webview) = match event {
            Event::Ready => return crate::bench::mark("event_loop_ready"),
            Event::NavigationCommitted { webview, .. } => ("nav_committed", *webview),
            Event::LoadFinished { webview, .. } => ("nav_finished", *webview),
            Event::LoadFailed { webview, .. } => ("nav_failed", *webview),
            Event::ChromeMessage { webview, json } if json.contains("\"ready\"") => {
                if self.windows.list.iter().any(|window| window.chrome == *webview) {
                    crate::bench::mark("chrome_ready");
                }
                return;
            }
            _ => return,
        };
        if let Some(tab) = self.tabs.tab_of(webview) {
            crate::bench::mark_with(ev, || serde_json::json!({ "tab": tab }));
        }
    }

    fn owned_by_agent(&self, webview: WebViewId) -> bool {
        self.tabs.tab_of(webview).and_then(|tab| self.state.find_tab(tab)).is_some_and(|(_, tab)| tab.background || tab.owner.is_some())
    }

    fn on_event(&mut self, app: &mut App, event: Event) {
        if crate::bench::enabled() {
            self.bench_observe(&event);
        }
        match event {
            Event::Ready => self.start(app),
            Event::QuitRequested => self.quit(app),
            Event::OpenUrls(urls) => self.open_urls(app, urls, Surface::Handoff),
            Event::ThemeChanged { dark } => {
                self.dark = dark;
                self.windows.mark_dirty();
            }
            Event::ChromeMessage { webview, json } => windows::on_chrome_message(self, app, webview, &json),
            Event::WindowResized { window, width, height } => windows::resized(self, app, window, width, height),
            Event::WindowCloseRequested(window) => windows::close(self, app, window),
            Event::PermissionRequested { webview, origin, kind, reply } => {
                if self.owned_by_agent(webview) {
                    page::on_permission(self, app, webview, &origin, &kind, reply);
                } else {
                    browse::on_permission(self, app, webview, &origin, &kind, reply);
                }
            }
            Event::Dialog { webview, kind, message, default, reply } => {
                if self.owned_by_agent(webview) {
                    page::on_dialog(self, app, webview, kind, &message, default, reply);
                } else {
                    browse::on_dialog(self, app, webview, kind, &message, default, reply);
                }
            }
            Event::FileChooser { webview, multiple, reply } => {
                if self.owned_by_agent(webview) {
                    page::on_file_chooser(self, app, webview, multiple, reply);
                } else {
                    browse::on_file_chooser(self, app, webview, multiple, reply);
                }
            }
            Event::Browse(event) => browse::on_platform(self, app, event),
            Event::Data(event) => data::on_platform(self, app, event),
            Event::Surfaces(event) => surfaces::on_platform(self, app, event),
            Event::Page(event) => page::on_platform(self, app, event),
            Event::Env(event) => env::on_platform(self, app, event),
            other => {
                tabs::observe(self, app, &other);
                browse::on_event(self, app, &other);
                data::on_event(self, app, &other);
                surfaces::on_event(self, app, &other);
                page::on_event(self, app, &other);
                env::on_event(self, app, &other);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_and_headless_browsers_never_wait_on_a_keychain_prompt() {
        assert!(keychain_prompts(&LaunchOptions::default()));
        assert!(!keychain_prompts(&LaunchOptions { hidden: true, ..LaunchOptions::default() }));
        let headless = env::headless::prepare(LaunchOptions { headless: Some("none".into()), ..LaunchOptions::default() });
        assert!(!keychain_prompts(&headless));
    }
}
