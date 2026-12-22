//! The media centre: Home has what you looked at last, Online YouTube, and
//! Gallery the videos, music, pictures and playlists of this computer.

use crate::account::{self, Feed};
use crate::history::{self, History};
use crate::library::{self, Item};
use crate::player::clock;
use crate::playlists::{Entry, Place, Playlist, Store};
use crate::web::{self, Ask, Video};
use crate::youtube::{self, Filter, Found, Next, Page, Who};
use adw::prelude::*;
use gtk::subclass::prelude::ObjectSubclassIsExt;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const WIDTH: i32 = 220;
/// Cards in a row of the start page.
const ROW: usize = 12;
/// How long YouTube's pages are good for.
const FRESH: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    File(PathBuf),
    Web(String),
}

/// What a card is, and so what a click does.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Play,
    Album(PathBuf),
    List(Place),
    Picture,
    Channel(Who),
}

/// One thing to play or look at.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub what: What,
    pub title: String,
    pub subtitle: String,
    pub source: Source,
    pub uris: Vec<String>,
    /// 0 to 1, of what was watched
    pub progress: f64,
    pub length: String,
    pub square: bool,
    /// the channel it is from; its picture is not always known
    pub by: Option<Who>,
    /// "2.5M views · 1 year ago"
    pub about: String,
}

impl Default for Card {
    fn default() -> Card {
        Card { what: What::Play, title: String::new(), subtitle: String::new(), source: Source::Web(String::new()), uris: vec![], progress: 0.0, length: String::new(), square: false, by: None, about: String::new() }
    }
}

impl Card {
    /// Tells it from the others.
    fn key(&self) -> String {
        match &self.what {
            What::Channel(w) => w.id.clone(),
            What::List(p) => format!("{p:?}"),
            _ => self.uris.first().cloned().unwrap_or_default(),
        }
    }

    /// For a playlist; empty for what cannot be in one.
    pub fn entries(&self) -> Vec<Entry> {
        let picture = match &self.source {
            Source::Web(u) => u.clone(),
            Source::File(_) => String::new(),
        };
        match (&self.what, self.uris.as_slice()) {
            (What::Play, [one]) => vec![Entry { uri: one.clone(), title: self.title.clone(), artist: if picture.is_empty() { String::new() } else { self.subtitle.clone() }, picture, ..Default::default() }],
            (What::Album(_), all) => all.iter().filter_map(|u| gio::File::for_uri(u).path()).map(|p| Entry::file(&p)).collect(),
            _ => Vec::new(),
        }
    }
}

/// A picture to make: what of, and whether it is for the large card.
type Job = (Source, bool, async_channel::Sender<Option<PathBuf>>);

/// Threads that make pictures, a few at a time.
pub struct Pictures(mpsc::Sender<Job>);

impl Pictures {
    fn new() -> Pictures {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..3 {
            let rx = rx.clone();
            std::thread::spawn(move || loop {
                let job = match rx.lock() {
                    Ok(r) => r.recv(),
                    Err(_) => return,
                };
                let Ok((source, large, reply)) = job else { return };
                // scrolled away in the meantime
                if reply.is_closed() {
                    continue;
                }
                let _ = reply.send_blocking(match &source {
                    Source::File(p) => library::picture(p, large),
                    // YouTube has larger ones under another name
                    Source::Web(u) => Some(u).filter(|_| large).and_then(|u| u.strip_prefix("https://i.ytimg.com/vi/")?.split('/').next()).and_then(|id| library::download(&format!("https://i.ytimg.com/vi/{id}/maxresdefault.jpg"))).or_else(|| library::download(u)),
                });
            });
        }
        Pictures(tx)
    }
}

/// What the window does with a card: opening it, and its menu.
pub struct Hands {
    pub open: Box<dyn Fn(&Card)>,
    pub menu: Box<dyn Fn(&Card, &gtk::Widget, f64, f64)>,
}

/// Shows a picture in `view` when it is there. Dropping what this returns
/// does not stop it; `abort` does.
pub fn show_picture(pictures: &Pictures, source: &Source, large: bool, view: &gtk::Picture, done: impl FnOnce() + 'static) -> glib::JoinHandle<()> {
    let view = view.downgrade();
    fetch(pictures, source, large, move |t| {
        if let Some(view) = view.upgrade() {
            view.set_paintable(Some(t));
            done();
        }
    })
}

/// The picture of a channel.
pub fn show_avatar(pictures: &Pictures, address: &str, view: &adw::Avatar) -> glib::JoinHandle<()> {
    let view = view.downgrade();
    fetch(pictures, &Source::Web(address.into()), false, move |t| {
        if let Some(view) = view.upgrade() {
            view.set_custom_image(Some(t));
        }
    })
}

fn fetch(pictures: &Pictures, source: &Source, large: bool, f: impl FnOnce(&gdk::Texture) + 'static) -> glib::JoinHandle<()> {
    let (tx, rx) = async_channel::bounded(1);
    let _ = pictures.0.send((source.clone(), large, tx));
    glib::spawn_future_local(async move {
        let Ok(Some(path)) = rx.recv().await else { return };
        if let Ok(t) = gdk::Texture::from_filename(path) {
            f(&t);
        }
    })
}

mod imp {
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk::{glib, Orientation};

    /// As wide as it is told, and then as high as what is in it needs. Labels
    /// that wrap do not know that by themselves in a row that scrolls.
    #[derive(Default)]
    pub struct Narrow(pub std::cell::Cell<i32>);

    #[glib::object_subclass]
    impl ObjectSubclass for Narrow {
        const NAME: &'static str = "SplashMediaNarrow";
        type Type = super::Narrow;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Narrow {}

    impl LayoutManagerImpl for Narrow {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, w: &gtk::Widget, o: Orientation, _: i32) -> (i32, i32, i32, i32) {
            let width = self.0.get();
            match (o, w.first_child()) {
                (Orientation::Vertical, Some(c)) => {
                    let (least, natural, ..) = c.measure(o, width);
                    (least, natural, -1, -1)
                }
                (Orientation::Horizontal, _) => (width, width, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn allocate(&self, w: &gtk::Widget, width: i32, height: i32, _: i32) {
            if let Some(c) = w.first_child() {
                c.allocate(width, height, -1, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct Narrow(ObjectSubclass<imp::Narrow>) @extends gtk::LayoutManager;
}

/// YouTube's sign, as the other symbols: a triangle in a screen.
fn youtube_sign() -> gtk::DrawingArea {
    let d = gtk::DrawingArea::builder().content_width(18).content_height(14).valign(gtk::Align::Center).build();
    d.set_draw_func(|d, c, w, h| {
        let (w, h, r) = (w as f64, h as f64, 3.5);
        let colour = d.color();
        c.set_source_rgba(colour.red().into(), colour.green().into(), colour.blue().into(), colour.alpha().into());
        c.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
        let quarter = std::f64::consts::FRAC_PI_2;
        for (i, (x, y)) in [(w - r, r), (w - r, h - r), (r, h - r), (r, r)].into_iter().enumerate() {
            c.arc(x, y, r, quarter * (i as f64 - 1.0), quarter * i as f64);
        }
        c.close_path();
        c.move_to(w * 0.4, h * 0.27);
        c.line_to(w * 0.7, h * 0.5);
        c.line_to(w * 0.4, h * 0.73);
        c.close_path();
        let _ = c.fill();
    });
    d
}

/// Where something is from and what it is, in symbols.
fn signs(c: &Card) -> gtk::Box {
    let b = gtk::Box::builder().spacing(6).css_classes(["signs"]).halign(gtk::Align::Start).valign(gtk::Align::Start).tooltip_text(c.says()).build();
    if c.online() {
        b.append(&youtube_sign());
    } else {
        b.append(&gtk::Image::from_icon_name("computer-symbolic"));
    }
    b.append(&gtk::Image::from_icon_name(c.icon()));
    b
}

/// The buttons that choose a part of a page.
pub fn parts(titles: &[&str]) -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let all = gtk::Box::builder().css_classes(["linked"]).halign(gtk::Align::Center).margin_top(6).margin_bottom(6).build();
    let buttons: Vec<_> = titles.iter().map(|t| gtk::ToggleButton::with_label(t)).collect();
    buttons.iter().for_each(|b| all.append(b));
    (all, buttons)
}

/// Recommended, Subscriptions, Playlists.
const FEEDS: usize = 3;

const NO_ACCOUNT: &str = "Find videos, channels and playlists. Sign in to Google in Settings to see your recommendations, subscriptions and playlists here; signing in on youtube.com in your default browser works too.";

pub struct Home {
    pub page: adw::ToolbarView,
    pub header: adw::HeaderBar,
    pub stack: adw::ViewStack,
    pub videos: gio::ListStore,
    pub music: gio::ListStore,
    pub images: gio::ListStore,
    pub lists: gio::ListStore,
    pub found: gio::ListStore,
    results: Rc<Endless>,
    pub filters: Filters,
    /// the search that is shown
    asked: RefCell<String>,
    /// what the start page has
    shown: RefCell<Vec<(&'static str, Vec<Card>)>>,
    pub search: gtk::SearchEntry,
    pub start: gtk::Box,
    pub web_pages: gtk::Stack,
    /// Videos, Music, Pictures, Playlists
    pub gallery: gtk::Stack,
    pub gallery_buttons: Vec<gtk::ToggleButton>,
    pub store: Store,
    /// signed in to YouTube
    pub signed_in: Cell<bool>,
    /// where playlists can be made
    new_list: gtk::Button,
    /// Recommended, Subscriptions, Playlists: only when signed in
    pub feeds: gtk::Box,
    pub feed_buttons: Vec<gtk::ToggleButton>,
    feed_cards: RefCell<[Vec<Card>; FEEDS]>,
    feed_error: RefCell<Option<String>>,
    feeds_read: Cell<Option<Instant>>,
    feeds_busy: Cell<bool>,
    accounts: gtk::Button,
    start_pages: gtk::Stack,
    pages: Vec<(gtk::Stack, gio::ListStore)>,
    web_status: adw::StatusPage,
    history: Rc<History>,
    ask: Ask,
    asking: RefCell<Option<web::Job>>,
    turn: Cell<u32>,
    scanning: Cell<bool>,
    pub hands: Rc<Hands>,
    pub pictures: Rc<Pictures>,
    dirs: (PathBuf, PathBuf, PathBuf),
}

/// The widgets of one card; `fill` gives it something to show.
struct CardView {
    root: gtk::Box,
    size: Narrow,
    avatar: adw::Avatar,
    about: gtk::Label,
    picture: gtk::Picture,
    icon: gtk::Image,
    frame: gtk::Overlay,
    length: gtk::Label,
    progress: gtk::ProgressBar,
    title: gtk::Label,
    subtitle: gtk::Label,
    waiting: RefCell<Vec<glib::JoinHandle<()>>>,
    card: RefCell<Option<Card>>,
}

impl CardView {
    fn new(hands: &Rc<Hands>) -> Rc<CardView> {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let icon = gtk::Image::builder().pixel_size(48).css_classes(["dim-label"]).build();
        let length = gtk::Label::builder().css_classes(["length", "numeric", "caption"]).halign(gtk::Align::End).valign(gtk::Align::End).build();
        let progress = gtk::ProgressBar::builder().valign(gtk::Align::End).css_classes(["watched"]).build();
        // the picture lies over an empty box: its own size does not count
        let frame = gtk::Overlay::builder().child(&gtk::Box::new(gtk::Orientation::Horizontal, 0)).css_classes(["cover"]).overflow(gtk::Overflow::Hidden).halign(gtk::Align::Center).build();
        for w in [icon.upcast_ref::<gtk::Widget>(), picture.upcast_ref(), length.upcast_ref(), progress.upcast_ref()] {
            frame.add_overlay(w);
        }
        let label = |classes: &[&str], lines| gtk::Label::builder().xalign(0.0).css_classes(classes).ellipsize(pango::EllipsizeMode::End).wrap(lines > 1).wrap_mode(pango::WrapMode::WordChar).lines(lines).max_width_chars(1).hexpand(true).build();
        let (title, subtitle, about) = (label(&["heading"], 2), label(&["caption", "dim-label"], 1), label(&["caption", "dim-label"], 1));
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
        for l in [&title, &subtitle, &about] {
            words.append(l);
        }
        let avatar = adw::Avatar::builder().size(36).show_initials(true).valign(gtk::Align::Start).build();
        let below = gtk::Box::builder().spacing(10).build();
        below.append(&avatar);
        below.append(&words);
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        all.append(&frame);
        all.append(&below);
        let size: Narrow = glib::Object::new();
        let root = gtk::Box::builder().css_classes(["media-card"]).valign(gtk::Align::Start).halign(gtk::Align::Center).hexpand(false).build();
        root.set_layout_manager(Some(size.clone()));
        root.append(&all);
        let v = Rc::new(CardView { root, size, avatar, about, picture, icon, frame, length, progress, title, subtitle, waiting: RefCell::default(), card: RefCell::default() });
        let menu = {
            let (me, hands) = (Rc::downgrade(&v), hands.clone());
            move |x, y| {
                if let Some(v) = me.upgrade() {
                    let card = v.card.borrow().clone();
                    if let Some(c) = card {
                        (hands.menu)(&c, v.root.upcast_ref(), x, y);
                    }
                }
            }
        };
        // the channel behind a video
        for w in [v.avatar.upcast_ref::<gtk::Widget>(), v.subtitle.upcast_ref()] {
            let click = gtk::GestureClick::new();
            let (me, hands) = (Rc::downgrade(&v), hands.clone());
            click.connect_pressed(move |g, _, _, _| {
                let who = me.upgrade().and_then(|v| v.card.borrow().as_ref().and_then(|c| c.by.clone()));
                if let Some(who) = who {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    (hands.open)(&Card::channel(&who));
                }
            });
            w.add_controller(click);
        }
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let m = menu.clone();
        click.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            m(x, y);
        });
        v.root.add_controller(click);
        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        press.connect_pressed(move |g, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            menu(x, y);
        });
        v.root.add_controller(press);
        v
    }

    /// `row`: as high as the others in a row.
    fn fill(self: &Rc<Self>, c: &Card, pictures: &Pictures, row: bool) {
        self.card.replace(Some(c.clone()));
        let channel = matches!(c.what, What::Channel(_));
        let (w, h) = match c.square {
            true if row => (WIDTH * 9 / 16, WIDTH * 9 / 16),
            true => (170, 170),
            false if channel => (124, 124),
            false if c.what == What::Picture && !row => (WIDTH, WIDTH * 3 / 4),
            false => (WIDTH, WIDTH * 9 / 16),
        };
        self.frame.set_size_request(w, h);
        // (a channel is round, with room for its name)
        self.size.imp().0.set(if channel { WIDTH } else { w });
        self.size.layout_changed();
        if channel { self.frame.add_css_class("round") } else { self.frame.remove_css_class("round") }
        for l in [&self.title, &self.subtitle, &self.about] {
            l.set_xalign(if channel { 0.5 } else { 0.0 });
            l.set_justify(if channel { gtk::Justification::Center } else { gtk::Justification::Left });
        }
        self.title.set_label(&c.title);
        self.root.set_tooltip_text(Some(&c.title));
        // a picture says enough
        self.title.set_visible(c.what != What::Picture);
        self.subtitle.set_label(&c.subtitle);
        self.subtitle.set_visible(!c.subtitle.is_empty() && c.what != What::Picture);
        self.about.set_label(&c.about);
        self.about.set_visible(!c.about.is_empty());
        let known = c.by.as_ref().filter(|b| !b.picture.is_empty());
        self.avatar.set_visible(known.is_some());
        self.avatar.set_custom_image(gdk::Paintable::NONE);
        self.avatar.set_text(known.map(|b| b.name.as_str()));
        let whose = c.by.as_ref().map(|b| format!("Go to {}", b.name));
        for w in [self.avatar.upcast_ref::<gtk::Widget>(), self.subtitle.upcast_ref()] {
            w.set_tooltip_text(whose.as_deref());
            w.set_cursor_from_name(whose.is_some().then_some("pointer"));
        }
        self.length.set_label(&c.length);
        self.length.set_visible(!c.length.is_empty());
        self.progress.set_fraction(c.progress);
        self.progress.set_visible(c.progress > 0.0);
        self.icon.set_icon_name(Some(c.icon()));
        self.icon.set_visible(true);
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.empty();
        let icon = self.icon.clone();
        let mut waiting = vec![show_picture(pictures, &c.source, false, &self.picture, move || icon.set_visible(false))];
        if let Some(b) = known {
            waiting.push(show_avatar(pictures, &b.picture, &self.avatar));
        }
        self.waiting.replace(waiting);
    }

    /// Does not wait for its picture any longer.
    fn empty(&self) {
        self.waiting.take().iter().for_each(|w| w.abort());
    }
}

fn status(icon: &str, title: &str, text: &str) -> adw::StatusPage {
    adw::StatusPage::builder().icon_name(icon).title(title).description(text).build()
}

impl Card {
    pub fn icon(&self) -> &'static str {
        match self.what {
            What::List(_) => "view-list-symbolic",
            What::Picture => "image-x-generic-symbolic",
            What::Channel(_) => "avatar-default-symbolic",
            _ if self.square => "audio-x-generic-symbolic",
            _ => "video-x-generic-symbolic",
        }
    }

    /// On YouTube, not on this computer.
    pub fn online(&self) -> bool {
        match &self.what {
            What::Channel(_) | What::List(Place::YouTube(_)) => true,
            What::Play => self.uris.first().is_some_and(|u| !u.starts_with("file:")),
            _ => false,
        }
    }

    pub fn kind(&self) -> &'static str {
        match &self.what {
            What::List(_) => "Playlist",
            What::Picture => "Picture",
            What::Channel(_) => "Channel",
            What::Album(_) => "Album",
            What::Play if self.square => "Music",
            What::Play => "Video",
        }
    }

    /// "Video · YouTube"
    pub fn says(&self) -> String {
        let youtube = !matches!(self.what, What::Play) || self.uris.first().is_some_and(|u| u.contains("youtube.com/") || u.contains("youtu.be/"));
        format!("{} · {}", self.kind(), if !self.online() { "This Computer" } else if youtube { "YouTube" } else { "Online" })
    }

    pub fn channel(w: &Who) -> Card {
        Card { what: What::Channel(w.clone()), title: w.name.clone(), subtitle: w.about.clone(), source: Source::Web(w.picture.clone()), ..Default::default() }
    }

    pub fn found(f: &Found) -> Card {
        match f {
            Found::Video(v) => online(v),
            Found::Channel(w) => Card::channel(w),
            Found::Playlist(p, by) => {
                let c = Card::list(p);
                let length = if p.count > 0 { c.subtitle.clone() } else { "Playlist".into() };
                Card { subtitle: by.clone(), length, ..c }
            }
        }
    }

    /// What was seen before. None: it is gone.
    fn seen(e: &history::Entry) -> Option<Card> {
        let path = gio::File::for_uri(&e.uri).path();
        if path.as_ref().is_some_and(|p| !p.exists()) {
            return None;
        }
        let source = if e.picture.is_empty() { path.clone().map_or(Source::Web(String::new()), Source::File) } else { source(&e.picture) };
        let what = match (e.kind, path) {
            (history::Kind::Video, _) => What::Play,
            (history::Kind::Album, p) => What::Album(p?),
            (history::Kind::Picture, p) => p.map(|_| What::Picture)?,
            (history::Kind::Playlist, Some(p)) => What::List(Place::File(p)),
            (history::Kind::Playlist, None) => What::List(Place::YouTube(e.uri.split_once("list=")?.1.into())),
        };
        let uris = match &what {
            What::Album(p) => library::album(p).iter().map(|p| gio::File::for_path(p).uri().to_string()).collect(),
            _ => vec![e.uri.clone()],
        };
        let progress = if e.unfinished() { e.position / e.duration } else { 0.0 };
        let subtitle = if e.unfinished() { format!("{} left", clock(e.duration - e.position)) } else { e.subtitle.clone() };
        let by = (!e.channel.is_empty()).then(|| Who { id: e.channel.clone(), name: e.subtitle.clone(), ..Default::default() });
        Some(Card { square: matches!(what, What::Album(_)), what, title: e.title.clone(), subtitle, source, uris, progress, by, ..Default::default() })
    }

    pub fn list(p: &Playlist) -> Card {
        let source = if p.picture.is_empty() { p.entries.first().and_then(Entry::path).map_or(Source::Web(String::new()), Source::File) } else { source(&p.picture) };
        let count = if p.count == 1 { "1 item".to_string() } else { format!("{} items", p.count) };
        // YouTube does not always say how many
        let subtitle = if p.count == 0 && matches!(p.place, Place::YouTube(_)) { String::new() } else { count };
        Card { what: What::List(p.place.clone()), title: p.title.clone(), subtitle, source, ..Default::default() }
    }

    /// For what was seen last.
    pub fn remembered(&self) -> Option<history::Entry> {
        let picture = match &self.source {
            Source::File(p) => gio::File::for_path(p).uri().to_string(),
            Source::Web(u) => u.clone(),
        };
        let (kind, uri) = match &self.what {
            What::Play | What::Channel(_) => return None,
            What::Album(p) => (history::Kind::Album, gio::File::for_path(p).uri().to_string()),
            What::Picture => (history::Kind::Picture, self.uris.first()?.clone()),
            What::List(Place::File(p)) => (history::Kind::Playlist, gio::File::for_path(p).uri().to_string()),
            What::List(Place::YouTube(id)) => (history::Kind::Playlist, format!("https://www.youtube.com/playlist?list={id}")),
        };
        Some(history::Entry { uri, title: self.title.clone(), subtitle: self.subtitle.clone(), picture, kind, ..Default::default() })
    }
}

fn source(picture: &str) -> Source {
    match gio::File::for_uri(picture).path() {
        Some(p) => Source::File(p),
        None => Source::Web(picture.into()),
    }
}

fn local(i: &Item, history: &[history::Entry], what: What) -> Card {
    let uris: Vec<String> = i.files.iter().map(|p| gio::File::for_path(p).uri().to_string()).collect();
    let progress = history.iter().find(|e| e.uri == uris[0]).map_or(0.0, |e| e.position / e.duration);
    Card { square: library::kind(&i.files[0]) == Some(library::Kind::Audio), what, title: i.title.clone(), subtitle: i.subtitle.clone(), source: Source::File(i.files[0].clone()), progress, length: if i.files.len() > 1 { i.files.len().to_string() } else { String::new() }, uris, ..Default::default() }
}

fn online(v: &Video) -> Card {
    let by = (!v.channel_id.is_empty()).then(|| Who { id: v.channel_id.clone(), name: v.channel.clone(), picture: v.avatar.clone(), ..Default::default() });
    Card { title: v.title.clone(), subtitle: v.channel.clone(), source: Source::Web(v.picture.clone()), uris: vec![v.url.clone()], length: if v.duration > 0.0 { clock(v.duration) } else { String::new() }, by, about: v.about.clone(), ..Default::default() }
}

type Listing = Result<Page, String>;

/// Cards of YouTube, and more of them when the end comes into sight.
pub struct Endless {
    pub store: gio::ListStore,
    pub view: gtk::Overlay,
    scroller: gtk::ScrolledWindow,
    busy: gtk::Spinner,
    next: RefCell<Option<Next>>,
    /// another list since
    turn: Cell<u32>,
    /// how often there was nothing new
    repeated: Cell<u32>,
    /// whose the videos are goes without saying
    pub one_channel: Cell<bool>,
}

impl Endless {
    pub fn new(pictures: &Rc<Pictures>, hands: &Rc<Hands>) -> Rc<Endless> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let scroller = grid(&store, pictures, hands);
        let busy = gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).css_classes(["osd", "more-coming"]).halign(gtk::Align::Center).valign(gtk::Align::End).margin_bottom(12).visible(false).can_target(false).build();
        let view = gtk::Overlay::builder().child(&scroller).build();
        view.add_overlay(&busy);
        let e = Rc::new(Endless { store, view, scroller, busy, next: RefCell::default(), turn: Cell::new(0), repeated: Cell::new(0), one_channel: Cell::new(false) });
        let a = e.scroller.vadjustment();
        let me = Rc::downgrade(&e);
        a.connect_value_changed(move |_| {
            if let Some(e) = me.upgrade() {
                e.look();
            }
        });
        // a short page: at its end at once
        let me = Rc::downgrade(&e);
        a.connect_changed(move |_| {
            let me = me.clone();
            glib::idle_add_local_once(move || {
                if let Some(e) = me.upgrade() {
                    e.look();
                }
            });
        });
        e
    }

    pub fn show(&self, cards: Vec<Card>, next: Option<Next>) {
        self.turn.set(self.turn.get() + 1);
        self.busy.set_visible(false);
        self.next.replace(next);
        self.repeated.set(0);
        let all: Vec<_> = cards.into_iter().map(|c| self.card(c)).collect();
        self.store.splice(0, self.store.n_items(), &all);
        self.scroller.vadjustment().set_value(0.0);
    }

    fn card(&self, c: Card) -> glib::BoxedAnyObject {
        glib::BoxedAnyObject::new(if self.one_channel.get() && c.by.is_some() { Card { by: None, subtitle: String::new(), ..c } } else { c })
    }

    /// Asks for more when the end is near.
    fn look(self: &Rc<Self>) {
        let a = self.scroller.vadjustment();
        if self.busy.is_visible() || !self.scroller.is_mapped() || a.page_size() < 1.0 || a.upper() - a.value() > a.page_size() * 2.5 {
            return;
        }
        let Some(next) = self.next.borrow().clone() else { return };
        self.busy.set_visible(true);
        let (me, turn) = (Rc::downgrade(self), self.turn.get());
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                // some parts have nothing but Shorts and advertisements
                let mut p = youtube::more(&next)?;
                for _ in 0..4 {
                    let Some(n) = p.more.clone().filter(|_| p.items.is_empty()) else { break };
                    p = youtube::more(&n)?;
                }
                Ok::<Page, String>(p)
            }).await.unwrap_or_else(|_| Err(String::new()));
            if r.is_err() {
                // no connection: not again at once
                glib::timeout_future(Duration::from_secs(4)).await;
            }
            let Some(e) = me.upgrade().filter(|e| e.turn.get() == turn) else { return };
            e.busy.set_visible(false);
            if let Ok(p) = r {
                let known: std::collections::HashSet<String> = e.store.iter::<glib::BoxedAnyObject>().flatten().map(|b| b.borrow::<Card>().key()).collect();
                let new: Vec<_> = p.items.iter().map(Card::found).filter(|c| !known.contains(&c.key())).map(|c| e.card(c)).collect();
                // YouTube repeats itself: that is the end
                let again = e.repeated.get() + 1;
                e.repeated.set(if new.is_empty() { again } else { 0 });
                let nothing = new.is_empty();
                e.next.replace(p.more.filter(|_| e.repeated.get() < 4));
                e.store.extend_from_slice(&new);
                if nothing {
                    e.look();
                }
            }
        });
    }
}

/// Kinds of results, and YouTube's numbers for them.
const KINDS: [(&str, u8); 4] = [("All", 0), ("Videos", 1), ("Channels", 2), ("Playlists", 3)];
const DATES: [(&str, u8); 5] = [("Any Time", 0), ("Today", 2), ("This Week", 3), ("This Month", 4), ("This Year", 5)];
const LENGTHS: [(&str, u8); 4] = [("Any Length", 0), ("Under 4 Minutes", 1), ("4 to 20 Minutes", 3), ("Over 20 Minutes", 2)];
const ORDERS: [(&str, u8); 3] = [("Best Match", 0), ("Newest", 2), ("Most Viewed", 3)];

/// What to search for, above the results.
pub struct Filters {
    pub bar: gtk::Box,
    pub kinds: Vec<gtk::ToggleButton>,
    /// Uploaded, Length, Order
    pub rows: [adw::ComboRow; 3],
    button: gtk::MenuButton,
}

impl Filters {
    fn new() -> Filters {
        let (choose, kinds) = parts(&KINDS.map(|k| k.0));
        kinds[1..].iter().for_each(|b| b.set_group(Some(&kinds[0])));
        kinds[0].set_active(true);
        let row = |title: &str, words: &[(&str, u8)]| adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&words.iter().map(|w| w.0).collect::<Vec<_>>())).build();
        let rows = [row("Uploaded", &DATES), row("Length", &LENGTHS), row("Order", &ORDERS)];
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).width_request(300).build();
        rows.iter().for_each(|r| list.append(r));
        let button = gtk::MenuButton::builder().label("Filters").popover(&gtk::Popover::builder().child(&list).build()).valign(gtk::Align::Center).build();
        let bar = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).visible(false).build();
        bar.append(&choose);
        bar.append(&button);
        Filters { bar, kinds, rows, button }
    }

    pub fn get(&self) -> Filter {
        let n = |i: usize, all: &[(&str, u8)]| all.get(self.rows[i].selected() as usize).map_or(0, |w| w.1);
        Filter { kind: self.kinds.iter().position(|b| b.is_active()).map_or(0, |i| KINDS[i].1), date: n(0, &DATES), length: n(1, &LENGTHS), sort: n(2, &ORDERS) }
    }

    fn mark(&self) {
        let f = self.get();
        // the others are for videos only
        self.button.set_sensitive(f.kind < 2);
        if f.date + f.length + f.sort > 0 { self.button.add_css_class("suggested-action") } else { self.button.remove_css_class("suggested-action") }
    }
}

impl Home {
    pub fn new(history: Rc<History>, ask: Ask, hands: Hands) -> Rc<Home> {
        let hands = Rc::new(hands);
        let pictures = Rc::new(Pictures::new());
        let stack = adw::ViewStack::new();
        let store = gio::ListStore::new::<glib::BoxedAnyObject>;
        let (videos, music, images, lists) = (store(), store(), store(), store());
        let results = Endless::new(&pictures, &hands);
        let found = results.store.clone();
        let filters = Filters::new();

        // the start page
        let start = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(18).margin_bottom(24).build();
        let start_pages = gtk::Stack::new();
        let nothing = status("video-x-generic-symbolic", "Nothing Here Yet", "What you watch, listen to and look at shows up here. Start in Gallery or Online, or drop a file here.");
        let open = gtk::Button::builder().label("_Open a File…").use_underline(true).action_name("win.open").halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
        nothing.set_child(Some(&open));
        start_pages.add_named(&nothing, Some("empty"));
        start_pages.add_named(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&start).build(), Some("rows"));
        stack.add_titled_with_icon(&start_pages, Some("home"), "Home", "go-home-symbolic");

        // the gallery
        let mut pages = Vec::new();
        let gallery = gtk::Stack::builder().vexpand(true).build();
        let kinds = [("videos", "Videos", "video-x-generic-symbolic", &videos, "What is in your Videos folder shows up here."), ("music", "Music", "audio-x-generic-symbolic", &music, "What is in your Music folder shows up here, a card for each folder."), ("pictures", "Pictures", "image-x-generic-symbolic", &images, "What is in your Pictures folder shows up here."), ("playlists", "Playlists", "view-list-symbolic", &lists, "Put videos and music together, from this computer and from YouTube.")];
        let (choose, gallery_buttons) = parts(&kinds.map(|k| k.1));
        for ((name, title, icon, store, text), b) in kinds.into_iter().zip(&gallery_buttons) {
            let s = gtk::Stack::new();
            let empty = status(icon, &format!("No {title}"), text);
            if name == "playlists" {
                empty.set_child(Some(&gtk::Button::builder().label("_New Playlist…").use_underline(true).action_name("win.new-playlist").halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build()));
            }
            s.add_named(&empty, Some("empty"));
            s.add_named(&grid(store, &pictures, &hands), Some("grid"));
            gallery.add_named(&s, Some(name));
            pages.push((s, store.clone()));
            b.set_group(gallery_buttons.first().filter(|f| *f != b));
            let g = gallery.downgrade();
            b.connect_toggled(move |b| {
                if let Some(g) = g.upgrade().filter(|_| b.is_active()) {
                    g.set_visible_child_name(name);
                }
            });
        }
        gallery_buttons[0].set_active(true);
        let local_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        local_page.append(&choose);
        local_page.append(&gallery);

        // YouTube
        let search = gtk::SearchEntry::builder().placeholder_text("Search YouTube").hexpand(true).build();
        let web_status = status("system-search-symbolic", "Search YouTube", NO_ACCOUNT);
        let accounts = gtk::Button::builder().label("_Accounts…").use_underline(true).action_name("win.accounts").halign(gtk::Align::Center).css_classes(["pill"]).build();
        web_status.set_child(Some(&accounts));
        let web_pages = gtk::Stack::builder().vexpand(true).build();
        web_pages.add_named(&web_status, Some("status"));
        web_pages.add_named(&gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("busy"));
        web_pages.add_named(&results.view, Some("grid"));
        let web = gtk::Box::new(gtk::Orientation::Vertical, 0);
        web.append(&adw::Clamp::builder().maximum_size(500).child(&search).margin_top(12).margin_bottom(6).margin_start(12).margin_end(12).build());
        let (feeds, feed_buttons) = parts(&[Feed::Recommended.title(), Feed::Subscriptions.title(), "Playlists"]);
        feeds.set_visible(false);
        web.append(&feeds);
        web.append(&filters.bar);
        web.append(&web_pages);
        stack.add_titled_with_icon(&web, Some("online"), "Online", "web-browser-symbolic");
        stack.add_titled_with_icon(&local_page, Some("gallery"), "Gallery", "folder-pictures-symbolic");

        let header = adw::HeaderBar::builder().title_widget(&adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build()).build();
        let new_list = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("New Playlist").action_name("win.new-playlist").visible(false).build();
        header.pack_start(&new_list);
        let page = adw::ToolbarView::new();
        page.add_top_bar(&header);
        page.set_content(Some(&stack));

        let dir = |d, name: &str| glib::user_special_dir(d).unwrap_or_else(|| glib::home_dir().join(name));
        let h = Rc::new(Home {
            store: Store(dir(glib::UserDirectory::Music, "Music").join("Playlists")), signed_in: Cell::new(false), new_list, gallery, gallery_buttons, images, lists, results, filters, asked: RefCell::default(), shown: RefCell::default(),
            page, header, stack, videos, music, found, search, start, web_pages, feeds, feed_buttons, feed_cards: RefCell::default(), feed_error: RefCell::default(), feeds_read: Cell::new(None), feeds_busy: Cell::new(false), accounts, start_pages, pages, web_status, history, ask, asking: RefCell::default(), turn: Cell::new(0), scanning: Cell::new(false), hands, pictures,
            dirs: (dir(glib::UserDirectory::Videos, "Videos"), dir(glib::UserDirectory::Music, "Music"), dir(glib::UserDirectory::Pictures, "Pictures")),
        });
        let me = Rc::downgrade(&h);
        h.search.connect_activate(move |s| {
            if let Some(h) = me.upgrade() {
                h.look_for(s.text().trim());
            }
        });
        for b in &h.filters.kinds {
            let me = Rc::downgrade(&h);
            b.connect_toggled(move |b| {
                if let Some(h) = me.upgrade().filter(|_| b.is_active()) {
                    h.filter();
                }
            });
        }
        for r in &h.filters.rows {
            let me = Rc::downgrade(&h);
            r.connect_selected_notify(move |_| {
                if let Some(h) = me.upgrade() {
                    h.filter();
                }
            });
        }
        // an emptied search goes back to what YouTube recommends
        let me = Rc::downgrade(&h);
        h.search.connect_search_changed(move |s| {
            if let Some(h) = me.upgrade().filter(|h| s.text().is_empty() && h.feeds.is_visible() && h.feed_shown().is_none()) {
                h.show_feed(0);
            }
        });
        let me = Rc::downgrade(&h);
        let lists_shown = move || {
            if let Some(h) = me.upgrade() {
                let there = match h.stack.visible_child_name().as_deref() {
                    Some("gallery") => h.gallery.visible_child_name().as_deref() == Some("playlists"),
                    Some("online") => h.feeds.is_visible() && h.feed_shown() == Some(FEEDS - 1),
                    _ => false,
                };
                h.new_list.set_visible(there);
            }
        };
        let f = lists_shown.clone();
        h.stack.connect_visible_child_notify(move |_| f());
        let f = lists_shown.clone();
        h.gallery.connect_visible_child_notify(move |_| f());
        let f = lists_shown.clone();
        h.feed_buttons[FEEDS - 1].connect_toggled(move |_| f());
        for (i, b) in h.feed_buttons.iter().enumerate() {
            let me = Rc::downgrade(&h);
            b.connect_clicked(move |_| {
                if let Some(h) = me.upgrade() {
                    h.search.set_text("");
                    if h.feed_error.take().is_some() {
                        h.feeds_read.set(None);
                        h.read_feeds();
                    }
                    h.show_feed(i);
                }
            });
        }
        h
    }

    /// Reads the folders again, on a thread, and shows what is there.
    pub fn refresh(self: &Rc<Self>) {
        self.read_feeds();
        self.show_start();
        if self.scanning.replace(true) {
            return;
        }
        let (v, m, p) = self.dirs.clone();
        let store = self.store.clone();
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || (library::videos(&v), library::music(&m), library::pictures(&p), store.all())).await;
            let Some(h) = me.upgrade() else { return };
            h.scanning.set(false);
            if let Ok((videos, music, images, lists)) = found {
                let history = h.history.unfinished();
                let folder = |i: &Item| i.files[0].parent().filter(|d| *d != h.dirs.1).map_or(What::Play, |d| What::Album(d.into()));
                h.put(&h.videos, videos.iter().map(|i| local(i, &history, What::Play)).collect());
                h.put(&h.music, music.iter().map(|i| local(i, &[], folder(i))).collect());
                h.put(&h.images, images.iter().map(|i| local(i, &[], What::Picture)).collect());
                h.put(&h.lists, lists.iter().map(Card::list).collect());
            }
            h.show_start();
        });
    }

    /// After a change to a playlist.
    pub fn refresh_lists(self: &Rc<Self>, online: bool) {
        if online {
            self.feeds_read.set(None);
            return self.read_feeds();
        }
        self.put(&self.lists, self.store.all().iter().map(Card::list).collect());
    }

    fn put(&self, store: &gio::ListStore, cards: Vec<Card>) {
        if self.cards(store, usize::MAX) != cards {
            let all: Vec<_> = cards.into_iter().map(glib::BoxedAnyObject::new).collect();
            store.splice(0, store.n_items(), &all);
        }
        for (s, st) in &self.pages {
            s.set_visible_child_name(if st.n_items() > 0 { "grid" } else { "empty" });
        }
    }

    pub fn cards(&self, store: &gio::ListStore, most: usize) -> Vec<Card> {
        store.iter::<glib::BoxedAnyObject>().flatten().take(most).map(|b| b.borrow::<Card>().clone()).collect()
    }

    pub fn show_start(&self) {
        let mut on: Vec<Card> = self.history.unfinished().iter().filter_map(Card::seen).take(ROW + 1).collect();
        let mut seen: Vec<Card> = self.history.seen().iter().filter_map(Card::seen).take(ROW + 1).collect();
        let mut new = self.cards(&self.videos, ROW + 1);
        // the last one large
        let last = [(&mut on, "Continue Watching"), (&mut seen, "Recently Viewed"), (&mut new, "New in Your Gallery")].into_iter().find(|(l, _)| !l.is_empty()).map(|(l, t)| (t, vec![l.remove(0)]));
        let hero = last.is_some();
        let feed = |i: usize| self.feed_cards.borrow()[i].iter().take(ROW).cloned().collect::<Vec<_>>();
        let rows = [("Continue Watching", on), ("Recently Viewed", seen), ("Recommended", feed(0)), ("Subscriptions", feed(1)), ("New Videos", new)];
        let all: Vec<_> = last.into_iter().chain(rows.into_iter().map(|(t, mut cards)| {
            cards.truncate(ROW);
            (t, cards)
        }).filter(|(_, c)| !c.is_empty())).collect();
        if *self.shown.borrow() == all {
            return;
        }
        // where the rows were scrolled to
        let mut places = std::collections::HashMap::new();
        while let Some(c) = self.start.first_child() {
            if let Some(s) = c.last_child().and_downcast::<gtk::ScrolledWindow>() {
                places.insert(c.widget_name().to_string(), s.hadjustment().value());
            }
            self.start.remove(&c);
        }
        for (i, (title, cards)) in all.iter().enumerate() {
            if hero && i == 0 {
                self.hero(title, &cards[0]);
            } else {
                self.row(title, cards, places.get(*title).copied().unwrap_or(0.0));
            }
        }
        self.start_pages.set_visible_child_name(if all.is_empty() { "empty" } else { "rows" });
        self.shown.replace(all);
    }

    /// The one at the top: a click goes on with it.
    fn hero(&self, title: &str, c: &Card) {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let label = |text: &str, class: &str| gtk::Label::builder().label(text).xalign(0.0).ellipsize(pango::EllipsizeMode::End).css_classes([class]).build();
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).valign(gtk::Align::End).css_classes(["hero-words"]).build();
        words.append(&label(title, "caption-heading"));
        words.append(&label(&c.title, "title-1"));
        if !c.subtitle.is_empty() {
            words.append(&label(&c.subtitle, "body"));
        }
        let icon = gtk::Image::builder().icon_name(c.icon()).pixel_size(96).css_classes(["dim-label"]).build();
        let progress = gtk::ProgressBar::builder().valign(gtk::Align::End).css_classes(["watched"]).fraction(c.progress).visible(c.progress > 0.0).build();
        let over = gtk::Overlay::builder().child(&gtk::Box::builder().height_request(if (1..560).contains(&self.stack.height()) { 200 } else { 320 }).build()).build();
        let signs = signs(c);
        signs.add_css_class("large");
        for w in [icon.upcast_ref::<gtk::Widget>(), picture.upcast_ref(), words.upcast_ref(), progress.upcast_ref(), signs.upcast_ref()] {
            over.add_overlay(w);
        }
        show_picture(&self.pictures, &c.source, true, &picture, move || icon.set_visible(false));
        let b = gtk::Button::builder().child(&over).css_classes(["hero"]).overflow(gtk::Overflow::Hidden).margin_start(24).margin_end(24).tooltip_text(&c.title).build();
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let (hands, card, over) = (self.hands.clone(), c.clone(), b.downgrade());
        click.connect_pressed(move |g, _, x, y| {
            if let Some(b) = over.upgrade() {
                g.set_state(gtk::EventSequenceState::Claimed);
                (hands.menu)(&card, b.upcast_ref(), x, y);
            }
        });
        b.add_controller(click);
        let (hands, c) = (self.hands.clone(), c.clone());
        b.connect_clicked(move |_| (hands.open)(&c));
        self.start.append(&adw::Clamp::builder().maximum_size(1200).child(&b).build());
    }

    fn row(&self, title: &str, cards: &[Card], at: f64) {
        let row = gtk::Box::builder().spacing(6).margin_start(18).margin_end(18).build();
        for c in cards {
            let view = CardView::new(&self.hands);
            view.fill(c, &self.pictures, true);
            view.frame.add_overlay(&signs(c));
            let b = gtk::Button::builder().child(&view.root).css_classes(["flat", "card-button"]).valign(gtk::Align::Start).build();
            let (hands, c) = (self.hands.clone(), c.clone());
            // the closure keeps the view while its picture comes
            b.connect_clicked(move |_| {
                let _ = &view;
                (hands.open)(&c)
            });
            row.append(&b);
        }
        let part = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        part.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["title-4"]).margin_start(24).build());
        let scroller = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).child(&row).build();
        if at > 0.0 {
            // as soon as it is wide enough
            let left = Cell::new(Some(at));
            scroller.hadjustment().connect_changed(move |a| {
                if let Some(at) = left.get().filter(|_| a.upper() > a.page_size()) {
                    left.set(None);
                    a.set_value(at);
                }
            });
        }
        part.set_widget_name(title);
        part.append(&scroller);
        self.start.append(&part);
    }

    fn say(&self, title: &str, text: &str, accounts: bool) {
        self.web_status.set_title(title);
        self.web_status.set_description(Some(&glib::markup_escape_text(text)));
        self.accounts.set_visible(accounts);
        self.web_pages.set_visible_child_name("status");
    }

    /// Which of the feeds is in sight.
    fn feed_shown(&self) -> Option<usize> {
        self.feed_buttons.iter().position(|b| b.is_active())
    }

    pub fn show_feed(&self, at: usize) {
        // a search that is still going on does not count any more
        self.turn.set(self.turn.get() + 1);
        if let Some(p) = self.asking.take() {
            p.force_exit();
        }
        for (i, b) in self.feed_buttons.iter().enumerate() {
            b.set_active(i == at);
        }
        self.asked.take();
        self.filters.bar.set_visible(false);
        self.results.next.take();
        let cards = self.feed_cards.borrow()[at].clone();
        if !cards.is_empty() {
            if self.cards(&self.found, usize::MAX) != cards {
                self.results.show(cards, None);
            }
            self.web_pages.set_visible_child_name("grid");
        } else if self.feeds_busy.get() {
            self.web_pages.set_visible_child_name("busy");
        } else if let Some(e) = &*self.feed_error.borrow() {
            self.say("YouTube Did Not Answer", e, true);
        } else {
            self.say("Nothing Here", if at == FEEDS - 1 { "You have no playlists on YouTube." } else { "YouTube's page has no videos." }, false);
        }
    }

    /// Signed out: nothing of the account stays.
    fn no_account(&self) {
        if self.feeds.is_visible() {
            self.feeds.set_visible(false);
            self.feed_cards.take();
            self.feed_error.take();
            self.feeds_read.set(None);
            self.feed_buttons.iter().for_each(|b| b.set_active(false));
            self.results.show(Vec::new(), None);
            self.asked.take();
            self.filters.bar.set_visible(false);
            self.say("Search YouTube", NO_ACCOUNT, true);
            self.show_start();
        }
    }

    /// Reads YouTube's pages when somebody is signed in and they are old.
    pub fn read_feeds(self: &Rc<Self>) {
        if self.feeds_busy.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let there = || async { gio::spawn_blocking(account::signed_in).await.unwrap_or(false) };
            let signed_in = there().await;
            let Some(h) = me.upgrade() else { return };
            h.signed_in.set(signed_in);
            if !signed_in || h.feeds_read.get().is_some_and(|t| t.elapsed() < FRESH) {
                h.feeds_busy.set(false);
                if !signed_in {
                    h.no_account();
                }
                return;
            }
            if !h.feeds.is_visible() {
                h.feeds.set_visible(true);
                if h.search.text().is_empty() {
                    h.show_feed(0);
                }
            }
            drop(h);
            let mut error = None;
            for i in 0..FEEDS {
                let r = gio::spawn_blocking(move || match Feed::ALL.get(i) {
                    Some(f) => account::read(*f).map(|v| v.iter().map(online).collect::<Vec<_>>()),
                    None => account::playlists().map(|l| l.iter().map(Card::list).collect()),
                }).await.unwrap_or_else(|_| Err("Reading YouTube's page failed.".into()));
                let Some(h) = me.upgrade() else { return };
                match r {
                    Ok(cards) => h.feed_cards.borrow_mut()[i] = cards,
                    // no for one is no for all
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
                h.show_start();
            }
            let signed_in = there().await;
            let Some(h) = me.upgrade() else { return };
            h.feeds_busy.set(false);
            if !signed_in {
                return h.no_account();
            }
            // after an error too: coming back to the window must not ask the
            // user or YouTube again and again (the button does)
            h.feeds_read.set(Some(Instant::now()));
            h.feed_error.replace(error);
            if let Some(at) = h.feed_shown() {
                h.show_feed(at);
            }
        });
    }

    pub fn look_for(self: &Rc<Self>, words: &str) {
        if words.is_empty() {
            return;
        }
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        if let Some(p) = self.asking.take() {
            p.force_exit();
        }
        self.feed_buttons.iter().for_each(|b| b.set_active(false));
        self.web_pages.set_visible_child_name("busy");
        self.asked.replace(words.into());
        self.filters.bar.set_visible(true);
        self.filters.mark();
        let (me, words, filter) = (Rc::downgrade(self), words.to_string(), self.filters.get());
        glib::spawn_future_local(async move {
            let w = words.clone();
            let r = gio::spawn_blocking(move || youtube::search(&w, filter)).await.unwrap_or_else(|_| Err("It failed.".into()));
            // an older search
            let Some(h) = me.upgrade().filter(|h| h.turn.get() == turn) else { return };
            // yt-dlp has another way, without filters
            if r.is_ok() || filter != Filter::default() {
                return h.results(r);
            }
            let me = Rc::downgrade(&h);
            let p = web::search(&h.ask, &words, move |r| {
                if let Some(h) = me.upgrade().filter(|h| h.turn.get() == turn) {
                    h.results(r.map(|v| Page { items: v.into_iter().map(Found::Video).collect(), more: None }));
                }
            });
            h.asking.replace(Some(p));
        });
    }

    fn results(&self, r: Listing) {
        match r {
            Ok(p) if !p.items.is_empty() => {
                self.results.show(p.items.iter().map(Card::found).collect(), p.more);
                self.web_pages.set_visible_child_name("grid");
            }
            Ok(_) => self.say("Nothing Found", "Try other words or filters.", false),
            Err(e) => self.say("YouTube Did Not Answer", &e, false),
        }
    }

    /// The same search with other filters.
    fn filter(self: &Rc<Self>) {
        self.filters.mark();
        let words = self.asked.borrow().clone();
        self.look_for(&words);
    }
}

/// Many cards: only the ones in sight are widgets.
fn grid(store: &gio::ListStore, pictures: &Rc<Pictures>, hands: &Rc<Hands>) -> gtk::ScrolledWindow {
    let factory = gtk::SignalListItemFactory::new();
    let views: Rc<RefCell<Vec<(gtk::ListItem, Rc<CardView>)>>> = Rc::default();
    let (v, h) = (views.clone(), hands.clone());
    factory.connect_setup(move |_, i| {
        let Some(i) = i.downcast_ref::<gtk::ListItem>() else { return };
        let c = CardView::new(&h);
        i.set_child(Some(&c.root));
        v.borrow_mut().push((i.clone(), c));
    });
    let find = |v: &RefCell<Vec<(gtk::ListItem, Rc<CardView>)>>, i: &glib::Object| v.borrow().iter().find(|(o, _)| o.upcast_ref::<glib::Object>() == i).map(|(_, c)| c.clone());
    let (v, p) = (views.clone(), pictures.clone());
    factory.connect_bind(move |_, i| {
        let card = i.downcast_ref::<gtk::ListItem>().and_then(|i| i.item()).and_downcast::<glib::BoxedAnyObject>();
        if let (Some(view), Some(card)) = (find(&v, i), card) {
            view.fill(&card.borrow::<Card>(), &p, false);
        }
    });
    let v = views.clone();
    factory.connect_unbind(move |_, i| {
        if let Some(c) = find(&v, i) {
            c.empty();
        }
    });
    factory.connect_teardown(move |_, i| views.borrow_mut().retain(|(o, _)| o.upcast_ref::<glib::Object>() != i));
    let view = gtk::GridView::builder().model(&gtk::NoSelection::new(Some(store.clone()))).factory(&factory).single_click_activate(true).min_columns(1).max_columns(8).css_classes(["cards"]).build();
    let hands = hands.clone();
    view.connect_activate(move |g, at| {
        let card = g.model().and_then(|m| m.item(at)).and_downcast::<glib::BoxedAnyObject>().map(|b| b.borrow::<Card>().clone());
        if let Some(c) = card {
            (hands.open)(&c);
        }
    });
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&view).build()
}
