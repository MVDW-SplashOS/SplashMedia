//! The widget with the picture: mpv draws into a GtkGLArea.

use crate::mpv::Mpv;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::rc::Rc;

pub fn new(mpv: &Rc<Mpv>) -> gtk::GLArea {
    let area = gtk::GLArea::builder().hexpand(true).vexpand(true).auto_render(false).has_depth_buffer(false).build();
    let m = mpv.clone();
    area.connect_realize(move |a| {
        a.make_current();
        if let Some(e) = a.error() {
            return eprintln!("splash-media: no OpenGL: {e}");
        }
        find_delete_sync();
        // mpv's sharp scaling draws black or a grid on Mesa's CPU renderer
        // (virtual machines), and is slow there
        if ["llvmpipe", "softpipe", "swrast"].iter().any(|n| crate::mpv::renderer().contains(n)) {
            for o in ["scale", "cscale", "dscale"] {
                m.set(o, "bilinear");
            }
        }
        let weak = a.downgrade();
        let redraw = move || {
            if let Some(a) = weak.upgrade() {
                a.queue_render();
            }
        };
        if let Err(e) = m.start_drawing(wayland(&a.display()), redraw) {
            eprintln!("splash-media: mpv cannot draw: {e}");
        }
    });
    let m = mpv.clone();
    area.connect_unrealize(move |a| {
        a.make_current();
        m.stop_drawing();
    });
    let m = mpv.clone();
    area.connect_render(move |a, _| {
        let s = a.scale_factor();
        m.draw(a.width() * s, a.height() * s);
        glib::Propagation::Stop
    });
    area.connect_resize(|a, _, _| a.queue_render());
    area
}

/// GTK lets go of the last picture when the window closes, with whatever
/// OpenGL context is there. libepoxy looks a function up at its first call and
/// aborts the app without a context. Where GTK does not draw with OpenGL
/// itself (no GPU) that first call is that very one: make it now, for nothing.
fn find_delete_sync() {
    type Delete = unsafe extern "C" fn(*const libc::c_void);
    unsafe {
        let f = libc::dlsym(libc::RTLD_DEFAULT, c"epoxy_glDeleteSync".as_ptr()) as *const Option<Delete>;
        if let Some(Some(delete)) = f.as_ref() {
            delete(std::ptr::null());
        }
    }
}

/// The wl_display, null on X11.
fn wayland(display: &gdk::Display) -> glib::ffi::gpointer {
    if display.type_().name() != "GdkWaylandDisplay" {
        return std::ptr::null_mut();
    }
    type Get = unsafe extern "C" fn(*mut gdk::ffi::GdkDisplay) -> glib::ffi::gpointer;
    unsafe {
        let f = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_wayland_display_get_wl_display".as_ptr());
        if f.is_null() { f } else { std::mem::transmute::<*mut libc::c_void, Get>(f)(display.as_ptr()) }
    }
}
