//! The page with a picture: zoom, turn, and the other pictures of its folder.

use crate::image::{self, Picture, Turn};
use crate::access::Access;
use crate::lens::{self, Laid};
use crate::lift::{self, Lifted, Table, What};
use crate::text::{self, Spot, Text};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

/// How long a picture is looked at before its text is read.
const LOOK: Duration = Duration::from_millis(400);
/// Full screen: the controls go after this.
const AWAY: Duration = Duration::from_millis(2500);
const CLOSEST: f64 = 20.0;
/// The pointer is down this long without a move: perhaps it is holding on to
/// something. (GTK says so after half a second; until then the picture can be
/// looked at.)
const PERHAPS: Duration = Duration::from_millis(150);
/// A move, and not only an unsteady hand.
const MOVED: f64 = 8.0;
/// The program that cuts stays this long for another object.
const TIDY: Duration = Duration::from_secs(60);

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub picture: RefCell<Option<Picture>>,
        pub frame: Cell<usize>,
        /// 0: as large as fits
        pub zoom: Cell<f64>,
        pub pan: Cell<(f64, f64)>,
        pub turn: Cell<Turn>,
        pub timer: RefCell<Option<glib::SourceId>>,
        /// over something else that shows the picture (a video), which has this
        /// size and fills the widget: only its text is here
        pub glass: Cell<Option<(f64, f64)>>,
        /// what it says, once that is known
        pub text: RefCell<Option<Text>>,
        pub selected: Cell<Option<(Spot, Spot)>>,
        /// a drag: where the picture was, and where in the text it began
        pub from: Cell<((f64, f64), Option<Spot>)>,
        /// the last drag, for text that is known only later: from, to
        pub went: Cell<Option<((f64, f64), (f64, f64))>>,
        /// told when something else is selected
        pub access: RefCell<Option<Rc<Access>>>,
        /// translations over the text (lens.rs), and the one of the menu
        pub laid: RefCell<Vec<Laid>>,
        pub pointed: Cell<Option<usize>>,
        /// one is being made
        pub busy: Cell<bool>,
        /// the object that came off the picture (lift.rs)
        pub lifted: RefCell<Option<Lifted>>,
        /// a line drawn around one, in the pixels of the picture as it is held
        pub ring: RefCell<Vec<(f64, f64)>>,
        /// counts what `text` was
        pub shown_text: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "SplashMediaCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {
        fn dispose(&self) {
            if let Some(t) = self.timer.take() {
                t.remove();
            }
            while let Some(menu) = self.obj().first_child() {
                menu.unparent();
            }
        }
    }

    impl WidgetImpl for Canvas {
        /// (beside the text, what is below gets the pointer)
        fn contains(&self, x: f64, y: f64) -> bool {
            self.parent_contains(x, y) && (self.glass.get().is_none() || self.obj().selected().is_some() || self.obj().over_text(x, y))
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let p = self.picture.borrow();
            let shown = p.as_ref().and_then(|p| p.frames.get(self.frame.get())).map(|f| &f.0);
            let Some((w, h)) = self.glass.get().or(shown.map(|t| (t.width() as f64, t.height() as f64))) else { return };
            let me = self.obj();
            let (scale, turn, (x, y)) = (me.scale(), self.turn.get(), self.pan.get());
            let (w, h) = ((w * scale) as f32, (h * scale) as f32);
            s.translate(&graphene::Point::new((me.width() as f64 / 2.0 + x) as f32, (me.height() as f64 / 2.0 + y) as f32));
            s.save();
            s.rotate(90.0 * turn.quarters as f32);
            if turn.mirrored {
                s.scale(-1.0, 1.0);
            }
            // from close by, the pixels are what one wants to see
            let filter = if scale * me.scale_factor() as f64 > 4.0 { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
            if let Some(t) = shown {
                s.append_scaled_texture(t, filter, &graphene::Rect::new(-w / 2.0, -h / 2.0, w, h));
            }
            if let Some(text) = &*self.text.borrow() {
                s.translate(&graphene::Point::new(-w / 2.0, -h / 2.0));
                s.save();
                s.scale(scale as f32, scale as f32);
                self.laid.borrow().iter().for_each(|l| l.paint(s));
                s.restore();
                me.draw_text(s, text, scale);
            }
            s.restore();
            if let Some(l) = &*self.lifted.borrow() {
                l.paint(s, if turn.quarters % 2 == 1 { (h, w) } else { (w, h) }, scale as f32);
            }
            me.draw_ring(s, scale);
        }

        fn size_allocate(&self, w: i32, h: i32, b: i32) {
            self.parent_size_allocate(w, h, b);
            self.obj().hold();
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Canvas {
    /// The text of a video that stands still: laid over it.
    pub fn glass() -> Canvas {
        let c = Canvas::new();
        c.set_focusable(false);
        c.set_visible(false);
        c
    }

    /// The size of the picture below, how it is held, and what it says.
    pub fn lay(&self, over: Option<((f64, f64), Turn, Text)>) {
        let i = self.imp();
        i.glass.set(over.as_ref().map(|o| o.0));
        i.turn.set(over.as_ref().map_or(Turn::default(), |o| o.1));
        self.set_visible(over.is_some());
        self.show_text(over.map(|o| o.2));
    }

    fn new() -> Canvas {
        glib::Object::builder().property("css-classes", ["canvas"].to_value()).property("hexpand", true).property("vexpand", true).property("focusable", true).property("overflow", gtk::Overflow::Hidden).property("accessible-role", gtk::AccessibleRole::Img).build()
    }

    pub fn show(&self, p: Option<Picture>) {
        let i = self.imp();
        if let Some(t) = i.timer.take() {
            t.remove();
        }
        i.frame.set(0);
        i.zoom.set(0.0);
        i.pan.set((0.0, 0.0));
        i.turn.set(p.as_ref().map_or(Turn::default(), |p| p.turn));
        i.picture.replace(p);
        i.lifted.replace(None);
        i.ring.take();
        self.show_text(None);
        self.next_frame();
        self.queue_draw();
    }

    fn next_frame(&self) {
        let i = self.imp();
        let (n, wait) = match &*i.picture.borrow() {
            Some(p) if p.frames.len() > 1 => (p.frames.len(), p.frames[i.frame.get()].1),
            _ => return,
        };
        let me = self.downgrade();
        i.timer.replace(Some(glib::timeout_add_local_once(wait, move || {
            let Some(c) = me.upgrade() else { return };
            let i = c.imp();
            i.timer.replace(None);
            i.frame.set((i.frame.get() + 1) % n);
            c.queue_draw();
            c.next_frame();
        })));
    }

    /// The picture that is shown now, and how it is held.
    pub fn shown(&self) -> Option<(gdk::Texture, Turn)> {
        let i = self.imp();
        let p = i.picture.borrow();
        Some((p.as_ref()?.frames.get(i.frame.get())?.0.clone(), i.turn.get()))
    }

    /// What the picture says. A drag over it may have been before that was known.
    pub fn show_text(&self, text: Option<Text>) {
        let i = self.imp();
        let known = text.is_some();
        i.text.replace(text);
        i.laid.take();
        i.busy.set(false);
        i.shown_text.set(i.shown_text.get().wrapping_add(1));
        self.select(None);
        let went = i.went.take().filter(|(a, b)| known && self.fits() && (a.0 - b.0).hypot(a.1 - b.1) > 3.0);
        if let Some((a, b)) = went {
            self.drag_from(a.0, a.1);
            if i.from.get().1.is_some() {
                self.drag_to(a, b);
            }
        }
    }

    pub fn selected(&self) -> Option<(Spot, Spot)> {
        self.imp().selected.get().filter(|(a, b)| a != b)
    }

    pub fn select(&self, what: Option<(Spot, Spot)>) {
        self.imp().selected.set(what);
        self.queue_draw();
        let access = self.imp().access.borrow().clone();
        if let Some(a) = access {
            a.changed();
        }
    }

    pub fn said(&self) -> Option<Text> {
        self.imp().text.borrow().clone()
    }

    /// The place in the picture, as it is held, that is at this place of the
    /// widget.
    pub fn in_held(&self, x: f64, y: f64) -> (f64, f64) {
        let ((w, h), scale, (px, py)) = (self.size(), self.scale(), self.imp().pan.get());
        ((x - self.width() as f64 / 2.0 - px) / scale + w / 2.0, (y - self.height() as f64 / 2.0 - py) / scale + h / 2.0)
    }

    pub fn lift(&self, what: Option<Lifted>) {
        let rises = what.as_ref().is_some_and(Lifted::rises);
        self.imp().lifted.replace(what);
        self.queue_draw();
        if rises {
            self.add_tick_callback(|c, _| {
                c.queue_draw();
                if c.imp().lifted.borrow().as_ref().is_some_and(Lifted::rises) { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
    }

    pub fn lifted(&self) -> Option<Lifted> {
        self.imp().lifted.borrow().clone()
    }

    pub fn over_lifted(&self, x: f64, y: f64) -> bool {
        self.imp().lifted.borrow().as_ref().is_some_and(|l| l.over(self.in_held(x, y), MOVED / self.scale()))
    }

    pub fn ring(&self) -> Vec<(f64, f64)> {
        self.imp().ring.borrow().clone()
    }

    fn rings(&self) -> bool {
        !self.imp().ring.borrow().is_empty()
    }

    fn clear_ring(&self) {
        if !self.imp().ring.take().is_empty() {
            self.queue_draw();
        }
    }

    /// The line goes on to this place of the widget.
    fn ring_to(&self, x: f64, y: f64) {
        let (p, near) = (self.in_held(x, y), 2.0 / self.scale());
        let mut ring = self.imp().ring.borrow_mut();
        if ring.last().is_none_or(|l| (l.0 - p.0).hypot(l.1 - p.1) >= near) {
            ring.push(p);
            drop(ring);
            self.queue_draw();
        }
    }

    /// White, and dark beside it: to be seen on every picture. From the middle.
    fn draw_ring(&self, s: &gtk::Snapshot, scale: f64) {
        let ring = self.imp().ring.borrow();
        let Some(first) = ring.first() else { return };
        let (w, h) = self.size();
        let at = |p: &(f64, f64)| (((p.0 - w / 2.0) * scale) as f32, ((p.1 - h / 2.0) * scale) as f32);
        let b = gsk::PathBuilder::new();
        b.move_to(at(first).0, at(first).1);
        ring.iter().skip(1).map(at).for_each(|(x, y)| b.line_to(x, y));
        let path = b.to_path();
        for (wide, color) in [(6.0, gdk::RGBA::BLACK.with_alpha(0.35)), (3.0, gdk::RGBA::WHITE)] {
            let stroke = gsk::Stroke::new(wide);
            stroke.set_line_cap(gsk::LineCap::Round);
            stroke.set_line_join(gsk::LineJoin::Round);
            s.append_stroke(&path, &stroke, &color);
        }
    }

    /// The same in the picture itself.
    pub fn in_picture(&self, x: f64, y: f64) -> [f64; 2] {
        let (w, h) = self.size();
        let (hx, hy) = self.in_held(x, y);
        let turn = self.imp().turn.get();
        text::unturned([hx, hy], if turn.quarters % 2 == 1 { (h, w) } else { (w, h) }, turn)
    }

    /// The other way: where a place of the picture is.
    pub fn on_screen(&self, p: [f64; 2]) -> (f64, f64) {
        // (a point and two beside it say how it is held)
        let o = self.in_picture(0.0, 0.0);
        let (u, v) = (self.in_picture(1.0, 0.0), self.in_picture(0.0, 1.0));
        let s = self.scale() * self.scale();
        let r = [p[0] - o[0], p[1] - o[1]];
        let along = |a: [f64; 2]| (r[0] * (a[0] - o[0]) + r[1] * (a[1] - o[1])) * s;
        (along(u), along(v))
    }

    pub fn picture(&self) -> Option<Picture> {
        self.imp().picture.borrow().clone()
    }

    /// Over text it selects, elsewhere it moves the picture.
    pub fn drag_from(&self, x: f64, y: f64) {
        let at = self.in_picture(x, y);
        let spot = self.imp().text.borrow().as_ref().filter(|t| t.over(at).is_some()).and_then(|t| t.near(at));
        self.imp().from.set((self.imp().pan.get(), spot));
        self.imp().went.set(None);
        self.select(None);
    }

    pub fn drag_to(&self, a: (f64, f64), b: (f64, f64)) {
        self.imp().went.set(Some((a, b)));
        match self.imp().from.get() {
            (_, Some(from)) => {
                let to = self.imp().text.borrow().as_ref().and_then(|t| t.near(self.in_picture(b.0, b.1)));
                self.select(to.map(|to| (from, to)));
            }
            ((x, y), None) => self.pan_to(x + b.0 - a.0, y + b.1 - a.1),
        }
    }

    pub fn over_text(&self, x: f64, y: f64) -> bool {
        self.imp().text.borrow().as_ref().is_some_and(|t| t.over(self.in_picture(x, y)).is_some())
    }

    /// The accent colour (the widget's own, style.css) is over what is
    /// selected.
    fn draw_text(&self, s: &gtk::Snapshot, text: &Text, scale: f64) {
        let path = |quads: &[[[f64; 2]; 4]]| {
            let b = gsk::PathBuilder::new();
            for q in quads {
                b.move_to((q[0][0] * scale) as f32, (q[0][1] * scale) as f32);
                q[1..].iter().for_each(|p| b.line_to((p[0] * scale) as f32, (p[1] * scale) as f32));
                b.close();
            }
            b.to_path()
        };
        if let Some((a, b)) = self.selected() {
            s.append_fill(&path(&text.marks(a, b)), gsk::FillRule::Winding, &self.color().with_alpha(if self.imp().busy.get() { 0.2 } else { 0.45 }));
        }
    }

    /// Of the picture as it is held; zero without one.
    pub fn size(&self) -> (f64, f64) {
        let p = self.imp().picture.borrow();
        let (w, h) = self.imp().glass.get().or(p.as_ref().map(|p| (p.frames[0].0.width() as f64, p.frames[0].0.height() as f64))).unwrap_or_default();
        if self.imp().turn.get().quarters % 2 == 1 { (h, w) } else { (w, h) }
    }

    fn whole(&self) -> f64 {
        let (w, h) = self.size();
        let whole = (self.width() as f64 / w.max(1.0)).min(self.height() as f64 / h.max(1.0));
        // (a video is as large as fits)
        if self.imp().glass.get().is_some() { whole } else { whole.min(self.real()) }
    }

    /// One pixel of the picture on one of the screen.
    fn real(&self) -> f64 {
        1.0 / self.scale_factor().max(1) as f64
    }

    fn scale(&self) -> f64 {
        match self.imp().zoom.get() {
            0.0 => self.whole(),
            z => z,
        }
    }

    pub fn fits(&self) -> bool {
        self.imp().zoom.get() == 0.0
    }

    /// In percent.
    pub fn percent(&self) -> i32 {
        (self.scale() / self.real() * 100.0).round() as i32
    }

    /// `by` closer, with what is at `at` (from the middle) staying there.
    pub fn zoom(&self, by: f64, at: (f64, f64)) {
        let was = self.scale();
        let to = (was * by).clamp(self.whole().min(self.real()), CLOSEST);
        self.zoom_to(if to <= self.whole() * 1.001 { 0.0 } else { to }, at);
    }

    fn zoom_to(&self, to: f64, at: (f64, f64)) {
        let was = self.scale();
        let i = self.imp();
        i.zoom.set(to);
        let k = self.scale() / was;
        let (x, y) = i.pan.get();
        i.pan.set((at.0 - (at.0 - x) * k, at.1 - (at.1 - y) * k));
        self.hold();
    }

    pub fn fit(&self) {
        self.zoom_to(0.0, (0.0, 0.0));
    }

    pub fn full_size(&self, at: (f64, f64)) {
        self.zoom_to(self.real(), at);
    }

    pub fn turn(&self, quarters: u8) {
        let i = self.imp();
        let t = i.turn.get();
        i.turn.set(Turn { quarters: (t.quarters + quarters) % 4, ..t });
        self.hold();
    }

    fn pan_to(&self, x: f64, y: f64) {
        self.imp().pan.set((x, y));
        self.hold();
    }

    /// Not further than the edge of the picture.
    fn hold(&self) {
        let ((w, h), s, (x, y)) = (self.size(), self.scale(), self.imp().pan.get());
        let room = |picture: f64, view: i32| ((picture * s - view as f64) / 2.0).max(0.0);
        let (rx, ry) = (room(w, self.width()), room(h, self.height()));
        self.imp().pan.set((x.clamp(-rx, rx), y.clamp(-ry, ry)));
        self.queue_draw();
    }
}

/// Above the controls, while text is selected: copy, search, translate.
pub fn text_bar() -> (gtk::Revealer, [gtk::Button; 3]) {
    buttons([("Copy", "Ctrl+C"), ("Search", "Search the Web"), ("Translate", "In the Picture")])
}

fn buttons(all: [(&str, &str); 3]) -> (gtk::Revealer, [gtk::Button; 3]) {
    let all = all.map(|(label, tip)| gtk::Button::builder().label(label).tooltip_text(tip).css_classes(["flat"]).valign(gtk::Align::Center).build());
    let row = gtk::Box::builder().spacing(6).css_classes(["controls", "liquid-glass", "with-text"]).halign(gtk::Align::Center).margin_bottom(8).build();
    all.iter().for_each(|b| row.append(b));
    (gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::Crossfade).child(&row).visible(false).halign(gtk::Align::Center).build(), all)
}

/// What is going on with the object under the pointer.
#[derive(Default)]
struct Hold {
    table: RefCell<Option<Table>>,
    perhaps: RefCell<Option<glib::SourceId>>,
    tidy: RefCell<Option<glib::SourceId>>,
    /// counts what was asked: only the last answer counts
    asked: Cell<u32>,
    /// the pointer is down since it held on to something
    down: Cell<bool>,
    /// and has not been up since
    fresh: Cell<bool>,
    /// where it went down
    from: Cell<(f64, f64)>,
    /// and how it went on, with what came off
    way: RefCell<Vec<(f64, f64)>>,
    /// what is lifted, as a file for a drag
    file: RefCell<Option<PathBuf>>,
}

type Read = Result<Picture, String>;

pub struct Viewer {
    pub page: adw::ToastOverlay,
    pub canvas: Canvas,
    pub back: gtk::Button,
    pub fullscreen: gtk::Button,
    pub title: adw::WindowTitle,
    pub percent: gtk::Button,
    pub slides: gtk::ToggleButton,
    pub files: RefCell<Vec<PathBuf>>,
    pub at: Cell<usize>,
    /// how long a picture stays in a slideshow
    pub seconds: Cell<u32>,
    pub controls: gtk::Revealer,
    header: gtk::Revealer,
    pub previous: gtk::Button,
    pub next: gtk::Button,
    failed: adw::StatusPage,
    busy: gtk::Spinner,
    /// what was read: this one and the ones beside it
    ready: RefCell<Vec<(PathBuf, Read)>>,
    reading: RefCell<Vec<PathBuf>>,
    timer: RefCell<Option<glib::SourceId>>,
    hide: RefCell<Option<glib::SourceId>>,
    pointer: Cell<(f64, f64)>,
    more: gtk::MenuButton,
    pub lift_bar: gtk::Revealer,
    hold: Hold,
    /// "Text in Picture"
    pub text_bar: gtk::Revealer,
    /// a picture just came: its text is read when it stays
    look: RefCell<Option<glib::SourceId>>,
    /// false: what is being read is not shown any longer
    wanted: RefCell<Arc<AtomicBool>>,
    said: RefCell<Option<adw::Toast>>,
}

impl Viewer {
    pub fn new() -> Rc<Viewer> {
        let round = |icon: &str, tip: &str| gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["circular", "flat"]).valign(gtk::Align::Center).build();
        let canvas = Canvas::new();
        let title = adw::WindowTitle::new("", "");
        let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Back (Esc)").build();
        let menu = gio::Menu::new();
        let one = gio::Menu::new();
        one.append(Some("_Copy"), Some("viewer.copy"));
        one.append(Some("_Show in Files"), Some("viewer.show"));
        one.append(Some("_Details"), Some("viewer.details"));
        menu.append_section(None, &one);
        let two = gio::Menu::new();
        two.append(Some("Move to _Trash"), Some("viewer.trash"));
        menu.append_section(None, &two);
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("More").menu_model(&menu).build();
        let bar = adw::HeaderBar::builder().title_widget(&title).build();
        bar.pack_start(&back);
        bar.pack_end(&more);
        let header = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::Crossfade).reveal_child(true).child(&bar).valign(gtk::Align::Start).build();

        let previous = round("go-previous-symbolic", "Previous (←)");
        let next = round("go-next-symbolic", "Next (→)");
        let (out, closer) = (round("zoom-out-symbolic", "Zoom Out (−)"), round("zoom-in-symbolic", "Zoom In (+)"));
        let percent = gtk::Button::builder().label("100%").tooltip_text("Fit, or Its Own Size").css_classes(["flat", "numeric", "percent"]).valign(gtk::Align::Center).build();
        let turn = round("object-rotate-right-symbolic", "Turn (R)");
        let slides = gtk::ToggleButton::builder().icon_name("media-playback-start-symbolic").tooltip_text("Slideshow (F5)").css_classes(["circular", "flat"]).valign(gtk::Align::Center).build();
        let fullscreen = round("view-fullscreen-symbolic", "Fullscreen (F)");
        let panel = gtk::Box::builder().spacing(6).css_classes(["controls", "liquid-glass"]).halign(gtk::Align::Center).margin_bottom(12).build();
        for w in [previous.upcast_ref::<gtk::Widget>(), out.upcast_ref(), percent.upcast_ref(), closer.upcast_ref(), turn.upcast_ref(), slides.upcast_ref(), fullscreen.upcast_ref(), next.upcast_ref()] {
            panel.append(w);
        }
        let (text_bar, [copy, search, translate]) = text_bar();
        let bars = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let (lift_bar, lift_buttons) = buttons([("Copy", "Ctrl+C"), ("Save…", "Ctrl+S"), ("Look Up Online", "Sends the Cut-out to Google Lens")]);
        bars.append(&text_bar);
        bars.append(&lift_bar);
        bars.append(&panel);
        let controls = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::Crossfade).reveal_child(true).child(&bars).valign(gtk::Align::End).halign(gtk::Align::Center).build();

        let failed = adw::StatusPage::builder().icon_name("image-missing-symbolic").title("This Picture Cannot Be Shown").visible(false).can_target(false).build();
        let busy = gtk::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).visible(false).can_target(false).build();
        let over = gtk::Overlay::builder().child(&canvas).css_classes(["picture"]).build();
        for w in [failed.upcast_ref::<gtk::Widget>(), busy.upcast_ref(), controls.upcast_ref(), header.upcast_ref()] {
            over.add_overlay(w);
        }
        let page = adw::ToastOverlay::new();
        page.set_child(Some(&over));

        let v = Rc::new(Viewer {
            page, canvas, back, fullscreen, title, percent, slides, files: RefCell::default(), at: Cell::new(0), seconds: Cell::new(5), controls, header, previous, next, failed, busy, ready: RefCell::default(), reading: RefCell::default(), timer: RefCell::default(), hide: RefCell::default(), pointer: Cell::new((-1.0, -1.0)), more, lift_bar, hold: Hold::default(), text_bar, said: RefCell::default(), look: RefCell::default(), wanted: RefCell::default(),
        });
        v.wire(&over, &out, &closer, &turn);
        v.wire_text(&copy, &search, &translate);
        v.wire_lift(lift_buttons);
        v
    }

    pub fn open(self: &Rc<Self>, files: Vec<PathBuf>, at: usize) {
        self.ready.borrow_mut().clear();
        self.files.replace(files);
        self.slides.set_active(false);
        self.go(at);
        self.canvas.grab_focus();
    }

    pub fn current(&self) -> Option<PathBuf> {
        self.files.borrow().get(self.at.get()).cloned()
    }

    /// Shows picture number `at`, and gets the ones beside it ready.
    pub fn go(self: &Rc<Self>, at: usize) {
        let n = self.files.borrow().len();
        self.at.set(at.min(n.saturating_sub(1)));
        let at = self.at.get();
        self.forget_text();
        let Some(path) = self.current() else { return };
        self.title.set_title(&path.file_name().unwrap_or_default().to_string_lossy());
        self.title.set_subtitle(&if n > 1 { format!("{} of {n}", at + 1) } else { String::new() });
        self.canvas.update_property(&[gtk::accessible::Property::Label(&self.title.title())]);
        self.previous.set_sensitive(at > 0);
        self.next.set_sensitive(at + 1 < n);
        let near: Vec<PathBuf> = self.files.borrow()[at.saturating_sub(1)..(at + 2).min(n)].to_vec();
        self.ready.borrow_mut().retain(|(p, _)| near.contains(p));
        self.show_ready();
        // the one in sight first
        self.read(path);
        near.into_iter().for_each(|p| self.read(p));
        self.poke();
        self.next_slide();
    }

    fn read(self: &Rc<Self>, path: PathBuf) {
        if self.reading.borrow().contains(&path) || self.ready.borrow().iter().any(|(p, _)| *p == path) {
            return;
        }
        self.reading.borrow_mut().push(path.clone());
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let p = path.clone();
            let r = gio::spawn_blocking(move || image::read(&p)).await.unwrap_or_else(|_| Err("Reading it failed.".into()));
            let Some(v) = me.upgrade() else { return };
            v.reading.borrow_mut().retain(|p| *p != path);
            let (at, files) = (v.at.get(), v.files.borrow());
            // moved on in the meantime
            if !files.iter().skip(at.saturating_sub(1)).take(if at > 0 { 3 } else { 2 }).any(|p| *p == path) {
                return;
            }
            drop(files);
            v.ready.borrow_mut().push((path.clone(), r));
            if v.current().as_ref() == Some(&path) {
                v.show_ready();
            }
        });
    }

    fn show_ready(self: &Rc<Self>) {
        let path = self.current();
        let r = self.ready.borrow().iter().find(|(p, _)| Some(p) == path.as_ref()).map(|(_, r)| r.clone());
        self.busy.set_visible(r.is_none());
        self.busy.set_spinning(r.is_none());
        self.failed.set_visible(matches!(r, Some(Err(_))));
        match r {
            Some(Ok(p)) => {
                self.canvas.show(Some(p));
                self.look_for_text();
            }
            Some(Err(e)) => {
                self.failed.set_description(Some(&glib::markup_escape_text(&e)));
                self.canvas.show(None);
            }
            None => self.canvas.show(None),
        }
        self.show_percent();
    }

    pub fn step(self: &Rc<Self>, by: isize) {
        let to = self.at.get().checked_add_signed(by).filter(|t| *t < self.files.borrow().len());
        if let Some(t) = to {
            self.go(t);
        }
    }

    fn show_percent(&self) {
        self.percent.set_label(&format!("{}%", self.canvas.percent()));
    }

    /// In a slideshow: the next one in a while, and round again.
    fn next_slide(self: &Rc<Self>) {
        if let Some(t) = self.timer.take() {
            t.remove();
        }
        if !self.slides.is_active() {
            return;
        }
        let me = Rc::downgrade(self);
        self.timer.replace(Some(glib::timeout_add_seconds_local_once(self.seconds.get().max(1), move || {
            if let Some(v) = me.upgrade() {
                v.timer.replace(None);
                let n = v.files.borrow().len().max(1);
                v.go((v.at.get() + 1) % n);
            }
        })));
    }

    /// Nobody looks at it any longer.
    pub fn leave(&self) {
        self.slides.set_active(false);
        self.forget_text();
        self.canvas.show(None);
        self.ready.borrow_mut().clear();
        self.files.borrow_mut().clear();
        for t in [&self.timer, &self.hide, &self.look] {
            if let Some(t) = t.take() {
                t.remove();
            }
        }
        self.canvas.set_cursor(None);
    }

    fn is_full(&self) -> bool {
        self.page.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_fullscreen())
    }

    /// Shows the controls; full screen they go again.
    pub fn poke(self: &Rc<Self>) {
        self.controls.set_reveal_child(true);
        self.header.set_reveal_child(true);
        let (x, y) = self.pointer.get();
        self.canvas.set_cursor(gdk::Cursor::from_name("text", None).filter(|_| self.canvas.over_text(x, y)).as_ref());
        if let Some(t) = self.hide.take() {
            t.remove();
        }
        let me = Rc::downgrade(self);
        self.hide.replace(Some(glib::timeout_add_local_once(AWAY, move || {
            let Some(v) = me.upgrade() else { return };
            v.hide.replace(None);
            let over = |w: &gtk::Revealer| w.state_flags().contains(gtk::StateFlags::PRELIGHT);
            if !v.is_full() || v.more.is_active() || v.canvas.selected().is_some() || v.canvas.lifted().is_some() || over(&v.controls) || over(&v.header) {
                return;
            }
            v.controls.set_reveal_child(false);
            v.header.set_reveal_child(false);
            v.canvas.set_cursor(gdk::Cursor::from_name("none", None).as_ref());
        })));
    }

    fn say(&self, text: &str) {
        // in place of the one before: they would wait for each other
        let toast = adw::Toast::builder().title(glib::markup_escape_text(text)).build();
        if let Some(t) = self.said.replace(Some(toast.clone())) {
            t.dismiss();
        }
        self.page.add_toast(toast);
    }

    // ---- text in the picture

    /// Reads a picture that is looked at for a moment, so that its text can be
    /// selected like any other. Not what goes by or moves.
    fn look_for_text(self: &Rc<Self>) {
        if let Some(t) = self.look.take() {
            t.remove();
        }
        let still = self.canvas.imp().picture.borrow().as_ref().is_some_and(|p| p.frames.len() == 1);
        if !still || self.slides.is_active() || !text::available() || self.canvas.imp().text.borrow().is_some() {
            return;
        }
        // (what was read before is there at once)
        let known = self.current().is_some_and(|p| text::kept(Some((&p, None))).is_some());
        let me = Rc::downgrade(self);
        self.look.replace(Some(glib::timeout_add_local_once(if known { Duration::ZERO } else { LOOK }, move || {
            if let Some(v) = me.upgrade() {
                v.look.replace(None);
                v.find_text();
            }
        })));
    }

    /// Another picture.
    fn forget_text(&self) {
        if let Some(t) = self.look.take() {
            t.remove();
        }
        self.wanted.borrow().store(false, Relaxed);
        self.clear_table();
        self.canvas.show_text(None);
        self.show_bar();
    }

    /// Nobody has to know of this: a picture without text, or one that cannot
    /// be read, is a picture as any other.
    fn find_text(self: &Rc<Self>) {
        let (Some((texture, turn)), Some(path)) = (self.canvas.shown(), self.current()) else { return };
        let wanted = Arc::new(AtomicBool::new(true));
        self.wanted.replace(wanted.clone());
        let (me, w) = (Rc::downgrade(self), wanted.clone());
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || text::read(&texture, turn, Some((&path, None)), || w.load(Relaxed))).await.unwrap_or_else(|_| Err("reading it failed".into()));
            let Some(v) = me.upgrade().filter(|_| wanted.load(Relaxed)) else { return };
            match r {
                Ok(t) if !t.is_empty() => {
                    v.canvas.show_text(Some(t));
                    v.show_bar();
                    let (x, y) = v.pointer.get();
                    if v.canvas.over_text(x, y) {
                        v.canvas.set_cursor_from_name(Some("text"));
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("text in picture: {e}"),
            }
        });
    }

    fn show_bar(&self) {
        let some = self.canvas.selected().is_some();
        self.text_bar.set_visible(some);
        self.text_bar.set_reveal_child(some);
    }

    pub fn select(&self, what: Option<(Spot, Spot)>) {
        self.canvas.select(what);
        self.show_bar();
    }

    pub fn select_all(&self) {
        let all = self.canvas.imp().text.borrow().as_ref().and_then(Text::all);
        self.select(all);
    }

    fn with_words<T>(&self, f: impl Fn(&Text, Spot, Spot) -> T) -> Option<T> {
        let (a, b) = self.canvas.selected()?;
        self.canvas.imp().text.borrow().as_ref().map(|t| f(t, a, b))
    }

    fn copy_words(&self) {
        if let Some(t) = self.with_words(Text::text) {
            self.page.clipboard().set_text(&t);
            self.say("Text Copied");
        }
    }

    fn done_with(&self, r: Option<Result<(), String>>) {
        if let Some(Err(e)) = r {
            self.say(&e);
        }
    }

    fn wire_text(self: &Rc<Self>, copy: &gtk::Button, search: &gtk::Button, translate: &gtk::Button) {
        let on = |b: &gtk::Button, f: fn(&Rc<Viewer>)| {
            let me = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(v) = me.upgrade() {
                    f(&v);
                }
            });
        };
        let me = Rc::downgrade(self);
        self.canvas.imp().access.replace(Some(Access::new(&self.canvas, move |what| {
            if let Some(v) = me.upgrade() {
                v.select(what);
            }
        })));
        let all: [fn(&Rc<Viewer>); 3] = [|v| v.copy_words(), |v| v.done_with(v.with_words(Text::text).map(|t| text::search(&t))), Viewer::translate];
        [copy, search, translate].into_iter().zip(all).for_each(|(b, f)| on(b, f));
        let menu = all.map(|f| {
            let me = Rc::downgrade(self);
            Rc::new(move || {
                if let Some(v) = me.upgrade() {
                    f(&v);
                }
            }) as Rc<dyn Fn()>
        });
        lens::menu(&self.canvas, menu, self.sayer());
    }

    fn sayer(self: &Rc<Self>) -> Rc<dyn Fn(&str)> {
        let me = Rc::downgrade(self);
        Rc::new(move |t| {
            if let Some(v) = me.upgrade() {
                v.say(t);
            }
        })
    }

    /// What is selected, in its place in the picture.
    pub fn translate(self: &Rc<Self>) {
        let Some((texture, _)) = self.canvas.shown() else { return };
        let pixels = async move { gio::spawn_blocking(move || text::pixels(&texture)).await.ok() };
        let me = Rc::downgrade(self);
        lens::translate(&self.canvas, pixels, self.sayer(), Rc::new(move || {
            if let Some(v) = me.upgrade() {
                v.show_bar();
            }
        }));
    }

    /// Escape: first what is selected, or came off the picture, goes.
    pub fn leave_text(&self) -> bool {
        if self.canvas.lifted().is_some() || self.canvas.rings() {
            self.put_back();
            return true;
        }
        let some = self.canvas.selected().is_some();
        self.select(None);
        some
    }

    fn turn(&self) {
        self.clear_table();
        self.canvas.turn(1);
        self.show_percent();
    }

    // ---- an object of the picture (lift.rs)

    fn show_lift_bar(&self) {
        let some = self.canvas.lifted().is_some();
        self.lift_bar.set_visible(some);
        self.lift_bar.set_reveal_child(some);
    }

    /// The object goes back into the picture.
    pub fn put_back(&self) {
        self.hold.asked.set(self.hold.asked.get().wrapping_add(1));
        self.hold.file.replace(None);
        self.canvas.lift(None);
        self.canvas.clear_ring();
        self.show_lift_bar();
    }

    /// Another picture, or held in another way.
    fn clear_table(&self) {
        for t in [&self.hold.perhaps, &self.hold.tidy] {
            if let Some(t) = t.take() {
                t.remove();
            }
        }
        self.hold.down.set(false);
        self.hold.table.replace(None);
        self.put_back();
    }

    /// The picture that can be cut now, on its table.
    fn table(self: &Rc<Self>) -> Option<(gdk::Texture, Table)> {
        let still = self.canvas.picture().is_some_and(|p| p.frames.len() == 1);
        let (texture, turn) = self.canvas.shown().filter(|_| still && lift::available())?;
        if let Some(t) = self.hold.tidy.take() {
            t.remove();
        }
        let me = Rc::downgrade(self);
        self.hold.tidy.replace(Some(glib::timeout_add_local_once(TIDY, move || {
            if let Some(v) = me.upgrade() {
                v.hold.tidy.replace(None);
                v.hold.table.replace(None);
            }
        })));
        let table = self.hold.table.borrow_mut().get_or_insert_with(|| Table::new(turn)).clone();
        Some((texture, table))
    }

    /// The picture is looked at, so that cutting takes no time. False: it is
    /// none to cut.
    fn look_at_it(self: &Rc<Self>) -> bool {
        let Some((texture, table)) = self.table() else { return false };
        gio::spawn_blocking(move || {
            if let Err(e) = table.prepare(&texture) {
                eprintln!("cut-out: {e}");
            }
        });
        true
    }

    /// The pointer went down.
    fn perhaps_hold(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        let t = glib::timeout_add_local_once(PERHAPS, move || {
            if let Some(v) = me.upgrade() {
                v.hold.perhaps.replace(None);
                v.look_at_it();
            }
        });
        if let Some(t) = self.hold.perhaps.replace(Some(t)) {
            t.remove();
        }
    }

    fn no_hold(&self) {
        if let Some(t) = self.hold.perhaps.take() {
            t.remove();
        }
    }

    /// It is held on what is at this place: that comes off. Nothing happens
    /// where there is no object.
    pub fn hold(self: &Rc<Self>, x: f64, y: f64) {
        let at = self.canvas.in_held(x, y);
        let (w, h) = self.canvas.size();
        if !(0.0..w).contains(&at.0) || !(0.0..h).contains(&at.1) {
            return;
        }
        if self.lift_out(What::At(at)) {
            self.hold.down.set(true);
            self.hold.fresh.set(true);
        }
    }

    /// The pointer is on its way around something. False: this picture is none
    /// to cut.
    fn begin_ring(self: &Rc<Self>, from: (f64, f64)) -> bool {
        if !self.look_at_it() {
            return false;
        }
        self.put_back();
        self.canvas.ring_to(from.0, from.1);
        true
    }

    /// The pointer is up: what the line goes around comes off. The line stays
    /// until it does.
    fn end_ring(self: &Rc<Self>) {
        let line = self.canvas.ring();
        if !lift::goes_around(&line, self.canvas.scale()) {
            return self.canvas.clear_ring();
        }
        // (that was no drag over text, should some be found there)
        self.canvas.imp().went.set(None);
        if self.lift_out(What::Around(line.clone())) {
            self.canvas.imp().ring.replace(line.iter().chain(line.first()).copied().collect());
            self.canvas.queue_draw();
        }
    }

    fn lift_out(self: &Rc<Self>, what: What) -> bool {
        let Some((texture, table)) = self.table() else { return false };
        self.slides.set_active(false);
        self.put_back();
        let asked = self.hold.asked.get();
        let (send, pieces) = async_channel::unbounded();
        gio::spawn_blocking(move || {
            let r = table.cut(&texture, &what, |p| {
                let _ = send.send_blocking(p);
            });
            if let Err(e) = r {
                eprintln!("cut-out: {e}");
            }
        });
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(p) = pieces.recv().await {
                let Some(v) = me.upgrade().filter(|v| v.hold.asked.get() == asked) else { return };
                v.select(None);
                let l = Lifted::new(p, v.canvas.lifted().as_ref());
                v.canvas.lift(Some(l));
                v.canvas.clear_ring();
                v.show_lift_bar();
                v.poke();
            }
            if let Some(v) = me.upgrade().filter(|v| v.hold.asked.get() == asked) {
                v.canvas.clear_ring();
            }
            // as sharp as it gets
            let Some((v, l)) = me.upgrade().filter(|v| v.hold.asked.get() == asked).and_then(|v| v.canvas.lifted().map(|l| (v, l))) else { return };
            let name = lift::name(v.current().as_deref());
            drop(v);
            let file = gio::spawn_blocking(move || lift::file(&l.texture, &name)).await.ok().flatten();
            if let Some(v) = me.upgrade().filter(|v| v.hold.asked.get() == asked) {
                v.hold.file.replace(file);
            }
        });
        true
    }

    /// What is lifted goes along with the pointer, to another window.
    fn carry(&self, g: &gtk::GestureDrag, by: (f64, f64)) {
        let (Some(l), Some(surface), Some(device)) = (self.canvas.lifted(), self.canvas.native().and_then(|n| n.surface()), g.current_event_device()) else { return };
        let mut all = vec![gdk::ContentProvider::for_value(&l.texture.to_value())];
        if let Some(f) = &*self.hold.file.borrow() {
            all.insert(0, gdk::ContentProvider::for_value(&gdk::FileList::from_array(&[gio::File::for_path(f)]).to_value()));
        }
        g.set_state(gtk::EventSequenceState::Denied);
        let Some(drag) = gdk::Drag::begin(&surface, &device, &gdk::ContentProvider::new_union(&all), gdk::DragAction::COPY, -by.0, -by.1) else { return };
        if let Some(i) = l.icon() {
            gtk::DragIcon::set_from_paintable(&drag, &i, i.intrinsic_width() / 2, i.intrinsic_height() / 2);
        }
        self.put_back();
        // (the drag is over once nobody has it any longer)
        let kept = RefCell::new(Some(drag.clone()));
        drag.connect_dnd_finished(move |_| {
            kept.take();
        });
    }

    fn save_lifted(self: &Rc<Self>) {
        let Some(l) = self.canvas.lifted() else { return };
        let dialog = gtk::FileDialog::builder().title("Save Cut-out").initial_name(lift::name(self.current().as_deref())).build();
        if let Some(d) = glib::user_special_dir(glib::UserDirectory::Pictures) {
            dialog.set_initial_folder(Some(&gio::File::for_path(d)));
        }
        let (me, window) = (Rc::downgrade(self), self.page.root().and_downcast::<gtk::Window>());
        glib::spawn_future_local(async move {
            let Ok(to) = dialog.save_future(window.as_ref()).await else { return };
            if let Some(v) = me.upgrade() {
                v.save_to(l, to);
            }
        });
    }

    pub fn save_to(self: &Rc<Self>, l: Lifted, to: gio::File) {
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || to.replace_contents(&l.texture.save_to_png_bytes(), None, false, gio::FileCreateFlags::NONE, gio::Cancellable::NONE)).await;
            let Some(v) = me.upgrade() else { return };
            match r {
                Ok(Ok(_)) => {
                    v.put_back();
                    v.say("Cut-out Saved");
                }
                Ok(Err(e)) => v.say(e.message()),
                Err(_) => v.say("Saving it failed"),
            }
        });
    }

    fn look_up(self: &Rc<Self>) {
        let Some(l) = self.canvas.lifted() else { return };
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || lift::asking(&l.texture)).await.unwrap_or_else(|_| Err("Looking it up failed".into()));
            let Some(v) = me.upgrade() else { return };
            match r.and_then(|uri| text::show_page(&uri)) {
                Ok(()) => v.put_back(),
                Err(e) => v.say(&e),
            }
        });
    }

    fn wire_lift(self: &Rc<Self>, buttons: [gtk::Button; 3]) {
        let all: [fn(&Rc<Viewer>); 3] = [|v| v.copy(), Viewer::save_lifted, Viewer::look_up];
        let actions = gio::SimpleActionGroup::new();
        for ((b, name), f) in buttons.into_iter().zip(["copy", "save", "look-up"]).zip(all) {
            let a = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(v) = me.upgrade() {
                    f(&v);
                }
            });
            actions.add_action(&a);
            b.set_action_name(Some(&format!("lift.{name}")));
        }
        self.page.insert_action_group("lift", Some(&actions));

        let long = gtk::GestureLongPress::new();
        let me = Rc::downgrade(self);
        long.connect_begin(move |_, _| {
            if let Some(v) = me.upgrade() {
                v.perhaps_hold();
            }
        });
        let me = Rc::downgrade(self);
        long.connect_cancelled(move |_| {
            if let Some(v) = me.upgrade() {
                v.no_hold();
            }
        });
        let me = Rc::downgrade(self);
        long.connect_end(move |_, _| {
            if let Some(v) = me.upgrade() {
                v.no_hold();
            }
        });
        let me = Rc::downgrade(self);
        long.connect_pressed(move |_, x, y| {
            // (on what is lifted already: it is dragged)
            if let Some(v) = me.upgrade().filter(|v| !v.canvas.over_lifted(x, y) && !v.canvas.rings()) {
                v.hold(x, y);
            }
        });
        self.canvas.add_controller(long);
    }

    fn middle(&self, x: f64, y: f64) -> (f64, f64) {
        (x - self.canvas.width() as f64 / 2.0, y - self.canvas.height() as f64 / 2.0)
    }

    pub fn zoom(&self, by: f64, at: (f64, f64)) {
        self.canvas.zoom(by, at);
        self.show_percent();
    }

    fn fit_or_full(&self, at: (f64, f64)) {
        if self.canvas.fits() { self.canvas.full_size(at) } else { self.canvas.fit() }
        self.show_percent();
    }

    pub fn trash(self: &Rc<Self>) {
        let Some(path) = self.current() else { return };
        if let Err(e) = gio::File::for_path(&path).trash(gio::Cancellable::NONE) {
            return self.say(e.message());
        }
        self.say("Moved to the Trash");
        self.files.borrow_mut().retain(|p| *p != path);
        if self.files.borrow().is_empty() {
            self.back.emit_clicked();
        } else {
            self.go(self.at.get());
        }
    }

    fn details(&self) {
        let Some(path) = self.current() else { return };
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        let row = |name: &str, value: &str| list.append(&adw::ActionRow::builder().title(name).subtitle(value).use_markup(false).css_classes(["property"]).subtitle_selectable(true).build());
        row("Name", &path.file_name().unwrap_or_default().to_string_lossy());
        row("Folder", &path.parent().unwrap_or(&path).to_string_lossy());
        let (w, h) = self.canvas.size();
        if w > 0.0 {
            row("Size", &format!("{w} × {h}"));
        }
        if let Ok(m) = path.metadata() {
            row("File Size", &glib::format_size(m.len()));
            if let Some(t) = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).and_then(|d| glib::DateTime::from_unix_local(d.as_secs() as i64).ok()).and_then(|d| d.format("%x %H:%M").ok()) {
                row("Changed", &t);
            }
        }
        let bar = adw::ToolbarView::new();
        bar.add_top_bar(&adw::HeaderBar::new());
        list.set_margin_start(12);
        list.set_margin_end(12);
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).valign(gtk::Align::Start).margin_bottom(18).build();
        all.append(&list);
        let tags = splash_tags::group(&path, true);
        tags.set_margin_start(12);
        tags.set_margin_end(12);
        all.append(&tags);
        bar.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(&all).build()));
        adw::Dialog::builder().title("Details").content_width(400).child(&bar).build().present(Some(&self.page));
    }

    fn copy(&self) {
        if let Some(l) = self.canvas.lifted() {
            let _ = self.page.clipboard().set_content(Some(&gdk::ContentProvider::for_value(&l.texture.to_value())));
            self.put_back();
            return self.say("Cut-out Copied");
        }
        if self.canvas.selected().is_some() {
            return self.copy_words();
        }
        let t = self.canvas.imp().picture.borrow().as_ref().map(|p| p.frames[0].0.clone());
        if let (Some(t), Some(path)) = (t, self.current()) {
            // the file for Files, the picture for an editor
            let files = gdk::ContentProvider::for_value(&gdk::FileList::from_array(&[gio::File::for_path(path)]).to_value());
            let _ = self.page.clipboard().set_content(Some(&gdk::ContentProvider::new_union(&[files, gdk::ContentProvider::for_value(&t.to_value())])));
            self.say("Copied");
        }
    }

    pub fn in_menu(&self) -> bool {
        self.more.is_active()
    }

    /// Keys, wherever the focus is on the page. False: not one of ours.
    pub fn key(self: &Rc<Self>, key: gdk::Key) -> bool {
        match key.to_lower() {
            gdk::Key::Left | gdk::Key::Page_Up | gdk::Key::BackSpace => self.step(-1),
            gdk::Key::Right | gdk::Key::Page_Down | gdk::Key::space => self.step(1),
            gdk::Key::Home => self.go(0),
            gdk::Key::End => self.go(usize::MAX),
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => self.zoom(1.25, (0.0, 0.0)),
            gdk::Key::minus | gdk::Key::KP_Subtract => self.zoom(0.8, (0.0, 0.0)),
            gdk::Key::_0 | gdk::Key::KP_0 => {
                self.canvas.fit();
                self.show_percent();
            }
            gdk::Key::_1 | gdk::Key::KP_1 => {
                self.canvas.full_size((0.0, 0.0));
                self.show_percent();
            }
            gdk::Key::r => {
                self.turn();
            }
            gdk::Key::F5 => self.slides.set_active(!self.slides.is_active()),
            gdk::Key::Delete => self.trash(),
            _ => return false,
        }
        self.poke();
        true
    }

    fn wire(self: &Rc<Self>, over: &gtk::Overlay, out: &gtk::Button, closer: &gtk::Button, turn: &gtk::Button) {
        let on = |b: &gtk::Button, f: fn(&Rc<Viewer>)| {
            let me = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(v) = me.upgrade() {
                    f(&v);
                }
            });
        };
        on(&self.previous, |v| v.step(-1));
        on(&self.next, |v| v.step(1));
        on(out, |v| v.zoom(0.8, (0.0, 0.0)));
        on(closer, |v| v.zoom(1.25, (0.0, 0.0)));
        on(&self.percent, |v| v.fit_or_full((0.0, 0.0)));
        on(turn, |v| {
            v.turn();
        });
        let me = Rc::downgrade(self);
        self.slides.connect_toggled(move |b| {
            let playing = b.is_active();
            b.set_icon_name(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
            if let Some(v) = me.upgrade() {
                v.next_slide();
                if !playing {
                    v.look_for_text();
                }
            }
        });

        let actions = gio::SimpleActionGroup::new();
        let act = |name: &str, f: fn(&Rc<Viewer>)| {
            let a = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(v) = me.upgrade() {
                    f(&v);
                }
            });
            actions.add_action(&a);
        };
        act("copy", |v| v.copy());
        act("details", |v| v.details());
        act("trash", |v| v.trash());
        act("show", |v| {
            if let Some(p) = v.current() {
                gtk::FileLauncher::new(Some(&gio::File::for_path(p))).open_containing_folder(v.page.root().and_downcast::<gtk::Window>().as_ref(), gio::Cancellable::NONE, |_| {});
            }
        });
        self.page.insert_action_group("viewer", Some(&actions));

        // the size on the button follows the window
        let me = Rc::downgrade(self);
        self.canvas.add_tick_callback({
            let last = Cell::new((0, 0));
            move |c, _| {
                if last.replace((c.width(), c.height())) != (c.width(), c.height()) {
                    if let Some(v) = me.upgrade() {
                        v.show_percent();
                    }
                }
                glib::ControlFlow::Continue
            }
        });

        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(v) = me.upgrade().filter(|v| v.pointer.replace((x, y)) != (x, y)) {
                v.poke();
            }
        });
        over.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let me = Rc::downgrade(self);
        scroll.connect_scroll(move |s, dx, dy| {
            let Some(v) = me.upgrade() else { return glib::Propagation::Proceed };
            // two fingers move a picture, a wheel zooms
            if s.unit() == gdk::ScrollUnit::Surface && !s.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                let (x, y) = v.canvas.imp().pan.get();
                v.canvas.pan_to(x - dx, y - dy);
            } else {
                let dy = if s.unit() == gdk::ScrollUnit::Surface { dy / 40.0 } else { dy };
                let (x, y) = v.pointer.get();
                v.zoom(1.15f64.powf(-dy), v.middle(x, y));
            }
            glib::Propagation::Stop
        });
        self.canvas.add_controller(scroll);

        let pinch = gtk::GestureZoom::new();
        let last = Rc::new(Cell::new(1.0));
        let l = last.clone();
        let me = Rc::downgrade(self);
        pinch.connect_begin(move |_, _| {
            l.set(1.0);
            if let Some(v) = me.upgrade() {
                v.canvas.clear_ring();
            }
        });
        let me = Rc::downgrade(self);
        pinch.connect_scale_changed(move |g, s| {
            if let (Some(v), Some((x, y))) = (me.upgrade(), g.bounding_box_center()) {
                v.zoom(s / last.replace(s), v.middle(x, y));
            }
        });
        self.canvas.add_controller(pinch);

        let drag = gtk::GestureDrag::new();
        let me = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(v) = me.upgrade() {
                v.hold.down.set(false);
                v.hold.fresh.set(false);
                v.hold.from.set((x, y));
                v.hold.way.replace(vec![(x, y)]);
                if v.canvas.over_lifted(x, y) {
                    v.hold.down.set(true);
                    return;
                }
                v.put_back();
                v.canvas.drag_from(x, y);
                v.show_bar();
                v.canvas.grab_focus();
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            if let Some(v) = me.upgrade() {
                let (x, y) = v.hold.from.get();
                let (to, moved) = ((x + dx, y + dy), dx.hypot(dy) >= MOVED);
                let held = v.hold.down.get();
                if held {
                    if !moved && v.hold.way.borrow().len() < 2 {
                        return;
                    }
                    if let Some(l) = v.canvas.lifted() {
                        v.hold.way.borrow_mut().push(to);
                        // away with it, to another window, or around something?
                        // (nobody takes the floor along)
                        let out = !v.canvas.contains(to.0, to.1);
                        let around = if !v.hold.fresh.get() || out { Some(false) } else if l.wide(v.canvas.size()) { Some(true) } else { lift::bends(&v.hold.way.borrow()) };
                        match around {
                            None => return,
                            Some(false) => {
                                v.hold.down.set(false);
                                return v.carry(g, (dx, dy));
                            }
                            Some(true) => {}
                        }
                    }
                    // (or gone on before it came off)
                    v.hold.down.set(false);
                }
                // text is selected. Beside it, a picture that does not move, or
                // that was held first, gets a line around something
                let text = v.canvas.imp().from.get().1.is_some();
                let finger = g.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
                if text {
                    if held {
                        v.put_back();
                    }
                    v.canvas.clear_ring();
                } else if v.canvas.rings() || (held || (moved && v.canvas.fits() && !finger)) && v.begin_ring((x, y)) {
                    v.hold.way.take().iter().for_each(|p| v.canvas.ring_to(p.0, p.1));
                    v.canvas.ring_to(to.0, to.1);
                    if !v.canvas.fits() {
                        return;
                    }
                }
                v.canvas.drag_to((x, y), to);
                v.show_bar();
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_cancel(move |_, _| {
            if let Some(v) = me.upgrade() {
                v.canvas.clear_ring();
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |g, dx, dy| {
            // a finger over a whole picture: the next one
            let touch = g.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
            if let Some(v) = me.upgrade() {
                v.hold.down.set(false);
                if v.canvas.rings() {
                    return v.end_ring();
                }
            }
            if let Some(v) = me.upgrade().filter(|v| touch && v.canvas.lifted().is_none() && v.canvas.imp().from.get().1.is_none() && v.canvas.fits() && dx.abs() > 80.0 && dx.abs() > dy.abs() * 2.0) {
                v.step(if dx < 0.0 { 1 } else { -1 });
            }
        });
        self.canvas.add_controller(drag);

        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |_, n, x, y| {
            let Some(v) = me.upgrade().filter(|_| n > 1) else { return };
            // twice a word, three times its line
            let at = v.canvas.in_picture(x, y);
            let part = v.canvas.imp().text.borrow().as_ref().and_then(|t| if n == 2 { t.word(at) } else { t.line(at) });
            match part {
                Some(p) => v.select(Some(p)),
                None if n == 2 => v.fit_or_full(v.middle(x, y)),
                None => {}
            }
        });
        self.canvas.add_controller(click);
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        for t in [&self.timer, &self.hide, &self.look] {
            if let Some(t) = t.take() {
                t.remove();
            }
        }
    }
}
