//! The page with a picture: zoom, turn, and the other pictures of its folder.

use crate::image::{self, Picture, Turn};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// Full screen: the controls go after this.
const AWAY: Duration = Duration::from_millis(2500);
const CLOSEST: f64 = 20.0;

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
        }
    }

    impl WidgetImpl for Canvas {
        fn snapshot(&self, s: &gtk::Snapshot) {
            let p = self.picture.borrow();
            let Some((t, _)) = p.as_ref().and_then(|p| p.frames.get(self.frame.get())) else { return };
            let me = self.obj();
            let (scale, turn, (x, y)) = (me.scale(), self.turn.get(), self.pan.get());
            let (w, h) = ((t.width() as f64 * scale) as f32, (t.height() as f64 * scale) as f32);
            s.translate(&graphene::Point::new((me.width() as f64 / 2.0 + x) as f32, (me.height() as f64 / 2.0 + y) as f32));
            s.rotate(90.0 * turn.quarters as f32);
            if turn.mirrored {
                s.scale(-1.0, 1.0);
            }
            // from close by, the pixels are what one wants to see
            let filter = if scale * me.scale_factor() as f64 > 4.0 { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
            s.append_scaled_texture(t, filter, &graphene::Rect::new(-w / 2.0, -h / 2.0, w, h));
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
    fn new() -> Canvas {
        glib::Object::builder().property("hexpand", true).property("vexpand", true).property("focusable", true).property("overflow", gtk::Overflow::Hidden).property("accessible-role", gtk::AccessibleRole::Img).build()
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

    /// Of the picture as it is held; zero without one.
    pub fn size(&self) -> (f64, f64) {
        let p = self.imp().picture.borrow();
        let (w, h) = p.as_ref().map_or((0, 0), |p| (p.frames[0].0.width(), p.frames[0].0.height()));
        if self.imp().turn.get().quarters % 2 == 1 { (h.into(), w.into()) } else { (w.into(), h.into()) }
    }

    fn whole(&self) -> f64 {
        let (w, h) = self.size();
        (self.width() as f64 / w.max(1.0)).min(self.height() as f64 / h.max(1.0)).min(self.real())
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
        let controls = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::Crossfade).reveal_child(true).child(&panel).valign(gtk::Align::End).halign(gtk::Align::Center).build();

        let failed = adw::StatusPage::builder().icon_name("image-missing-symbolic").title("This Picture Cannot Be Shown").visible(false).can_target(false).build();
        let busy = gtk::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).visible(false).can_target(false).build();
        let over = gtk::Overlay::builder().child(&canvas).css_classes(["picture"]).build();
        for w in [failed.upcast_ref::<gtk::Widget>(), busy.upcast_ref(), controls.upcast_ref(), header.upcast_ref()] {
            over.add_overlay(w);
        }
        let page = adw::ToastOverlay::new();
        page.set_child(Some(&over));

        let v = Rc::new(Viewer {
            page, canvas, back, fullscreen, title, percent, slides, files: RefCell::default(), at: Cell::new(0), seconds: Cell::new(5), controls, header, previous, next, failed, busy, ready: RefCell::default(), reading: RefCell::default(), timer: RefCell::default(), hide: RefCell::default(), pointer: Cell::new((-1.0, -1.0)), more,
        });
        v.wire(&over, &out, &closer, &turn);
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

    fn show_ready(&self) {
        let path = self.current();
        let r = self.ready.borrow().iter().find(|(p, _)| Some(p) == path.as_ref()).map(|(_, r)| r.clone());
        self.busy.set_visible(r.is_none());
        self.busy.set_spinning(r.is_none());
        self.failed.set_visible(matches!(r, Some(Err(_))));
        match r {
            Some(Ok(p)) => self.canvas.show(Some(p)),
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
        self.canvas.show(None);
        self.ready.borrow_mut().clear();
        self.files.borrow_mut().clear();
        for t in [&self.timer, &self.hide] {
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
        self.canvas.set_cursor(None);
        if let Some(t) = self.hide.take() {
            t.remove();
        }
        let me = Rc::downgrade(self);
        self.hide.replace(Some(glib::timeout_add_local_once(AWAY, move || {
            let Some(v) = me.upgrade() else { return };
            v.hide.replace(None);
            let over = |w: &gtk::Revealer| w.state_flags().contains(gtk::StateFlags::PRELIGHT);
            if !v.is_full() || v.more.is_active() || over(&v.controls) || over(&v.header) {
                return;
            }
            v.controls.set_reveal_child(false);
            v.header.set_reveal_child(false);
            v.canvas.set_cursor(gdk::Cursor::from_name("none", None).as_ref());
        })));
    }

    fn say(&self, text: &str) {
        self.page.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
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
        list.set_margin_bottom(18);
        list.set_valign(gtk::Align::Start);
        bar.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(&list).build()));
        adw::Dialog::builder().title("Details").content_width(400).child(&bar).build().present(Some(&self.page));
    }

    fn copy(&self) {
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
                self.canvas.turn(1);
                self.show_percent();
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
            v.canvas.turn(1);
            v.show_percent();
        });
        let me = Rc::downgrade(self);
        self.slides.connect_toggled(move |b| {
            let playing = b.is_active();
            b.set_icon_name(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
            if let Some(v) = me.upgrade() {
                v.next_slide();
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
        pinch.connect_begin(move |_, _| l.set(1.0));
        let me = Rc::downgrade(self);
        pinch.connect_scale_changed(move |g, s| {
            if let (Some(v), Some((x, y))) = (me.upgrade(), g.bounding_box_center()) {
                v.zoom(s / last.replace(s), v.middle(x, y));
            }
        });
        self.canvas.add_controller(pinch);

        let drag = gtk::GestureDrag::new();
        let from = Rc::new(Cell::new((0.0, 0.0)));
        let (me, f) = (Rc::downgrade(self), from.clone());
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(v) = me.upgrade() {
                f.set(v.canvas.imp().pan.get());
                v.canvas.grab_focus();
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some(v) = me.upgrade() {
                v.canvas.pan_to(from.get().0 + dx, from.get().1 + dy);
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |g, dx, dy| {
            // a finger over a whole picture: the next one
            let touch = g.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
            if let Some(v) = me.upgrade().filter(|v| touch && v.canvas.fits() && dx.abs() > 80.0 && dx.abs() > dy.abs() * 2.0) {
                v.step(if dx < 0.0 { 1 } else { -1 });
            }
        });
        self.canvas.add_controller(drag);

        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |_, n, x, y| {
            if let Some(v) = me.upgrade().filter(|_| n == 2) {
                v.fit_or_full(v.middle(x, y));
            }
        });
        self.canvas.add_controller(click);
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        for t in [&self.timer, &self.hide] {
            if let Some(t) = t.take() {
                t.remove();
            }
        }
    }
}
