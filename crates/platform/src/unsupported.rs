mod browse;
mod data;
mod env;
mod page;
mod surfaces;

use std::path::Path;

use crate::types::{
    ChromeResolver, Cookie, Event, HostId, Image, Key, Menu, Modifiers, Parent, Rect, Reply, Store, WebViewId, WebViewOptions, WindowId,
    WindowOptions, World,
};

pub const UNSUPPORTED: &str = "unsupported: this platform backend is not implemented yet";

pub struct App {
    next_id: u32,
}

#[derive(Clone)]
pub struct Proxy;

impl Proxy {
    pub fn send(&self, job: Box<dyn FnOnce(&mut App) + Send>) {
        drop(job);
    }
}

pub fn set_chrome_resolver(resolver: ChromeResolver) {
    drop(resolver);
}

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> ! {
    drop(handler);
    eprintln!("orbweave-platform: {UNSUPPORTED}");
    std::process::exit(1)
}

impl App {
    pub const SHOWS_WAITING_COLOR: bool = false;
    pub const KEEPS_HISTORY_WHEN_LEFT_EARLY: bool = false;

    pub fn set_waiting_color(&mut self, _id: WebViewId, _color: [u8; 3]) {}

    fn allocate(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub fn proxy(&self) -> Proxy {
        Proxy
    }

    pub fn quit(&mut self) {
        std::process::exit(0)
    }

    pub fn popup_menu(&mut self, _webview: WebViewId, _menu: Menu, _place: Option<(f64, f64)>) -> bool {
        false
    }

    pub fn set_color_mode(&mut self, _dark: Option<bool>) {}

    pub fn set_menu(&mut self, menus: Vec<Menu>) {
        drop(menus);
    }

    pub fn create_window(&mut self, options: WindowOptions) -> WindowId {
        drop(options);
        WindowId(self.allocate())
    }

    pub fn close_window(&mut self, _id: WindowId) {}

    pub fn window_size(&self, _id: WindowId) -> (f64, f64) {
        (0.0, 0.0)
    }

    pub fn set_window_title(&mut self, _id: WindowId, _title: &str) {}

    pub fn focus_window(&mut self, _id: WindowId) {}

    pub fn set_fullscreen(&mut self, _id: WindowId, _on: bool) {}

    pub fn start_window_drag(&mut self, _id: WindowId) {}

    pub fn create_host(&mut self, _width: f64, _height: f64) -> HostId {
        HostId(self.allocate())
    }

    pub fn create_webview(&mut self, options: WebViewOptions) -> WebViewId {
        drop(options);
        WebViewId(self.allocate())
    }

    pub fn destroy_webview(&mut self, _id: WebViewId) {}

    pub fn set_frame(&mut self, _id: WebViewId, _frame: Rect) {}

    pub fn slide_frame(&mut self, _id: WebViewId, _frame: Rect, _seconds: f64) {}

    pub fn set_visible(&mut self, _id: WebViewId, _visible: bool) {}

    pub fn reparent(&mut self, _id: WebViewId, _parent: Parent) {}

    pub fn raise(&mut self, _id: WebViewId) {}

    pub fn focus_webview(&mut self, _id: WebViewId) {}

    pub fn load_url(&mut self, _id: WebViewId, _url: &str) {}

    pub fn reload(&mut self, _id: WebViewId) {}

    pub fn stop(&mut self, _id: WebViewId) {}

    pub fn go_back(&mut self, _id: WebViewId) {}

    pub fn go_forward(&mut self, _id: WebViewId) {}

    pub fn set_zoom(&mut self, _id: WebViewId, _zoom: f64) {}

    pub fn set_muted(&mut self, _id: WebViewId, _muted: bool) {}

    pub fn url(&self, _id: WebViewId) -> Option<String> {
        None
    }

    pub fn title(&self, _id: WebViewId) -> Option<String> {
        None
    }

    pub fn can_go_back(&self, _id: WebViewId) -> bool {
        false
    }

    pub fn can_go_forward(&self, _id: WebViewId) -> bool {
        false
    }

    pub fn eval(&mut self, _id: WebViewId, _world: World, _js: &str, reply: Reply<String>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn eval_as_click(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        self.eval(id, world, js, reply);
    }

    pub fn post_to_chrome(&mut self, _id: WebViewId, _json: &str) {}

    pub fn snapshot(&mut self, _id: WebViewId, _rect: Option<Rect>, reply: Reply<Image>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn print_pdf(&mut self, _id: WebViewId, reply: Reply<Vec<u8>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn find(&mut self, _id: WebViewId, _text: &str, _backwards: bool, reply: Reply<bool>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn end_find(&mut self, _id: WebViewId) {}

    pub fn session_state(&self, _id: WebViewId) -> Option<Vec<u8>> {
        None
    }

    pub fn restore_session_state(&mut self, _id: WebViewId, _state: &[u8]) -> bool {
        false
    }

    pub fn cookies(&mut self, _store: Store, reply: Reply<Vec<Cookie>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn set_cookies(&mut self, _store: Store, cookies: Vec<Cookie>, reply: Reply<()>) {
        drop(cookies);
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn clear_store(&mut self, _store: Store, reply: Reply<()>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn native_click(&mut self, _id: WebViewId, _x: f64, _y: f64, _button: u8, _count: u8) {}

    pub fn native_key(&mut self, _id: WebViewId, _key: Key, _modifiers: Modifiers) {}

    pub fn native_text(&mut self, _id: WebViewId, _text: &str) {}

    pub fn native_scroll(&mut self, _id: WebViewId, _x: f64, _y: f64, _dx: f64, _dy: f64) {}

    pub fn suspend(&mut self, _id: WebViewId, reply: Reply<bool>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn resume(&mut self, _id: WebViewId) {}

    pub fn open_external(&mut self, _url: &str) {}

    pub fn reveal_path(&mut self, _path: &Path) {}

    pub fn clipboard_set(&mut self, _text: &str) {}

    pub fn clipboard_get(&self) -> Option<String> {
        None
    }
}
