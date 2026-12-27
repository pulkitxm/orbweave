use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use super::asked;
use super::browse;
use super::capture;
use super::cookies;
use super::desktop;
use super::dispatch::{self, Pending, Proxy};
use super::download;
use super::ffi::{
    AsyncReady, FALSE, GError, Ptr, borrowed, bytes_vec, cstring, g_bytes_new, g_bytes_unref, g_main_loop_quit, g_object_unref,
    gdk_display_get_default, gdk_display_get_default_seat, gdk_seat_get_pointer, gdk_surface_get_device_position, gdk_toplevel_begin_move,
    gtk_native_get_surface, gtk_widget_get_native, gtk_widget_get_parent, gtk_widget_insert_before, gtk_widget_queue_allocate,
    gtk_widget_remove_controller, gtk_widget_set_visible, gtk_window_fullscreen, gtk_window_get_focus, gtk_window_present,
    gtk_window_set_title, gtk_window_unfullscreen, jsc_value_to_string, owned, take_error, webkit_back_forward_list_get_back_item,
    webkit_back_forward_list_get_current_item, webkit_back_forward_list_get_forward_item, webkit_cookie_manager_set_persistent_storage,
    webkit_find_controller_search_finish, webkit_network_session_get_cookie_manager, webkit_network_session_get_website_data_manager,
    webkit_network_session_new, webkit_network_session_new_ephemeral, webkit_web_view_call_async_javascript_function,
    webkit_web_view_call_async_javascript_function_finish, webkit_web_view_can_go_back, webkit_web_view_can_go_forward,
    webkit_web_view_evaluate_javascript, webkit_web_view_execute_editing_command, webkit_web_view_get_back_forward_list,
    webkit_web_view_get_session_state, webkit_web_view_get_title, webkit_web_view_get_uri, webkit_web_view_reload,
    webkit_web_view_restore_session_state, webkit_web_view_session_state_new, webkit_web_view_session_state_serialize,
    webkit_web_view_session_state_unref, webkit_web_view_set_is_muted, webkit_web_view_set_zoom_level, webkit_web_view_stop_loading,
};
use super::input;
use super::layout;
use super::menu::{self, Choice};
use super::navigation::current_url;
use super::private::private_dir;
use super::registry;
use super::runtime;
use super::webview::{self, Build, WebViewEntry, load_address, open_address, world_name, world_ptr};
use super::window::{self, HostMode, HostParts, WindowParts};
use crate::script::{chrome_receive, eval_body};
use crate::types::{
    Cookie, Corners, Event, HostId, Image, Key, Menu, Modifiers, Parent, Rect, Reply, Store, WebViewId, WebViewOptions, WindowId,
    WindowOptions, World,
};
use crate::uuid::uuid_string;

const EVAL_TIMEOUT: Duration = Duration::from_secs(30);
const PRIMARY_BUTTON: i32 = 1;
const COOKIE_FILE: &str = "cookies.sqlite";
const COOKIES_IN_SQLITE: i32 = 1;

pub struct App {
    next_id: u32,
    main_loop: Ptr,
    pub(crate) windows: HashMap<WindowId, WindowParts>,
    hosts: HashMap<HostId, HostParts>,
    webviews: HashMap<WebViewId, WebViewEntry>,
    sessions: HashMap<Store, Ptr>,
    menus: Vec<Menu>,
}

pub(crate) fn call_function(view: Ptr, world: World, body: &str, done: AsyncReady, data: Ptr) {
    let body = cstring(body);
    let world = world_name(world);
    let null = std::ptr::null_mut();
    unsafe {
        webkit_web_view_call_async_javascript_function(
            view,
            body.as_ptr(),
            -1,
            null,
            world_ptr(&world),
            std::ptr::null(),
            null,
            Some(done),
            data,
        );
    }
}

pub(crate) fn function_answer(view: Ptr, result: Ptr) -> Result<String, String> {
    let mut error: *mut GError = std::ptr::null_mut();
    let value = unsafe { webkit_web_view_call_async_javascript_function_finish(view, result, &mut error) };
    if value.is_null() {
        return Err(take_error(error));
    }
    let text = owned(unsafe { jsc_value_to_string(value) }).unwrap_or_else(|| "null".to_string());
    unsafe { g_object_unref(value) };
    Ok(text)
}

unsafe extern "C" fn on_evaluated(source: Ptr, result: Ptr, data: Ptr) {
    let pending = unsafe { Pending::<String>::from_raw(data) };
    pending.settle(function_answer(source, result));
}

pub(crate) fn session_directories(store: [u8; 16]) -> (std::path::PathBuf, std::path::PathBuf) {
    let root = orbweave_sys::paths::data_dir().join("webkit").join(uuid_string(store).to_ascii_lowercase());
    (root.join("data"), root.join("cache"))
}

fn hosted_page_changed(parent: Parent) {
    if matches!(parent, Parent::Host(_)) {
        runtime::reuse_memory_until_quiet();
    }
}

impl App {
    pub const LAYERS_CHROME: bool = true;
    pub const SHOWS_WAITING_COLOR: bool = true;
    pub const KEEPS_HISTORY_WHEN_LEFT_EARLY: bool = true;

    pub(crate) fn new(main_loop: Ptr) -> Self {
        Self {
            next_id: 0,
            main_loop,
            windows: HashMap::new(),
            hosts: HashMap::new(),
            webviews: HashMap::new(),
            sessions: HashMap::new(),
            menus: Vec::new(),
        }
    }

    fn allocate(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) fn session(&mut self, store: Store) -> Ptr {
        *self.sessions.entry(store).or_insert_with(|| {
            let session = match store {
                Store::Persistent(bytes) => {
                    let (data, cache) = session_directories(bytes);
                    if let Some(root) = data.parent() {
                        let _ = private_dir(root).and_then(|()| private_dir(&data));
                    }
                    let jar = cstring(&data.join(COOKIE_FILE).to_string_lossy());
                    let (data, cache) = (cstring(&data.to_string_lossy()), cstring(&cache.to_string_lossy()));
                    unsafe {
                        let session = webkit_network_session_new(data.as_ptr(), cache.as_ptr());
                        let manager = webkit_network_session_get_cookie_manager(session);
                        webkit_cookie_manager_set_persistent_storage(manager, jar.as_ptr(), COOKIES_IN_SQLITE);
                        session
                    }
                }
                Store::Ephemeral(_) => unsafe { webkit_network_session_new_ephemeral() },
            };
            download::connect_session(session);
            super::test_network::apply(session);
            session
        })
    }

    fn container(&self, parent: Parent) -> Option<Ptr> {
        match parent {
            Parent::Window(id) => self.windows.get(&id).map(|parts| parts.content),
            Parent::Host(id) => self.hosts.get(&id).map(|parts| parts.content),
        }
    }

    fn refresh(&self, parent: Parent) {
        if let Parent::Host(id) = parent
            && let Some(host) = self.hosts.get(&id)
        {
            host.refresh();
        }
    }

    pub(crate) fn other_views(&self, id: WebViewId) -> impl Iterator<Item = (WebViewId, Ptr)> + '_ {
        self.webviews.iter().filter(move |(other, _)| **other != id).map(|(other, entry)| (*other, entry.view))
    }

    pub(crate) fn view(&self, id: WebViewId) -> Option<Ptr> {
        self.webviews.get(&id).map(|entry| entry.view)
    }

    fn run_script(&self, id: WebViewId, world: World, script: &str) {
        let Some(view) = self.view(id) else {
            return;
        };
        let script = cstring(script);
        let world = world_name(world);
        let null = std::ptr::null_mut();
        unsafe { webkit_web_view_evaluate_javascript(view, script.as_ptr(), -1, world_ptr(&world), std::ptr::null(), null, None, null) };
    }

    pub fn proxy(&self) -> Proxy {
        Proxy::new()
    }

    pub fn quit(&mut self) {
        browse::dismiss_all();
        unsafe { g_main_loop_quit(self.main_loop) };
    }

    pub fn popup_menu(&mut self, webview: WebViewId, menu: Menu, place: Option<(f64, f64)>) -> bool {
        match self.webviews.get(&webview) {
            Some(entry) if matches!(entry.parent, Parent::Window(_)) => menu::popup(webview, entry.view, &menu, place),
            _ => false,
        }
    }

    pub(crate) fn perform_choice(&mut self, webview: WebViewId, choice: Choice) {
        match (choice, self.view(webview)) {
            (Choice::Command(id), _) => runtime::emit(Event::MenuCommand(id)),
            (Choice::Edit(command), Some(view)) => {
                let command = cstring(command);
                unsafe { webkit_web_view_execute_editing_command(view, command.as_ptr()) };
            }
            (Choice::Standard(standard), Some(view)) => menu::perform_standard(unsafe { gtk_widget_get_native(view) }, standard),
            (_, None) => {}
        }
    }

    pub fn set_menu(&mut self, menus: Vec<Menu>) {
        self.menus = menus;
        for parts in self.windows.values_mut() {
            for old in parts.shortcuts.take().into_iter().flatten() {
                unsafe { gtk_widget_remove_controller(parts.window, old) };
            }
            parts.shortcuts = Some(menu::install(parts.window, &self.menus));
        }
    }

    pub fn create_window(&mut self, options: WindowOptions) -> WindowId {
        let id = WindowId(self.allocate());
        let mut parts = window::build_window(id, &options);
        parts.shortcuts = Some(menu::install(parts.window, &self.menus));
        self.windows.insert(id, parts);
        self.dock_hosts();
        id
    }

    fn stage(&self) -> Option<(WindowId, Ptr)> {
        self.windows.iter().min_by_key(|(id, _)| **id).map(|(id, parts)| (*id, parts.content))
    }

    fn dock_hosts(&mut self) {
        let Some((window, stage)) = self.stage() else {
            return;
        };
        for host in self.hosts.values_mut() {
            host.dock(window, stage);
        }
    }

    pub fn close_window(&mut self, id: WindowId) {
        let children: Vec<WebViewId> =
            self.webviews.iter().filter(|(_, entry)| entry.parent == Parent::Window(id)).map(|(child, _)| *child).collect();
        for child in children {
            self.destroy_webview(child);
        }
        for host in self.hosts.values_mut() {
            if host.mode == HostMode::Docked(id) {
                host.undock();
            }
        }
        if let Some(parts) = self.windows.remove(&id) {
            parts.destroy(id);
        }
        self.dock_hosts();
    }

    pub fn window_size(&self, id: WindowId) -> (f64, f64) {
        self.windows.get(&id).map(WindowParts::content_size).unwrap_or((0.0, 0.0))
    }

    pub fn set_window_title(&mut self, id: WindowId, title: &str) {
        if let Some(parts) = self.windows.get(&id) {
            let title = cstring(title);
            unsafe { gtk_window_set_title(parts.window, title.as_ptr()) };
        }
    }

    pub fn focus_window(&mut self, id: WindowId) {
        if let Some(parts) = self.windows.get(&id) {
            unsafe { gtk_window_present(parts.window) };
        }
    }

    pub fn set_fullscreen(&mut self, id: WindowId, on: bool) {
        if let Some(parts) = self.windows.get(&id) {
            unsafe {
                if on {
                    gtk_window_fullscreen(parts.window);
                } else {
                    gtk_window_unfullscreen(parts.window);
                }
            }
        }
    }

    pub fn start_window_drag(&mut self, id: WindowId) {
        let Some(parts) = self.windows.get(&id) else {
            return;
        };
        unsafe {
            let surface = gtk_native_get_surface(parts.window);
            let display = gdk_display_get_default();
            if surface.is_null() || display.is_null() {
                return;
            }
            let seat = gdk_display_get_default_seat(display);
            let device = if seat.is_null() { seat } else { gdk_seat_get_pointer(seat) };
            if device.is_null() {
                return;
            }
            let (mut x, mut y, mut mask) = (0.0, 0.0, 0);
            gdk_surface_get_device_position(surface, device, &mut x, &mut y, &mut mask);
            gdk_toplevel_begin_move(surface, device, PRIMARY_BUTTON, x, y, 0);
        }
    }

    pub fn create_host(&mut self, width: f64, height: f64) -> HostId {
        let id = HostId(self.allocate());
        self.hosts.insert(id, window::build_host(width, height));
        self.dock_hosts();
        id
    }

    pub fn create_webview(&mut self, options: WebViewOptions) -> WebViewId {
        let id = WebViewId(self.allocate());
        let Some(container) = self.container(options.parent) else {
            runtime::emit(Event::LoadFailed { webview: id, url: String::new(), error: "unknown parent window or host".to_string() });
            return id;
        };
        let session = self.session(options.store);
        let (entry, loaded) = webview::build(Build { id, options: &options, session, container });
        self.webviews.insert(id, entry);
        if let Some(state) = &options.session
            && !self.restore_session_state(id, state)
            && let Some(view) = self.view(id)
        {
            load_address(view, &webview::content_address(&options.content));
        }
        self.refresh(options.parent);
        hosted_page_changed(options.parent);
        if !loaded && let crate::types::Content::Url(url) = &options.content {
            runtime::emit(Event::LoadFailed { webview: id, url: url.clone(), error: "invalid URL".to_string() });
        }
        id
    }

    pub fn destroy_webview(&mut self, id: WebViewId) {
        menu::dismiss(id);
        browse::dismiss_page(id);
        if let Some(entry) = self.webviews.remove(&id) {
            let parent = entry.parent;
            entry.teardown(id);
            self.refresh(parent);
            hosted_page_changed(parent);
        }
    }

    pub fn slide_frame(&mut self, id: WebViewId, frame: Rect, _seconds: f64) {
        self.set_frame(id, frame);
    }

    pub fn set_frame(&mut self, id: WebViewId, frame: Rect) {
        if let Some(entry) = self.webviews.get(&id) {
            layout::set_frame(entry.view, frame);
            self.refresh(entry.parent);
        }
    }

    pub fn set_window_buttons(&mut self, _id: WindowId, _offset: Option<f64>) {}

    pub fn set_corner_radius(&mut self, id: WebViewId, radius: f64, corners: Corners) {
        if let Some(entry) = self.webviews.get(&id) {
            let parked = matches!(entry.parent, Parent::Host(_));
            layout::set_corner_radius(entry.view, if parked { 0.0 } else { radius }, corners);
        }
    }

    pub fn set_visible(&mut self, id: WebViewId, visible: bool) {
        if !visible {
            menu::dismiss(id);
        }
        if let Some(entry) = self.webviews.get(&id) {
            unsafe { gtk_widget_set_visible(entry.view, i32::from(visible)) };
            self.refresh(entry.parent);
        }
    }

    pub fn reparent(&mut self, id: WebViewId, parent: Parent) {
        let Some(target) = self.container(parent) else {
            return;
        };
        let Some(entry) = self.webviews.get_mut(&id) else {
            return;
        };
        if entry.parent == parent {
            return;
        }
        let previous = entry.parent;
        menu::dismiss(id);
        webview::move_to(entry.view, target);
        entry.parent = parent;
        if matches!(parent, Parent::Host(_)) {
            layout::set_corner_radius(entry.view, 0.0, Corners::All);
        } else {
            layout::set_painted(entry.view, true);
        }
        registry::set_hosted(id, matches!(parent, Parent::Host(_)));
        unsafe { gtk_widget_queue_allocate(target) };
        self.refresh(previous);
        self.refresh(parent);
    }

    pub fn raise(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id) {
            let parent = unsafe { gtk_widget_get_parent(view) };
            if !parent.is_null() {
                unsafe { gtk_widget_insert_before(view, parent, std::ptr::null_mut()) };
            }
        }
    }

    pub fn focus_webview(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id) {
            window::focus(view);
        }
    }

    pub fn has_keyboard(&self, id: WebViewId) -> bool {
        self.view(id).is_some_and(|view| unsafe { gtk_window_get_focus(gtk_widget_get_native(view)) } == view)
    }

    pub fn last_page(&self, window: WindowId) -> Option<WebViewId> {
        window::last_page(window)
    }

    pub fn load_url(&mut self, id: WebViewId, url: &str) {
        let Some(view) = self.view(id) else {
            return;
        };
        if !registry::hold_until_failure_shows(id, url) {
            open_address(view, id, url);
        }
    }

    pub fn reload(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id)
            && !registry::hold_until_failure_shows(id, &current_url(view))
        {
            asked::reload(view, webkit_web_view_reload);
        }
    }

    pub fn stop(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id) {
            registry::take_held_address(id);
            asked::forget(id);
            unsafe { webkit_web_view_stop_loading(view) };
        }
    }

    pub fn go_back(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id) {
            asked::go_to(view, unsafe { webkit_back_forward_list_get_back_item(webkit_web_view_get_back_forward_list(view)) });
        }
    }

    pub fn go_forward(&mut self, id: WebViewId) {
        if let Some(view) = self.view(id) {
            asked::go_to(view, unsafe { webkit_back_forward_list_get_forward_item(webkit_web_view_get_back_forward_list(view)) });
        }
    }

    pub fn set_zoom(&mut self, id: WebViewId, zoom: f64) {
        if let Some(view) = self.view(id) {
            unsafe { webkit_web_view_set_zoom_level(view, zoom) };
        }
    }

    pub fn set_muted(&mut self, id: WebViewId, muted: bool) {
        if let Some(view) = self.view(id) {
            unsafe { webkit_web_view_set_is_muted(view, i32::from(muted)) };
        }
    }

    pub fn url(&self, id: WebViewId) -> Option<String> {
        let url = borrowed(unsafe { webkit_web_view_get_uri(self.view(id)?) });
        (!url.is_empty()).then_some(url)
    }

    pub fn title(&self, id: WebViewId) -> Option<String> {
        let title = unsafe { webkit_web_view_get_title(self.view(id)?) };
        (!title.is_null()).then(|| borrowed(title))
    }

    pub fn can_go_back(&self, id: WebViewId) -> bool {
        self.view(id).is_some_and(|view| unsafe { webkit_web_view_can_go_back(view) } != FALSE)
    }

    pub fn can_go_forward(&self, id: WebViewId) -> bool {
        self.view(id).is_some_and(|view| unsafe { webkit_web_view_can_go_forward(view) } != FALSE)
    }

    pub fn eval(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        let Some(view) = self.view(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        if registry::failure_page(id) != registry::FailurePage::None {
            let js = js.to_owned();
            registry::hold_script(id, Box::new(move |app| app.eval(id, world, &js, reply)));
            return;
        }
        call_function(view, world, &eval_body(js), on_evaluated, Pending::new(reply, EVAL_TIMEOUT).into_raw());
    }

    pub fn eval_as_click(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>) {
        self.eval(id, world, js, reply);
    }

    pub fn post_to_chrome(&mut self, id: WebViewId, json: &str) {
        if self.webviews.get(&id).is_some_and(|entry| entry.chrome) {
            self.run_script(id, World::Page, &chrome_receive(json));
        }
    }

    pub fn snapshot(&mut self, id: WebViewId, rect: Option<Rect>, reply: Reply<Image>) {
        match self.view(id) {
            Some(view) => capture::snapshot(view, rect, reply),
            None => dispatch::fail_later(reply, "unknown web view"),
        }
    }

    pub fn print_pdf(&mut self, id: WebViewId, reply: Reply<Vec<u8>>) {
        match self.view(id) {
            Some(view) => capture::pdf(view, reply),
            None => dispatch::fail_later(reply, "unknown web view"),
        }
    }

    pub fn find(&mut self, id: WebViewId, text: &str, backwards: bool, reply: Reply<bool>) {
        match self.webviews.get(&id) {
            Some(entry) => capture::find(id, entry.find, text, backwards, reply),
            None => dispatch::fail_later(reply, "unknown web view"),
        }
    }

    pub fn end_find(&mut self, id: WebViewId) {
        if let Some(entry) = self.webviews.get(&id) {
            registry::forget_find(id);
            unsafe { webkit_find_controller_search_finish(entry.find) };
        }
    }

    pub fn session_state(&self, id: WebViewId) -> Option<Vec<u8>> {
        let view = self.view(id)?;
        let state = unsafe { webkit_web_view_get_session_state(view) };
        if state.is_null() {
            return None;
        }
        let bytes = unsafe { webkit_web_view_session_state_serialize(state) };
        let data = bytes_vec(bytes);
        unsafe {
            if !bytes.is_null() {
                g_bytes_unref(bytes);
            }
            webkit_web_view_session_state_unref(state);
        }
        (!data.is_empty()).then_some(data)
    }

    pub fn restore_session_state(&mut self, id: WebViewId, state: &[u8]) -> bool {
        let Some(view) = self.view(id) else {
            return false;
        };
        let bytes = unsafe { g_bytes_new(state.as_ptr().cast(), state.len()) };
        let session = unsafe { webkit_web_view_session_state_new(bytes) };
        unsafe { g_bytes_unref(bytes) };
        if session.is_null() {
            return false;
        }
        unsafe {
            webkit_web_view_restore_session_state(view, session);
            webkit_web_view_session_state_unref(session);
            let item = webkit_back_forward_list_get_current_item(webkit_web_view_get_back_forward_list(view));
            asked::go_to(view, item);
        }
        true
    }

    pub fn cookies(&mut self, store: Store, reply: Reply<Vec<Cookie>>) {
        let session = self.session(store);
        cookies::read(unsafe { webkit_network_session_get_cookie_manager(session) }, reply);
    }

    pub fn set_cookies(&mut self, store: Store, cookies: Vec<Cookie>, reply: Reply<()>) {
        let session = self.session(store);
        cookies::write(unsafe { webkit_network_session_get_cookie_manager(session) }, &cookies, reply);
    }

    pub fn clear_store(&mut self, store: Store, reply: Reply<()>) {
        let session = self.session(store);
        cookies::clear(unsafe { webkit_network_session_get_website_data_manager(session) }, reply);
    }

    pub fn native_click(&mut self, id: WebViewId, x: f64, y: f64, button: u8, count: u8) {
        self.run_script(id, World::Agent, &input::click_script(x, y, button, count));
    }

    pub fn native_key(&mut self, id: WebViewId, key: Key, modifiers: Modifiers) {
        if let Some(command) = input::editing_command(key, modifiers)
            && let Some(view) = self.view(id)
        {
            let command = cstring(command);
            unsafe { webkit_web_view_execute_editing_command(view, command.as_ptr()) };
            return;
        }
        if let Some(script) = input::key_script(key, modifiers) {
            self.run_script(id, World::Agent, &script);
        }
    }

    pub fn native_text(&mut self, id: WebViewId, text: &str) {
        self.run_script(id, World::Agent, &input::text_script(text));
    }

    pub fn native_scroll(&mut self, id: WebViewId, x: f64, y: f64, dx: f64, dy: f64) {
        self.run_script(id, World::Agent, &input::scroll_script(x, y, dx, dy));
    }

    pub fn suspend(&mut self, id: WebViewId, reply: Reply<bool>) {
        if self.webviews.contains_key(&id) {
            runtime::schedule(move |app| reply(app, Ok(false)));
        } else {
            dispatch::fail_later(reply, "unknown web view");
        }
    }

    pub fn resume(&mut self, _id: WebViewId) {}

    pub fn open_external(&mut self, url: &str) {
        desktop::open_external(url);
    }

    pub fn reveal_path(&mut self, path: &Path) {
        desktop::reveal_path(path);
    }

    pub fn clipboard_set(&mut self, text: &str) {
        desktop::clipboard_set(text);
    }

    pub fn clipboard_get(&self) -> Option<String> {
        desktop::clipboard_get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistent_sessions_live_under_the_data_directory() {
        let (data, cache) = session_directories([0xab; 16]);
        assert!(data.ends_with("webkit/abababab-abab-abab-abab-abababababab/data"));
        assert!(cache.ends_with("webkit/abababab-abab-abab-abab-abababababab/cache"));
    }
}
