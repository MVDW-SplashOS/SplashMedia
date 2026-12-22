//! The media centre: what you were watching, the videos and music of this
//! computer, and YouTube.

use crate::account::{self, Feed};
use crate::history::History;
use crate::library::{self, Item};
use crate::player::clock;
use crate::web::{self, Ask, Video};
use adw::prelude::*;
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

/// One thing to play.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: String,
    pub subtitle: String,
    pub source: Source,
    pub uris: Vec<String>,
    /// 0 to 1, of what was watched
    pub progress: f64,
    pub length: String,
    pub square: bool,
}

type Job = (Source, async_channel::Sender<Option<PathBuf>>);

/// Threads that make pictures, a few at a time.
struct Pictures(mpsc::Sender<Job>);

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
                let Ok((source, reply)) = job else { return };
                // scrolled away in the meantime
                if reply.is_closed() {
                    continue;
                }
                let _ = reply.send_blocking(match &source {
                    Source::File(p) => library::picture(p),
                    Source::Web(u) => library::download(u),
                });
            });
        }
        Pictures(tx)
    }
}

type Play = Rc<dyn Fn(&Card)>;

const NO_ACCOUNT: &str = "Nothing is sent before you search. Sign in to Google in Settings to see your recommendations and subscriptions here.";

pub struct Home {
    pub page: adw::ToolbarView,
    pub header: adw::HeaderBar,
    pub stack: adw::ViewStack,
    pub videos: gio::ListStore,
    pub music: gio::ListStore,
    pub found: gio::ListStore,
    pub search: gtk::SearchEntry,
    pub start: gtk::Box,
    pub web_pages: gtk::Stack,
    /// Recommended, Subscriptions: only when signed in
    pub feeds: gtk::Box,
    pub feed_buttons: Vec<gtk::ToggleButton>,
    feed_cards: RefCell<[Vec<Card>; 2]>,
    feed_error: RefCell<Option<String>>,
    feeds_read: Cell<Option<Instant>>,
    feeds_busy: Cell<bool>,
    accounts: gtk::Button,
    start_pages: gtk::Stack,
    pages: Vec<(gtk::Stack, gio::ListStore)>,
    web_status: adw::StatusPage,
    history: Rc<History>,
    ask: Ask,
    asking: RefCell<Option<gio::Subprocess>>,
    turn: Cell<u32>,
    scanning: Cell<bool>,
    play: Play,
    pictures: Rc<Pictures>,
    dirs: (PathBuf, PathBuf),
}

/// The widgets of one card; `fill` gives it something to show.
struct CardView {
    root: gtk::Box,
    picture: gtk::Picture,
    icon: gtk::Image,
    frame: gtk::Overlay,
    length: gtk::Label,
    progress: gtk::ProgressBar,
    title: gtk::Label,
    subtitle: gtk::Label,
    waiting: RefCell<Option<glib::JoinHandle<()>>>,
}

impl CardView {
    fn new() -> Rc<CardView> {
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
        let (title, subtitle) = (label(&["heading"], 2), label(&["caption", "dim-label"], 1));
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).css_classes(["media-card"]).valign(gtk::Align::Start).halign(gtk::Align::Center).hexpand(false).build();
        root.append(&frame);
        root.append(&title);
        root.append(&subtitle);
        Rc::new(CardView { root, picture, icon, frame, length, progress, title, subtitle, waiting: RefCell::default() })
    }

    fn fill(self: &Rc<Self>, c: &Card, pictures: &Pictures) {
        let (w, h) = if c.square { (170, 170) } else { (WIDTH, WIDTH * 9 / 16) };
        self.frame.set_size_request(w, h);
        self.root.set_size_request(w, -1);
        self.title.set_label(&c.title);
        self.title.set_tooltip_text(Some(&c.title));
        self.subtitle.set_label(&c.subtitle);
        self.subtitle.set_visible(!c.subtitle.is_empty());
        self.length.set_label(&c.length);
        self.length.set_visible(!c.length.is_empty());
        self.progress.set_fraction(c.progress);
        self.progress.set_visible(c.progress > 0.0);
        self.icon.set_icon_name(Some(if c.square { "audio-x-generic-symbolic" } else { "video-x-generic-symbolic" }));
        self.icon.set_visible(true);
        self.picture.set_paintable(gdk::Paintable::NONE);
        let (tx, rx) = async_channel::bounded(1);
        let _ = pictures.0.send((c.source.clone(), tx));
        let me = Rc::downgrade(self);
        self.empty();
        self.waiting.replace(Some(glib::spawn_future_local(async move {
            let Ok(Some(path)) = rx.recv().await else { return };
            if let (Some(me), Ok(t)) = (me.upgrade(), gdk::Texture::from_filename(path)) {
                me.picture.set_paintable(Some(&t));
                me.icon.set_visible(false);
            }
        })));
    }

    /// Does not wait for its picture any longer.
    fn empty(&self) {
        if let Some(w) = self.waiting.take() {
            w.abort();
        }
    }
}

fn status(icon: &str, title: &str, text: &str) -> adw::StatusPage {
    adw::StatusPage::builder().icon_name(icon).title(title).description(text).build()
}

fn local(i: &Item, history: &History, square: bool) -> Card {
    let uris: Vec<String> = i.files.iter().map(|p| gio::File::for_path(p).uri().to_string()).collect();
    let progress = history.unfinished().iter().find(|e| e.uri == uris[0]).map_or(0.0, |e| e.position / e.duration);
    Card { title: i.title.clone(), subtitle: i.subtitle.clone(), source: Source::File(i.files[0].clone()), progress, length: if i.files.len() > 1 { i.files.len().to_string() } else { String::new() }, uris, square }
}

fn online(v: &Video) -> Card {
    Card { title: v.title.clone(), subtitle: v.channel.clone(), source: Source::Web(v.picture.clone()), uris: vec![v.url.clone()], progress: 0.0, length: if v.duration > 0.0 { clock(v.duration) } else { String::new() }, square: false }
}

impl Home {
    pub fn new(history: Rc<History>, ask: Ask, play: impl Fn(&Card) + 'static) -> Rc<Home> {
        let play: Play = Rc::new(play);
        let pictures = Rc::new(Pictures::new());
        let stack = adw::ViewStack::new();
        let store = gio::ListStore::new::<glib::BoxedAnyObject>;
        let (videos, music, found) = (store(), store(), store());

        // the start page
        let start = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(18).margin_bottom(24).build();
        let start_pages = gtk::Stack::new();
        let nothing = status("video-x-generic-symbolic", "Nothing to Watch Yet", "Put videos and music in your Videos and Music folders, drop a file here, or search YouTube.");
        let open = gtk::Button::builder().label("_Open a File…").use_underline(true).action_name("win.open").halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
        nothing.set_child(Some(&open));
        start_pages.add_named(&nothing, Some("empty"));
        start_pages.add_named(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&start).build(), Some("rows"));
        stack.add_titled_with_icon(&start_pages, Some("home"), "Home", "go-home-symbolic");

        let mut pages = Vec::new();
        for (name, title, icon, store, text) in [("videos", "Videos", "video-x-generic-symbolic", &videos, "What is in your Videos folder shows up here."), ("music", "Music", "audio-x-generic-symbolic", &music, "What is in your Music folder shows up here, a card for each folder.")] {
            let s = gtk::Stack::new();
            s.add_named(&status(icon, &format!("No {title}"), text), Some("empty"));
            s.add_named(&grid(store, &pictures, &play), Some("grid"));
            stack.add_titled_with_icon(&s, Some(name), title, icon);
            pages.push((s, store.clone()));
        }

        // YouTube
        let search = gtk::SearchEntry::builder().placeholder_text("Search YouTube").hexpand(true).build();
        let web_status = status("system-search-symbolic", "Search YouTube", NO_ACCOUNT);
        let accounts = gtk::Button::builder().label("_Accounts…").use_underline(true).action_name("win.accounts").halign(gtk::Align::Center).css_classes(["pill"]).build();
        web_status.set_child(Some(&accounts));
        let web_pages = gtk::Stack::builder().vexpand(true).build();
        web_pages.add_named(&web_status, Some("status"));
        web_pages.add_named(&gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("busy"));
        web_pages.add_named(&grid(&found, &pictures, &play), Some("grid"));
        let web = gtk::Box::new(gtk::Orientation::Vertical, 0);
        web.append(&adw::Clamp::builder().maximum_size(500).child(&search).margin_top(12).margin_bottom(6).margin_start(12).margin_end(12).build());
        let feeds = gtk::Box::builder().css_classes(["linked"]).halign(gtk::Align::Center).margin_top(6).margin_bottom(6).visible(false).build();
        let mut feed_buttons: Vec<gtk::ToggleButton> = Vec::new();
        for f in Feed::ALL {
            let b = gtk::ToggleButton::with_label(f.title());
            feeds.append(&b);
            feed_buttons.push(b);
        }
        web.append(&feeds);
        web.append(&web_pages);
        stack.add_titled_with_icon(&web, Some("youtube"), "YouTube", "network-server-symbolic");

        let header = adw::HeaderBar::builder().title_widget(&adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build()).build();
        let page = adw::ToolbarView::new();
        page.add_top_bar(&header);
        page.set_content(Some(&stack));

        let dir = |d, name: &str| glib::user_special_dir(d).unwrap_or_else(|| glib::home_dir().join(name));
        let h = Rc::new(Home {
            page, header, stack, videos, music, found, search, start, web_pages, feeds, feed_buttons, feed_cards: RefCell::default(), feed_error: RefCell::default(), feeds_read: Cell::new(None), feeds_busy: Cell::new(false), accounts, start_pages, pages, web_status, history, ask, asking: RefCell::default(), turn: Cell::new(0), scanning: Cell::new(false), play, pictures,
            dirs: (dir(glib::UserDirectory::Videos, "Videos"), dir(glib::UserDirectory::Music, "Music")),
        });
        let me = Rc::downgrade(&h);
        h.search.connect_activate(move |s| {
            if let Some(h) = me.upgrade() {
                h.look_for(s.text().trim());
            }
        });
        // an emptied search goes back to what YouTube recommends
        let me = Rc::downgrade(&h);
        h.search.connect_search_changed(move |s| {
            if let Some(h) = me.upgrade().filter(|h| s.text().is_empty() && h.feeds.is_visible() && h.feed_shown().is_none()) {
                h.show_feed(0);
            }
        });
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
        let (v, m) = self.dirs.clone();
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || (library::videos(&v), library::music(&m))).await;
            let Some(h) = me.upgrade() else { return };
            h.scanning.set(false);
            if let Ok((videos, music)) = found {
                h.put(&h.videos, videos.iter().map(|i| local(i, &h.history, false)).collect());
                h.put(&h.music, music.iter().map(|i| local(i, &h.history, true)).collect());
            }
            h.show_start();
        });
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

    fn show_start(&self) {
        while let Some(c) = self.start.first_child() {
            self.start.remove(&c);
        }
        // files that are gone are not offered
        let there = |uri: &str| gio::File::for_uri(uri).path().is_none_or(|p| p.exists());
        let on: Vec<Card> = self.history.unfinished().into_iter().filter(|e| there(&e.uri)).take(ROW).map(|e| Card {
            source: gio::File::for_uri(&e.uri).path().map_or(Source::Web(e.picture.clone()), Source::File),
            title: e.title.clone(), subtitle: format!("{} left", clock(e.duration - e.position)), progress: e.position / e.duration, length: String::new(), square: false, uris: vec![e.uri.clone()],
        }).collect();
        for (title, cards) in [("Continue Watching", on), ("Recommended", self.feed_cards.borrow()[0].iter().take(ROW).cloned().collect()), ("Subscriptions", self.feed_cards.borrow()[1].iter().take(ROW).cloned().collect()), ("New Videos", self.cards(&self.videos, ROW)), ("Music", self.cards(&self.music, ROW))] {
            if !cards.is_empty() {
                self.row(title, &cards);
            }
        }
        self.start_pages.set_visible_child_name(if self.start.first_child().is_some() { "rows" } else { "empty" });
    }

    fn row(&self, title: &str, cards: &[Card]) {
        let row = gtk::Box::builder().spacing(6).margin_start(18).margin_end(18).build();
        for c in cards {
            let view = CardView::new();
            view.fill(c, &self.pictures);
            let b = gtk::Button::builder().child(&view.root).css_classes(["flat", "card-button"]).valign(gtk::Align::Start).build();
            let (play, c) = (self.play.clone(), c.clone());
            // the closure keeps the view while its picture comes
            b.connect_clicked(move |_| {
                let _ = &view;
                play(&c)
            });
            row.append(&b);
        }
        let part = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        part.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["title-4"]).margin_start(24).build());
        part.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).child(&row).build());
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
        let cards = self.feed_cards.borrow()[at].clone();
        if !cards.is_empty() {
            self.put(&self.found, cards);
            self.web_pages.set_visible_child_name("grid");
        } else if self.feeds_busy.get() {
            self.web_pages.set_visible_child_name("busy");
        } else if let Some(e) = &*self.feed_error.borrow() {
            self.say("YouTube Did Not Answer", e, true);
        } else {
            self.say("Nothing Here", "YouTube's page has no videos.", false);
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
            self.found.remove_all();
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
            for (i, feed) in Feed::ALL.into_iter().enumerate() {
                let r = gio::spawn_blocking(move || account::read(feed)).await.unwrap_or_else(|_| Err("Reading YouTube's page failed.".into()));
                let Some(h) = me.upgrade() else { return };
                match r {
                    Ok(v) => h.feed_cards.borrow_mut()[i] = v.iter().map(online).collect(),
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
        let me = Rc::downgrade(self);
        let p = web::search(&self.ask, words, move |r| {
            // an older search
            let Some(h) = me.upgrade().filter(|h| h.turn.get() == turn) else { return };
            let (title, text) = match r {
                Ok(v) if !v.is_empty() => {
                    h.found.remove_all();
                    h.put(&h.found, v.iter().map(online).collect());
                    return h.web_pages.set_visible_child_name("grid");
                }
                Ok(_) => ("Nothing Found", "Try other words.".to_string()),
                Err(e) => ("YouTube Did Not Answer", e),
            };
            h.say(title, &text, false);
        });
        self.asking.replace(p);
    }
}

/// Many cards: only the ones in sight are widgets.
fn grid(store: &gio::ListStore, pictures: &Rc<Pictures>, play: &Play) -> gtk::ScrolledWindow {
    let factory = gtk::SignalListItemFactory::new();
    let views: Rc<RefCell<Vec<(gtk::ListItem, Rc<CardView>)>>> = Rc::default();
    let v = views.clone();
    factory.connect_setup(move |_, i| {
        let Some(i) = i.downcast_ref::<gtk::ListItem>() else { return };
        let c = CardView::new();
        i.set_child(Some(&c.root));
        v.borrow_mut().push((i.clone(), c));
    });
    let find = |v: &RefCell<Vec<(gtk::ListItem, Rc<CardView>)>>, i: &glib::Object| v.borrow().iter().find(|(o, _)| o.upcast_ref::<glib::Object>() == i).map(|(_, c)| c.clone());
    let (v, p) = (views.clone(), pictures.clone());
    factory.connect_bind(move |_, i| {
        let card = i.downcast_ref::<gtk::ListItem>().and_then(|i| i.item()).and_downcast::<glib::BoxedAnyObject>();
        if let (Some(view), Some(card)) = (find(&v, i), card) {
            view.fill(&card.borrow::<Card>(), &p);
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
    let play = play.clone();
    view.connect_activate(move |g, at| {
        let card = g.model().and_then(|m| m.item(at)).and_downcast::<glib::BoxedAnyObject>().map(|b| b.borrow::<Card>().clone());
        if let Some(c) = card {
            play(&c);
        }
    });
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&view).build()
}
