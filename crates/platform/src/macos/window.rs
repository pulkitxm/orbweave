use std::ffi::c_void;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSScreen, NSWindow, NSWindowAnimationBehavior, NSWindowButton, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowSharingType, NSWindowStyleMask, NSWindowTabbingMode, NSWindowTitleVisibility,
};
use objc2_foundation::{
    NSDictionary, NSKeyValueChangeKey, NSKeyValueObservingOptions, NSNotification, NSObject, NSObjectNSKeyValueObserverRegistration,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use super::strings::ns;
use super::views::FlippedView;
use super::{input, runtime};
use crate::types::{Event, Rect, WindowId, WindowOptions};

pub(crate) const HOST_ORIGIN: f64 = -30000.0;
const FIRST_RESPONDER: &str = "firstResponder";
const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
const BUTTONS_CENTER: f64 = 20.0;

pub(crate) struct WindowDelegateIvars {
    id: WindowId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveWindowDelegate"]
    #[ivars = WindowDelegateIvars]
    pub(crate) struct WindowDelegate;

    unsafe impl NSObjectProtocol for WindowDelegate {}

    impl WindowDelegate {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            let id = self.ivars().id;
            if !input::borrows_keyboard() {
                runtime::schedule(move |app| app.keyboard_moved(id));
            }
        }
    }

    unsafe impl NSWindowDelegate for WindowDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: &NSWindow) -> bool {
            runtime::emit(Event::WindowCloseRequested(self.ivars().id));
            false
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, notification: &NSNotification) {
            if let Some(window) = notification_window(notification) {
                center_buttons(&window);
                let (width, height) = content_size(&window);
                runtime::emit(Event::WindowResized { window: self.ivars().id, width, height });
            }
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _notification: &NSNotification) {
            runtime::emit(Event::WindowFocusChanged { window: self.ivars().id, focused: true });
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            runtime::emit(Event::WindowFocusChanged { window: self.ivars().id, focused: false });
        }
    }
);

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveHiddenWindow"]
    pub(crate) struct HiddenWindow;

    impl HiddenWindow {
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain_frame_rect(&self, frame: NSRect, _screen: Option<&NSScreen>) -> NSRect {
            frame
        }
    }
);

impl WindowDelegate {
    fn new(mtm: MainThreadMarker, id: WindowId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WindowDelegateIvars { id });
        unsafe { msg_send![super(this), init] }
    }

    fn attach(&self, window: &NSWindow) {
        unsafe {
            window.addObserver_forKeyPath_options_context(self, &ns(FIRST_RESPONDER), NSKeyValueObservingOptions::New, ptr::null_mut());
        }
    }

    pub(crate) fn detach(&self, window: &NSWindow) {
        unsafe { window.removeObserver_forKeyPath(self, &ns(FIRST_RESPONDER)) };
    }
}

fn notification_window(notification: &NSNotification) -> Option<Retained<NSWindow>> {
    notification.object().and_then(|object| object.downcast::<NSWindow>().ok())
}

pub(crate) fn content_size(window: &NSWindow) -> (f64, f64) {
    window
        .contentView()
        .map(|view| {
            let size = view.frame().size;
            (size.width, size.height)
        })
        .unwrap_or((0.0, 0.0))
}

pub(crate) fn primary_screen_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map(|screen| screen.frame().size.height).unwrap_or(0.0)
}

fn screen_rect(mtm: MainThreadMarker, frame: Rect) -> NSRect {
    let top = primary_screen_height(mtm);
    NSRect::new(NSPoint::new(frame.x, top - frame.y - frame.height), NSSize::new(frame.width, frame.height))
}

pub(crate) struct WindowParts {
    pub window: Retained<NSWindow>,
    pub content: Retained<FlippedView>,
    pub buttons: Vec<(Retained<NSButton>, f64)>,
    pub delegate: Retained<WindowDelegate>,
}

pub(crate) fn build_window(mtm: MainThreadMarker, id: WindowId, options: &WindowOptions) -> WindowParts {
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    let hidden = crate::hidden::is_hidden();
    let rect = match options.frame {
        Some(frame) if hidden => NSRect::new(NSPoint::new(HOST_ORIGIN, HOST_ORIGIN), NSSize::new(frame.width, frame.height)),
        Some(frame) => screen_rect(mtm, frame),
        None if hidden => NSRect::new(NSPoint::new(HOST_ORIGIN, HOST_ORIGIN), NSSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1)),
        None => NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1)),
    };
    let window: Retained<NSWindow> = if hidden {
        let window: Retained<HiddenWindow> = unsafe {
            msg_send![HiddenWindow::alloc(mtm), initWithContentRect: rect, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        Retained::into_super(window)
    } else {
        unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect, style, NSBackingStoreType::Buffered, false)
        }
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTabbingMode(NSWindowTabbingMode::Disallowed);
    window.setTitle(&ns(&options.title));
    window.setContentMinSize(NSSize::new(options.min_size.0, options.min_size.1));
    let content = FlippedView::new(mtm, NSRect::new(NSPoint::new(0.0, 0.0), rect.size));
    window.setContentView(Some(&content));
    let delegate = WindowDelegate::new(mtm, id);
    window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    delegate.attach(&window);
    if hidden {
        window.setExcludedFromWindowsMenu(true);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle | NSWindowCollectionBehavior::Stationary,
        );
        window.orderBack(None);
        window.setFrameOrigin(NSPoint::new(HOST_ORIGIN, HOST_ORIGIN));
    } else {
        if options.frame.is_none() {
            window.center();
        }
        window.makeKeyAndOrderFront(None);
    }
    center_buttons(&window);
    let buttons = standard_buttons(&window)
        .map(|button| {
            let x = button.frame().origin.x;
            (button, x)
        })
        .collect();
    WindowParts { window, content, buttons, delegate }
}

fn standard_buttons(window: &NSWindow) -> impl Iterator<Item = Retained<NSButton>> {
    [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton]
        .into_iter()
        .filter_map(|kind| window.standardWindowButton(kind))
}

pub(crate) fn center_buttons(window: &NSWindow) {
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    for button in standard_buttons(window) {
        let Some(bar) = (unsafe { button.superview() }) else { continue };
        let frame = button.frame();
        let from_top = BUTTONS_CENTER - frame.size.height / 2.0;
        let y = if bar.isFlipped() { from_top } else { bar.bounds().size.height - from_top - frame.size.height };
        button.setFrameOrigin(NSPoint::new(frame.origin.x, y));
    }
}

pub(crate) struct HostParts {
    pub _window: Retained<NSWindow>,
    pub content: Retained<FlippedView>,
}

pub(crate) fn build_host(mtm: MainThreadMarker, width: f64, height: f64) -> HostParts {
    let rect = NSRect::new(NSPoint::new(HOST_ORIGIN, HOST_ORIGIN), NSSize::new(width, height));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setIgnoresMouseEvents(true);
    window.setHasShadow(false);
    window.setExcludedFromWindowsMenu(true);
    window.setSharingType(NSWindowSharingType::None);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle | NSWindowCollectionBehavior::Stationary,
    );
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    let content = FlippedView::new(mtm, NSRect::new(NSPoint::new(0.0, 0.0), rect.size));
    window.setContentView(Some(&content));
    window.setFrameOrigin(NSPoint::new(HOST_ORIGIN, HOST_ORIGIN));
    window.orderBack(None);
    HostParts { _window: window, content }
}
