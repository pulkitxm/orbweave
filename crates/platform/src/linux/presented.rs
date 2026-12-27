use std::cell::Cell;
use std::ffi::c_int;
use std::rc::Rc;

use super::ffi::{FALSE, Ptr, TRUE, connect, disconnect_data, g_object_ref, g_object_unref, gtk_widget_get_height, gtk_widget_get_width};
use super::ffi_page::{
    cairo_create, cairo_destroy, cairo_image_surface_create_for_data, cairo_surface_destroy, cairo_surface_flush, cairo_translate,
    gdk_paintable_snapshot, gsk_clip_node_get_child, gsk_container_node_get_child, gsk_container_node_get_n_children,
    gsk_debug_node_get_child, gsk_opacity_node_get_child, gsk_render_node_draw, gsk_render_node_get_bounds, gsk_render_node_get_node_type,
    gsk_render_node_unref, gsk_rounded_clip_node_get_child, gsk_transform_node_get_child, gtk_snapshot_free_to_node, gtk_snapshot_new,
    gtk_widget_add_tick_callback, gtk_widget_paintable_new,
};

const CONTAINER: c_int = 1;
const CAIRO: c_int = 2;
const COLOR: c_int = 3;
const BORDER: c_int = 9;
const TRANSFORM: c_int = 13;
const OPACITY: c_int = 14;
const CLIP: c_int = 17;
const ROUNDED_CLIP: c_int = 18;
const DEBUG: c_int = 24;
const FORMAT_ARGB32: c_int = 0;

struct Wait {
    widget: Ptr,
    job: Box<dyn Fn()>,
    over: Cell<bool>,
}

fn opaque_in_the_middle(node: Ptr) -> bool {
    let mut pixel = [0u8; 4];
    let mut bounds = [0f32; 4];
    unsafe {
        gsk_render_node_get_bounds(node, bounds.as_mut_ptr());
        let [left, top, width, height] = bounds.map(f64::from);
        let surface = cairo_image_surface_create_for_data(pixel.as_mut_ptr(), FORMAT_ARGB32, 1, 1, 4);
        let context = cairo_create(surface);
        cairo_translate(context, -(left + width / 2.0).floor(), -(top + height / 2.0).floor());
        gsk_render_node_draw(node, context);
        cairo_destroy(context);
        cairo_surface_flush(surface);
        cairo_surface_destroy(surface);
    }
    u32::from_ne_bytes(pixel) >> 24 == 255
}

fn has_picture(node: Ptr) -> bool {
    unsafe {
        match gsk_render_node_get_node_type(node) {
            COLOR | BORDER => false,
            CAIRO => opaque_in_the_middle(node),
            CONTAINER => (0..gsk_container_node_get_n_children(node)).any(|at| has_picture(gsk_container_node_get_child(node, at))),
            TRANSFORM => has_picture(gsk_transform_node_get_child(node)),
            OPACITY => has_picture(gsk_opacity_node_get_child(node)),
            CLIP => has_picture(gsk_clip_node_get_child(node)),
            ROUNDED_CLIP => has_picture(gsk_rounded_clip_node_get_child(node)),
            DEBUG => has_picture(gsk_debug_node_get_child(node)),
            _ => true,
        }
    }
}

fn shows_picture(widget: Ptr) -> bool {
    unsafe {
        let paintable = gtk_widget_paintable_new(widget);
        let snapshot = gtk_snapshot_new();
        gdk_paintable_snapshot(paintable, snapshot, f64::from(gtk_widget_get_width(widget)), f64::from(gtk_widget_get_height(widget)));
        g_object_unref(paintable);
        let node = gtk_snapshot_free_to_node(snapshot);
        if node.is_null() {
            return false;
        }
        let found = has_picture(node);
        gsk_render_node_unref(node);
        found
    }
}

unsafe extern "C" fn on_painted(clock: Ptr, data: Ptr) {
    disconnect_data(clock, data);
    let wait = unsafe { Rc::from_raw(data.cast::<Wait>()) };
    if !wait.over.get() && shows_picture(wait.widget) {
        wait.over.set(true);
        (wait.job)();
    }
    unsafe { g_object_unref(wait.widget) };
}

unsafe extern "C" fn on_tick(widget: Ptr, clock: Ptr, data: Ptr) -> c_int {
    let wait = unsafe { &*data.cast::<Rc<Wait>>() };
    if wait.over.get() {
        return FALSE;
    }
    unsafe { g_object_ref(widget) };
    connect(clock, c"after-paint", on_painted as Ptr, Rc::into_raw(wait.clone()).cast_mut().cast());
    TRUE
}

unsafe extern "C" fn free_wait(data: Ptr) {
    drop(unsafe { Box::from_raw(data.cast::<Rc<Wait>>()) });
}

pub(crate) fn once_presented(widget: Ptr, job: impl Fn() + 'static) {
    let wait = Rc::new(Wait { widget, job: Box::new(job), over: Cell::new(false) });
    let data = Box::into_raw(Box::new(wait)).cast();
    unsafe { gtk_widget_add_tick_callback(widget, on_tick, data, free_wait) };
}
