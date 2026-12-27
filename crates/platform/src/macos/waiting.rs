use std::cell::Cell;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSAutoresizingMaskOptions, NSColor, NSRectFill, NSResponder,
    NSView,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSPoint, NSRect};
use objc2_web_kit::WKWebView;

use super::dispatch;
use super::strings::ns;
use crate::script::eval_body;
use crate::types::{WebViewId, World};

const PAGE_DRAWN: &str = include_str!("page_drawn.js");
const AFTER_LOAD: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(10);
const DARK: [u8; 3] = [17, 17, 19];
const LIGHT: [u8; 3] = [255; 3];

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveWaitingView"]
    #[ivars = Cell<Option<[u8; 3]>>]
    pub(crate) struct WaitingView;

    impl WaitingView {
        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, dirty: NSRect) {
            let [red, green, blue] = self.color().map(|part| f64::from(part) / 255.0);
            NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.0).set();
            NSRectFill(dirty);
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.setNeedsDisplay(true);
        }
    }
);

impl WaitingView {
    fn color(&self) -> [u8; 3] {
        self.ivars().get().unwrap_or_else(|| if self.is_dark() { DARK } else { LIGHT })
    }

    fn is_dark(&self) -> bool {
        let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
        self.effectiveAppearance()
            .bestMatchFromAppearancesWithNames(&names)
            .is_some_and(|name| name.isEqualToString(unsafe { NSAppearanceNameDarkAqua }))
    }
}

pub(crate) fn cover(mtm: MainThreadMarker, view: &WKWebView) {
    let this = WaitingView::alloc(mtm).set_ivars(Cell::new(None));
    let cover: Retained<WaitingView> = unsafe { msg_send![super(this), initWithFrame: view.bounds()] };
    cover.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    view.addSubview(&cover);
}

fn cover_of(view: &WKWebView) -> Option<Retained<WaitingView>> {
    view.subviews().iter().find_map(|child| child.downcast::<WaitingView>().ok())
}

pub(crate) fn uncover(view: &WKWebView) {
    if let Some(cover) = cover_of(view) {
        cover.removeFromSuperview();
    }
}

fn uncover_after(mtm: MainThreadMarker, view: &WKWebView, delay: Duration) {
    if let Some(cover) = cover_of(view) {
        dispatch::after(mtm, delay, move || cover.removeFromSuperview());
    }
}

pub(crate) fn finished(mtm: MainThreadMarker, view: &WKWebView) {
    uncover_after(mtm, view, AFTER_LOAD);
}

impl super::App {
    pub fn set_waiting_color(&mut self, id: WebViewId, color: [u8; 3]) {
        if let Some(cover) = self.entry(id).and_then(|entry| cover_of(&entry.view)) {
            cover.ivars().set(Some(color));
            cover.setNeedsDisplay(true);
        }
    }

    pub(crate) fn page_arrived(&mut self, id: WebViewId, blank: bool) {
        let Some(view) = self.web_view(id) else {
            return;
        };
        let Some(cover) = cover_of(&view) else {
            return;
        };
        if !blank {
            uncover_after(self.main_thread(), &view, LONGEST);
        }
        let drawn = RcBlock::new(move |_: *mut AnyObject, error: *mut NSError| {
            if error.is_null() {
                cover.removeFromSuperview();
            }
        });
        let world = self.content_world(World::Agent);
        unsafe {
            view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &ns(&eval_body(PAGE_DRAWN)),
                None,
                None,
                &world,
                Some(&drawn),
            );
        }
    }
}
