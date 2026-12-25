//! The text of a video that is paused: selected by dragging over it, as in a
//! picture. The frame is read once it is looked at for a moment; what it says
//! is kept with the file, for the next time and for a search.

use crate::access::Access;
use crate::image::Turn;
use crate::lens;
use crate::mpv::Frame;
use crate::player::Player;
use crate::text::{self, Spot, Text};
use crate::viewer::{self, Canvas};
use adw::subclass::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

/// How long it stands still before it is read: going on frame by frame, or
/// along the seek bar, is not looking at one.
const LOOK: Duration = Duration::from_millis(250);

pub struct Still {
    pub canvas: Canvas,
    pub bar: gtk::Revealer,
    buttons: [gtk::Button; 3],
    player: RefCell<Weak<Player>>,
    /// what is read, or was: the video and the moment
    at: RefCell<Option<(String, f64)>>,
    look: RefCell<Option<glib::SourceId>>,
    /// false: nobody looks at it any longer
    wanted: RefCell<Arc<AtomicBool>>,
    /// one click on text plays on, unless a second one comes
    play: RefCell<Option<glib::SourceId>>,
    /// text was selected when this press began
    had: Cell<bool>,
}

fn stop(t: &RefCell<Option<glib::SourceId>>) {
    if let Some(t) = t.take() {
        t.remove();
    }
}

/// Red first, and nothing between the rows.
fn rows(f: &Frame) -> Vec<u8> {
    f.pixels.chunks(f.stride).take(f.height).flat_map(|r| r[..f.width * 4].chunks_exact(4)).flat_map(|p| [p[2], p[1], p[0], 255]).collect()
}

/// The size mpv gives a picture, whose pixels can be wider than they are high
/// (`par`): one of the two sides grows.
fn size(w: f64, h: f64, par: f64) -> (f64, f64) {
    if par >= 1.0 { ((w * par).round(), h) } else { (w, (h / par).round()) }
}

impl Still {
    pub fn new() -> Rc<Still> {
        let (bar, buttons) = viewer::text_bar();
        bar.set_valign(gtk::Align::End);
        Rc::new(Still { canvas: Canvas::glass(), bar, buttons, player: RefCell::default(), at: RefCell::default(), look: RefCell::default(), wanted: RefCell::default(), play: RefCell::default(), had: Cell::new(false) })
    }

    /// Something else may be shown now, or it plays.
    pub fn changed(self: &Rc<Self>) {
        let Some(p) = self.player.borrow().upgrade() else { return };
        let at = {
            let n = p.now.borrow();
            // (`at`: not where it is about to go)
            (!n.playing && n.video && !n.uri.is_empty() && p.area.is_mapped() && text::available()).then(|| (n.uri.clone(), p.mpv.number("time-pos")))
        };
        if at.is_some() && *self.at.borrow() == at {
            return;
        }
        self.forget();
        if at.is_none() {
            return;
        }
        self.at.replace(at);
        let me = Rc::downgrade(self);
        self.look.replace(Some(glib::timeout_add_local_once(LOOK, move || {
            if let Some(s) = me.upgrade() {
                s.look.replace(None);
                s.read(p);
            }
        })));
    }

    fn forget(&self) {
        stop(&self.look);
        stop(&self.play);
        self.at.replace(None);
        self.wanted.borrow().store(false, Relaxed);
        if self.canvas.said().is_some() {
            self.canvas.lay(None);
            self.show_bar();
        }
    }

    fn read(self: &Rc<Self>, p: Rc<Player>) {
        let Some((uri, at)) = self.at.borrow().clone() else { return };
        let wanted = Arc::new(AtomicBool::new(true));
        self.wanted.replace(wanted.clone());
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (w, h) = (p.mpv.number("video-out-params/w"), p.mpv.number("video-out-params/h"));
            let par = Some(p.mpv.number("video-out-params/par")).filter(|p| *p > 0.0).unwrap_or(1.0);
            let turn = Turn { quarters: (p.mpv.number("video-out-params/rotate") / 90.0).round() as u8 % 4, mirrored: false };
            if w < 1.0 || h < 1.0 {
                return;
            }
            let size = size(w, h, par);
            let path = gio::File::for_uri(&uri).path();
            let file = path.clone();
            let kept = gio::spawn_blocking(move || text::kept(file.as_deref().map(|f| (f, Some(at))))).await.ok().flatten();
            let r = match kept {
                Some(t) => Ok(t),
                None => {
                    let Some(frame) = p.mpv.frame().await.filter(|_| wanted.load(Relaxed)) else { return };
                    let going = wanted.clone();
                    let work = move || {
                        text::read_pixels(&rows(&frame), (frame.width, frame.height), turn, path.as_deref().map(|f| (f, Some(at))), || going.load(Relaxed))
                    };
                    gio::spawn_blocking(work).await.unwrap_or_else(|_| Err("reading it failed".into()))
                }
            };
            let Some(s) = me.upgrade().filter(|_| wanted.load(Relaxed)) else { return };
            match r {
                Ok(t) if !t.is_empty() => s.canvas.lay(Some((size, turn, t))),
                Ok(_) => {}
                Err(e) => eprintln!("text in video: {e}"),
            }
        });
    }

    fn show_bar(&self) {
        let some = self.canvas.selected().is_some();
        if let Some(p) = self.player.borrow().upgrade().filter(|_| some) {
            self.bar.set_margin_bottom(p.controls.height());
        }
        self.bar.set_visible(some);
        self.bar.set_reveal_child(some);
    }

    pub fn select(&self, what: Option<(Spot, Spot)>) {
        self.canvas.select(what);
        self.show_bar();
    }

    /// False: there is no text.
    pub fn select_all(&self) -> bool {
        let all = self.canvas.said().as_ref().and_then(Text::all);
        self.select(all);
        all.is_some()
    }

    /// False: nothing was selected.
    pub fn leave(&self) -> bool {
        let some = self.canvas.selected().is_some();
        self.select(None);
        some
    }

    fn with_words<T>(&self, f: impl Fn(&Text, Spot, Spot) -> T) -> Option<T> {
        let (a, b) = self.canvas.selected()?;
        self.canvas.said().map(|t| f(&t, a, b))
    }

    /// False: nothing is selected.
    pub fn copy(&self) -> bool {
        let words = self.with_words(Text::text);
        if let (Some(t), Some(p)) = (&words, self.player.borrow().upgrade()) {
            self.canvas.clipboard().set_text(t);
            p.say("Text Copied");
        }
        words.is_some()
    }

    fn sayer(&self) -> Rc<dyn Fn(&str)> {
        let p = self.player.borrow().clone();
        Rc::new(move |t| {
            if let Some(p) = p.upgrade() {
                p.say(t);
            }
        })
    }

    /// What is selected, in its place in the video, until that plays on.
    pub fn translate(self: &Rc<Self>) {
        let Some(p) = self.player.borrow().upgrade() else { return };
        let pixels = async move {
            let f = p.mpv.frame().await?;
            Some((f.width, f.height, rows(&f)))
        };
        let me = Rc::downgrade(self);
        lens::translate(&self.canvas, pixels, self.sayer(), Rc::new(move || {
            if let Some(s) = me.upgrade() {
                s.show_bar();
            }
        }));
    }

    /// A press on the text or, while some is selected, beside it.
    pub fn pressed(&self, x: f64, y: f64) {
        self.had.set(self.canvas.selected().is_some());
        self.canvas.drag_from(x, y);
        self.show_bar();
    }

    /// The end of click number `n`, without a drag.
    pub fn clicked(self: &Rc<Self>, n: i32, x: f64, y: f64) {
        stop(&self.play);
        // twice a word, three times its line
        let at = self.canvas.in_picture(x, y);
        let part = self.canvas.said().and_then(|t| match n {
            2 => t.word(at),
            3 => t.line(at),
            _ => None,
        });
        if n > 1 {
            return self.select(part);
        }
        // the first one takes the selection away, or is a click on the video
        if self.had.get() || self.canvas.selected().is_some() {
            return;
        }
        let me = Rc::downgrade(self);
        let wait = self.canvas.settings().gtk_double_click_time().max(0) as u64;
        self.play.replace(Some(glib::timeout_add_local_once(Duration::from_millis(wait), move || {
            let Some(s) = me.upgrade() else { return };
            s.play.replace(None);
            let player = s.player.borrow().upgrade();
            if let Some(p) = player {
                p.toggle();
            }
        })));
    }

    pub fn wire(self: &Rc<Self>, p: &Rc<Player>) {
        self.player.replace(Rc::downgrade(p));
        let done = |s: &Still, r: Option<Result<(), String>>| {
            if let (Some(Err(e)), Some(p)) = (r, s.player.borrow().upgrade()) {
                p.say(&e);
            }
        };
        let on = |f: Box<dyn Fn(&Rc<Still>)>| {
            let me = Rc::downgrade(self);
            Rc::new(move || {
                if let Some(s) = me.upgrade() {
                    f(&s);
                }
            }) as Rc<dyn Fn()>
        };
        let copy = on(Box::new(|s| {
            s.copy();
        }));
        let search = on(Box::new(move |s| done(s, s.with_words(Text::text).map(|t| text::search(&t)))));
        let all = [copy, search, on(Box::new(Still::translate))];
        for (b, f) in self.buttons.iter().zip(all.clone()) {
            b.connect_clicked(move |_| f());
        }
        lens::menu(&self.canvas, all, self.sayer());
        let me = Rc::downgrade(self);
        self.canvas.imp().access.replace(Some(Access::new(&self.canvas, move |what| {
            if let Some(s) = me.upgrade() {
                s.select(what);
            }
        })));
        // looked at again
        let me = Rc::downgrade(self);
        p.area.connect_map(move |_| {
            let me = me.clone();
            glib::idle_add_local_once(move || {
                if let Some(s) = me.upgrade() {
                    s.changed();
                }
            });
        });

        let motion = gtk::EventControllerMotion::new();
        let canvas = self.canvas.downgrade();
        motion.connect_motion(move |_, x, y| {
            if let Some(c) = canvas.upgrade() {
                c.set_cursor(gdk::Cursor::from_name("text", None).filter(|_| c.over_text(x, y)).as_ref());
            }
        });
        self.canvas.add_controller(motion);
        let drag = gtk::GestureDrag::new();
        let me = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(s) = me.upgrade() {
                s.pressed(x, y);
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            if let Some(s) = me.upgrade() {
                let (x, y) = g.start_point().unwrap_or_default();
                s.canvas.drag_to((x, y), (x + dx, y + dy));
                s.show_bar();
            }
        });
        self.canvas.add_controller(drag);
        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |_, n, x, y| {
            if let Some(s) = me.upgrade() {
                s.clicked(n, x, y);
            }
        });
        self.canvas.add_controller(click);
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        stop(&self.look);
        stop(&self.play);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels() {
        // two pixels a row, and room behind them
        let f = Frame { width: 2, height: 2, stride: 12, pixels: vec![1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, 7, 8, 9, 0, 1, 1, 1, 0] };
        assert_eq!(rows(&f), [3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 1, 1, 1, 255]);
        assert_eq!((size(720.0, 576.0, 64.0 / 45.0), size(640.0, 360.0, 0.5)), ((1024.0, 576.0), (640.0, 720.0)));
    }
}
