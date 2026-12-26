//! The window: the media centre, the player and the picture viewer, one at a
//! time.

use crate::channel::Channel;
use crate::history::History;
use crate::home::{Card, Hands, Home, Spot, What};
use crate::library::{self, Kind};
use crate::lists::{self, Collection};
use crate::player::Player;
use crate::prefs::{self, Prefs};
use crate::ui::{self, Settings};
use crate::viewer::Viewer;
use crate::web::{self, Ask};
use crate::youtube::Who;
use crate::{mpris, APP_ID};
use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

pub struct Window {
    pub window: adw::ApplicationWindow,
    pub pages: gtk::Stack,
    pub home: Rc<Home>,
    pub player: Rc<Player>,
    pub viewer: Rc<Viewer>,
    /// the sidebar, and beside it
    pub split: adw::NavigationSplitView,
    /// the media centre, and albums and playlists over it
    pub nav: adw::NavigationView,
    pub collection: RefCell<Option<Rc<Collection>>>,
    pub channels: RefCell<Vec<Rc<Channel>>>,
    toasts: adw::ToastOverlay,
    /// what plays while the media centre is shown
    pub mini: gtk::Revealer,
    pub mini_title: gtk::Label,
    settings: RefCell<Settings>,
    /// the user's own window size is not changed
    fitted: Cell<bool>,
    /// before a video gave it its shape, and that shape
    sizes: Cell<Option<[(i32, i32); 2]>>,
    /// something was loaded
    had: Cell<bool>,
    awake: Cell<u32>,
    watch: RefCell<Option<gio::FileMonitor>>,
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<Window>>> = const { RefCell::new(None) };
}

pub fn startup(app: &adw::Application) {
    ui::style(&[splash_tags::STYLE, include_str!("style.css")].concat());
    ui::about!(app, APP_ID, "Media");
}

/// The one window; made when there is none.
pub fn activate(app: &adw::Application) -> Option<Rc<Window>> {
    if let Some(w) = WINDOW.with_borrow(|w| w.clone()) {
        w.window.present();
        return Some(w);
    }
    let history = History::open(glib::user_data_dir().join("splash-media/history.json"));
    match Window::new(app, prefs::read(&prefs::path()), history, web::yt_dlp(), &[]) {
        Ok(w) => {
            w.window.present();
            if let Some(bus) = app.dbus_connection() {
                let (window, a) = (w.window.downgrade(), app.clone());
                let raise = move || {
                    if let Some(w) = window.upgrade() {
                        w.present();
                    }
                };
                mpris::start(&bus, &w.player, raise, move || a.quit());
            }
            let me = Rc::downgrade(&w);
            w.watch.replace(prefs::watch(move |p| {
                if let Some(w) = me.upgrade() {
                    w.set_prefs(p);
                }
            }));
            WINDOW.set(Some(w.clone()));
            Some(w)
        }
        Err(e) => {
            eprintln!("splash-media: {e}");
            None
        }
    }
}

/// `at`: the first one from there on, in seconds.
pub fn open(app: &adw::Application, files: &[gio::File], at: Option<f64>) {
    if let Some(w) = activate(app) {
        if let Some((at, f)) = at.zip(files.first()) {
            w.player.start_at(&f.uri(), at);
        }
        w.open_files(files);
    }
}

impl Window {
    /// `extra`: options for mpv (the tests have no sound card).
    pub fn new(app: &adw::Application, prefs: Prefs, history: History, ask: Ask, extra: &[(&str, &str)]) -> Result<Rc<Window>, String> {
        let settings = Settings::open("splash-media");
        let history = Rc::new(history);
        let slideshow = prefs.slideshow as u32;
        web::allow_cookies(prefs.cookies);
        let player = Player::new(prefs, history.clone(), ask.clone(), extra)?;
        player.mpv.set("volume", &settings.int("volume", 100).clamp(0, 100).to_string());

        let slot: Rc<RefCell<std::rc::Weak<Window>>> = Rc::default();
        let s = slot.clone();
        let m = slot.clone();
        let hands = Hands {
            open: Box::new(move |c| {
                if let Some(w) = s.borrow().upgrade() {
                    w.open_card(c);
                }
            }),
            menu: Box::new(move |c, over, x, y| {
                if let Some(w) = m.borrow().upgrade() {
                    w.card_menu(c, over, x, y);
                }
            }),
        };
        let home = Home::new(history, ask, hands);
        let viewer = Viewer::new();
        viewer.seconds.set(slideshow);
        let menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append(Some("_Open…"), Some("win.open"));
        first.append(Some("Open _Address…"), Some("win.address"));
        menu.append_section(None, &first);
        let second = gio::Menu::new();
        second.append(Some("_Clear History"), Some("win.clear-history"));
        second.append(Some("_Settings"), Some("win.settings"));
        second.append(Some("_About Media"), Some("app.about"));
        menu.append_section(None, &second);
        let side_bar = adw::HeaderBar::new();
        side_bar.pack_end(&gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).tooltip_text("Main Menu").primary(true).build());

        // the bar with what plays, below the media centre
        let mini_title = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["heading"]).build();
        let to_player = gtk::Button::builder().child(&mini_title).css_classes(["flat"]).hexpand(true).tooltip_text("Back to the Player").action_name("win.player").build();
        let round = |icon: &str, tip: &str| gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["circular", "flat"]).build();
        let mini_previous = round("media-skip-backward-symbolic", "Previous");
        let mini_next = round("media-skip-forward-symbolic", "Next");
        let mini_play = gtk::Button::builder().css_classes(["circular", "flat"]).build();
        let mini_stop = round("window-close-symbolic", "Stop");
        // they do what the buttons of the player do
        for (small, large) in [(&mini_previous, &player.previous), (&mini_next, &player.next)] {
            large.bind_property("sensitive", small, "sensitive").sync_create().build();
            let large = large.downgrade();
            small.connect_clicked(move |_| {
                if let Some(b) = large.upgrade() {
                    b.emit_clicked();
                }
            });
        }
        player.play.bind_property("icon-name", &mini_play, "icon-name").sync_create().build();
        player.play.bind_property("tooltip-text", &mini_play, "tooltip-text").sync_create().build();
        let bar = gtk::Box::builder().spacing(6).css_classes(["toolbar", "mini"]).build();
        bar.append(&to_player);
        for b in [&mini_previous, &mini_play, &mini_next, &mini_stop] {
            bar.append(b);
        }
        let mini = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideUp).child(&bar).build();
        let nav = adw::NavigationView::new();
        nav.add(&adw::NavigationPage::builder().title("Media").tag("home").child(&home.page).build());
        let side = adw::ToolbarView::new();
        side.add_top_bar(&side_bar);
        side.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&home.sidebar).build()));
        let split = adw::NavigationSplitView::builder().min_sidebar_width(190.0).max_sidebar_width(230.0).show_content(true)
            .sidebar(&adw::NavigationPage::builder().title("Media").tag("sidebar").child(&side).build())
            .content(&adw::NavigationPage::builder().title("Media").tag("content").child(&nav).build()).build();
        // below all of it
        let centre = adw::ToolbarView::new();
        centre.set_content(Some(&split));
        centre.add_bottom_bar(&mini);

        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        pages.add_named(&centre, Some("home"));
        pages.add_named(&player.page, Some("player"));
        pages.add_named(&viewer.page, Some("viewer"));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        let window = adw::ApplicationWindow::builder().application(app).title("Media").width_request(360).height_request(294).content(&toasts).build();
        window.set_default_size(settings.int("width", 1140), settings.int("height", 700));
        // one of the two at a time on a narrow window
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 700.0, adw::LengthUnit::Sp));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&player.page, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&home.filters.bar, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        window.add_breakpoint(narrow);

        let w = Rc::new(Window { window, pages, home, player, viewer, split, nav, collection: RefCell::default(), channels: RefCell::default(), toasts, mini, mini_title, settings: RefCell::new(settings), fitted: Cell::new(false), sizes: Cell::new(None), had: Cell::new(false), awake: Cell::new(0), watch: RefCell::default() });
        slot.replace(Rc::downgrade(&w));
        w.actions(app);
        w.wire(app);
        let me = Rc::downgrade(&w);
        mini_play.connect_clicked(move |_| {
            if let Some(w) = me.upgrade() {
                w.player.toggle();
            }
        });
        let me = Rc::downgrade(&w);
        mini_stop.connect_clicked(move |_| {
            if let Some(w) = me.upgrade() {
                w.player.stop();
            }
        });
        // also when it is the page that is there already
        let me = Rc::downgrade(&w);
        w.home.sidebar.connect_row_activated(move |_, _| {
            if let Some(w) = me.upgrade() {
                w.nav.pop_to_tag("home");
                w.split.set_show_content(true);
            }
        });
        w.home.refresh();
        // back from Settings, signed in or out
        let home = Rc::downgrade(&w.home);
        w.window.connect_is_active_notify(move |w| {
            if let Some(h) = home.upgrade().filter(|_| w.is_active()) {
                h.read_feeds();
            }
        });
        Ok(w)
    }

    pub fn play(&self, c: &Card) {
        if let (crate::home::Source::Web(picture), Some(u)) = (&c.source, c.uris.first()) {
            self.player.know(u, &c.title, picture);
        }
        self.player.open(&c.uris);
        self.show_player();
    }

    fn set_prefs(&self, p: Prefs) {
        self.viewer.seconds.set(p.slideshow as u32);
        web::allow_cookies(p.cookies);
        self.player.set_prefs(p);
    }

    pub fn say(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }

    /// What a click on a card does.
    pub fn open_card(self: &Rc<Self>, c: &Card) {
        match &c.what {
            What::Play => self.play(c),
            What::Album(_) | What::List(_) => {
                let l = Collection::open(self, c);
                self.nav.push(&l.page);
                self.collection.replace(Some(l));
            }
            What::Channel(who) => self.open_channel(who),
            What::Picture => {
                let Some(path) = c.uris.first().and_then(|u| gio::File::for_uri(u).path()) else { return };
                // on with the others that are shown with it
                let all: Vec<PathBuf> = self.home.cards(&self.home.images, usize::MAX).iter().flat_map(|c| &c.uris).filter_map(|u| gio::File::for_uri(u).path()).collect();
                match all.iter().position(|p| *p == path) {
                    Some(at) => self.view(all, at),
                    None => self.view_with_folder(path),
                }
            }
        }
    }

    pub fn open_channel(self: &Rc<Self>, who: &Who) {
        if !self.at_home() {
            self.show_home();
        }
        // the ones that were left
        self.channels.borrow_mut().retain(|c| c.page.parent().is_some());
        let c = Channel::open(self, who);
        self.nav.push(&c.page);
        self.channels.borrow_mut().push(c);
    }

    /// Takes it off Home, and says what it was.
    pub fn forget(self: &Rc<Self>, c: &Card) {
        let uri = c.remembered().map(|e| e.uri).or_else(|| c.uris.first().cloned()).unwrap_or_default();
        let Some(gone) = self.player.history.forget(&uri) else { return };
        self.home.refresh();
        let toast = adw::Toast::builder().title(glib::markup_escape_text(&format!("Removed “{}” from the history ({})", c.title, c.says()))).button_label("_Undo").build();
        let (me, gone) = (Rc::downgrade(self), RefCell::new(Some(gone)));
        toast.connect_button_clicked(move |_| {
            if let (Some(w), Some(e)) = (me.upgrade(), gone.take()) {
                w.player.history.put_back(e);
                w.home.refresh();
            }
        });
        self.toasts.add_toast(toast);
    }

    fn card_menu(self: &Rc<Self>, c: &Card, over: &gtk::Widget, x: f64, y: f64) {
        let menu = gio::Menu::new();
        let actions = gio::SimpleActionGroup::new();
        let add = |name: &str, label: &str, f: fn(&Rc<Window>, &Card)| {
            menu.append(Some(label), Some(&format!("card.{name}")));
            let a = gio::SimpleAction::new(name, None);
            let (me, c) = (Rc::downgrade(self), c.clone());
            a.connect_activate(move |_, _| {
                // when the menu is gone: the card may go too
                let (me, c) = (me.clone(), c.clone());
                glib::idle_add_local_once(move || {
                    if let Some(w) = me.upgrade() {
                        f(&w, &c);
                    }
                });
            });
            actions.add_action(&a);
        };
        add("open", if c.what == What::Play { "_Play" } else { "_Open" }, |w, c| w.open_card(c));
        if !c.entries().is_empty() {
            add("add", "_Add to Playlist…", |w, c| {
                lists::add_to_playlist(w, c.entries());
            });
        }
        if c.by.is_some() {
            add("channel", "_Go to Channel", |w, c| {
                if let Some(who) = &c.by {
                    w.open_channel(who);
                }
            });
        }
        let known = |c: &Card| c.remembered().map(|e| e.uri).or_else(|| c.uris.first().cloned()).unwrap_or_default();
        let uri = known(c);
        let h = &self.player.history;
        if h.unfinished().iter().chain(&h.seen()).any(|e| e.uri == uri) {
            add("forget", "_Remove from History", |w, c| w.forget(c));
        }
        over.insert_action_group("card", Some(&actions));
        let p = gtk::PopoverMenu::from_model(Some(&menu));
        p.set_parent(over);
        p.set_has_arrow(false);
        p.set_halign(gtk::Align::Start);
        p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        p.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        p.popup();
    }

    /// Shows pictures, starting with number `at`.
    pub fn view(&self, files: Vec<PathBuf>, at: usize) {
        let Some(path) = files.get(at) else { return };
        let card = Card { what: What::Picture, title: library::title(path), subtitle: String::new(), source: crate::home::Source::File(path.clone()), uris: vec![gio::File::for_path(path).uri().into()], ..Default::default() };
        if let Some(e) = card.remembered() {
            self.player.history.put(e);
        }
        self.pages.set_visible_child_name("viewer");
        self.viewer.open(files, at);
        self.show_mini();
    }

    fn view_with_folder(&self, path: PathBuf) {
        let mut all = path.parent().map(|d| library::images(d, false)).unwrap_or_default();
        let at = all.iter().position(|p| *p == path).unwrap_or_else(|| {
            all = vec![path];
            0
        });
        self.view(all, at);
    }

    /// Files and folders someone chose or dropped.
    pub fn open_files(self: &Rc<Self>, files: &[gio::File]) {
        let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
        let picture = |p: &PathBuf| match library::kind(p) {
            Some(k) => k == Kind::Image,
            // without an ending: what it looks like
            None => p.is_file() && gio::File::for_path(p).query_info("standard::content-type", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE).ok().and_then(|i| i.content_type()).is_some_and(|t| t.starts_with("image/")),
        };
        match paths.as_slice() {
            [one] if picture(one) => return self.view_with_folder(one.clone()),
            [dir] if dir.is_dir() && library::files(dir).is_empty() => {
                let all = library::images(dir, true);
                if !all.is_empty() {
                    return self.view(all, 0);
                }
            }
            [_, _, ..] if paths.len() == files.len() && paths.iter().all(picture) => return self.view(paths, 0),
            _ => {}
        }
        self.player.open_files(files);
        self.show_player();
    }

    pub fn show_player(&self) {
        self.viewer.leave();
        self.pages.set_visible_child_name("player");
        self.show_mini();
        self.player.area.grab_focus();
        self.player.poke();
    }

    pub fn show_home(&self) {
        self.window.unfullscreen();
        self.viewer.leave();
        self.player.remember();
        self.pages.set_visible_child_name("home");
        // the shape was for the video; one the user gave it stays
        if let Some([before, video]) = self.sizes.take().filter(|_| !self.window.is_maximized()) {
            self.fitted.set(false);
            if self.window.default_size() == video {
                self.window.set_default_size(before.0, before.1);
            }
        }
        self.show_mini();
        self.home.refresh();
    }

    pub fn toast(&self, toast: adw::Toast) {
        self.toasts.add_toast(toast);
    }

    /// A page of SplashOS Settings.
    fn show_settings(&self, page: &str) {
        let Some(bus) = self.window.application().and_then(|a| a.dbus_connection()) else { return };
        let args = ("show-panel", vec![page.to_variant()], std::collections::HashMap::<String, glib::Variant>::new()).to_variant();
        bus.call(Some("com.splashos.Settings"), "/com/splashos/Settings", "org.freedesktop.Application", "ActivateAction", Some(&args), None, gio::DBusCallFlags::NONE, -1, gio::Cancellable::NONE, |r| {
            if let Err(e) = r {
                eprintln!("splash-media: Settings: {e}");
            }
        });
    }

    fn at_home(&self) -> bool {
        self.pages.visible_child_name().as_deref() == Some("home")
    }

    fn show_mini(&self) {
        self.mini.set_reveal_child(self.at_home() && self.player.playing_something());
    }

    fn actions(self: &Rc<Self>, app: &adw::Application) {
        let add = |name: &str, keys: &[&str], f: fn(&Rc<Window>)| {
            let me = Rc::downgrade(self);
            ui::action(app, &self.window, "win", name, keys, move || {
                if let Some(w) = me.upgrade() {
                    f(&w);
                }
            });
        };
        add("open", &["<Ctrl>o"], |w| w.choose("Open", &["video/*", "audio/*", "image/*"], |w, files| w.open_files(&files)));
        add("new-playlist", &["<Ctrl>n"], |w| {
            lists::add_to_playlist(w, Vec::new());
        });
        add("add-playing", &["<Ctrl>d"], |w| {
            let (all, at) = w.player.tracks_now();
            if let Some(t) = at.and_then(|i| all.get(i)) {
                lists::add_to_playlist(w, vec![t.clone()]);
            }
        });
        add("save", &["<Ctrl>s"], |w| w.save_playing());
        add("save-queue", &[], |w| {
            let (all, _) = w.player.tracks_now();
            if !all.is_empty() {
                lists::add_to_playlist(w, all);
            }
        });
        add("add-subtitles", &[], |w| w.choose("Add Subtitles", &["application/x-subrip", "text/vtt", "text/x-ssa", "text/*"], |w, files| {
            for f in files.iter().filter_map(|f| f.path()) {
                w.player.mpv.command(&["sub-add", &f.to_string_lossy(), "select"]);
            }
        }));
        add("channel", &[], |w| {
            let n = w.player.now.borrow().clone();
            if !n.channel_id.is_empty() {
                w.open_channel(&Who { id: n.channel_id, name: n.channel, ..Default::default() });
            }
        });
        add("address", &["<Ctrl>l"], Window::ask_address);
        add("player", &[], |w| w.show_player());
        add("fullscreen", &["F11"], |w| {
            if w.window.is_fullscreen() || w.at_home() { w.window.unfullscreen() } else { w.window.fullscreen() }
        });
        add("clear-history", &[], |w| {
            w.home_history().clear();
            w.home.refresh();
        });
        add("settings", &["<Ctrl>comma"], |w| w.show_settings(&format!("app/{APP_ID}")));
        add("find", &["<Ctrl>f"], |w| {
            if w.at_home() {
                w.nav.pop_to_tag("home");
                w.split.set_show_content(true);
                w.home.go(Spot::Search);
                w.home.search.grab_focus();
            }
        });
        add("accounts", &[], |w| w.show_settings("accounts"));
        add("close", &["<Ctrl>w", "<Ctrl>q"], |w| w.window.close());
    }

    fn home_history(&self) -> &crate::history::History {
        &self.player.history
    }

    fn wire(self: &Rc<Self>, app: &adw::Application) {
        let me = Rc::downgrade(self);
        self.player.back.connect_clicked(move |_| {
            if let Some(w) = me.upgrade() {
                w.show_home();
            }
        });
        let me = Rc::downgrade(self);
        self.viewer.back.connect_clicked(move |_| {
            if let Some(w) = me.upgrade() {
                w.show_home();
            }
        });
        self.viewer.fullscreen.set_action_name(Some("win.fullscreen"));
        self.player.fullscreen.set_action_name(Some("win.fullscreen"));
        let (p, v) = (Rc::downgrade(&self.player), Rc::downgrade(&self.viewer));
        self.window.connect_fullscreened_notify(move |w| {
            if let (Some(p), Some(v)) = (p.upgrade(), v.upgrade()) {
                let (icon, tip) = if w.is_fullscreen() { ("view-restore-symbolic", "Leave Fullscreen (Esc)") } else { ("view-fullscreen-symbolic", "Fullscreen (F)") };
                p.fullscreen.set_icon_name(icon);
                p.fullscreen.set_tooltip_text(Some(tip));
                p.back.set_visible(!w.is_fullscreen());
                v.fullscreen.set_icon_name(icon);
                v.fullscreen.set_tooltip_text(Some(tip));
                v.back.set_visible(!w.is_fullscreen());
                v.poke();
            }
        });

        let (me, a) = (Rc::downgrade(self), app.clone());
        self.player.follow(move |n| {
            let Some(w) = me.upgrade() else { return };
            w.window.set_title(Some(if n.title.is_empty() { "Media" } else { &n.title }));
            w.mini_title.set_label(&n.title);
            if let Some(a) = w.window.lookup_action("channel").and_downcast::<gio::SimpleAction>() {
                a.set_enabled(!n.channel_id.is_empty());
            }
            if let Some(a) = w.window.lookup_action("save").and_downcast::<gio::SimpleAction>() {
                a.set_enabled(crate::save::online(&n.uri));
            }
            // stopped: nothing to look at any longer
            let had = w.had.replace(!n.uri.is_empty());
            if had && n.uri.is_empty() && w.pages.visible_child_name().as_deref() == Some("player") {
                w.show_home();
            }
            w.show_mini();
            // no blank screen in a video, no sleep in a song
            let flags = match (n.playing && !n.uri.is_empty(), n.video) {
                (true, true) => gtk::ApplicationInhibitFlags::IDLE | gtk::ApplicationInhibitFlags::SUSPEND,
                (true, false) => gtk::ApplicationInhibitFlags::SUSPEND,
                _ => gtk::ApplicationInhibitFlags::empty(),
            };
            let key = flags.bits();
            if w.awake.get() >> 16 != key || (key == 0) != (w.awake.get() == 0) {
                if w.awake.get() & 0xffff != 0 {
                    a.uninhibit(w.awake.get() & 0xffff);
                }
                w.awake.set(if key == 0 { 0 } else { key << 16 | (a.inhibit(Some(&w.window), flags, Some("Playing")) & 0xffff) });
            }
        });
        // the first video gives the window its shape, when it is looked at
        let me = Rc::downgrade(self);
        self.player.sized.replace(Some(Box::new(move |vw, vh| {
            let Some(w) = me.upgrade().filter(|w| w.pages.visible_child_name().as_deref() == Some("player") && !w.window.is_maximized() && !w.window.is_fullscreen() && !w.fitted.replace(true)) else { return };
            let screen = w.window.surface().and_then(|s| gtk::prelude::WidgetExt::display(&w.window).monitor_at_surface(&s)).map(|m| m.geometry());
            let (mw, mh) = screen.map_or((1280.0, 720.0), |g| (g.width() as f64 * 0.75, g.height() as f64 * 0.75));
            let (vw, vh) = (vw as f64, vh as f64);
            // its own size, but not smaller than the window was, nor larger than the screen
            let now = (w.window.width() as f64 / vw).min(w.window.height() as f64 / vh);
            let k = now.max(1.0).min(mw / vw).min(mh / vh);
            let shape = ((vw * k) as i32, (vh * k) as i32);
            w.sizes.set(Some([w.window.default_size(), shape]));
            w.window.set_default_size(shape.0, shape.1);
        })));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(w) = me.upgrade() else { return glib::Propagation::Proceed };
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
                // the text of a paused video
                let still = &w.player.still;
                let done = mods.contains(gdk::ModifierType::CONTROL_MASK) && match key.to_lower() {
                    gdk::Key::c => still.copy(),
                    gdk::Key::a => still.select_all(),
                    _ => false,
                };
                return if done { glib::Propagation::Stop } else { glib::Propagation::Proceed };
            }
            let ours = match key.to_lower() {
                gdk::Key::f => {
                    w.player.fullscreen.emit_clicked();
                    true
                }
                gdk::Key::Escape if w.player.still.leave() => true,
                gdk::Key::Escape if w.window.is_fullscreen() => {
                    w.window.unfullscreen();
                    true
                }
                _ => w.player.key(key),
            };
            if ours { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.player.page.add_controller(keys);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(w) = me.upgrade() else { return glib::Propagation::Proceed };
            let v = &w.viewer;
            if v.in_menu() {
                return glib::Propagation::Proceed;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK) && key.to_lower() == gdk::Key::c {
                let _ = v.page.activate_action("viewer.copy", None);
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK) && key.to_lower() == gdk::Key::s && v.canvas.lifted().is_some() {
                let _ = v.page.activate_action("lift.save", None);
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK) && key.to_lower() == gdk::Key::a {
                v.select_all();
                return glib::Propagation::Stop;
            }
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
                return glib::Propagation::Proceed;
            }
            match key.to_lower() {
                gdk::Key::f => v.fullscreen.emit_clicked(),
                gdk::Key::Escape if v.leave_text() => {}
                gdk::Key::Escape if w.window.is_fullscreen() => w.window.unfullscreen(),
                gdk::Key::Escape => v.back.emit_clicked(),
                _ if v.key(key) => {}
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.viewer.page.add_controller(keys);

        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = Rc::downgrade(self);
        drop.connect_drop(move |t, v, _, _| {
            // (an object of the picture that is let go here again)
            if t.current_drop().is_some_and(|d| d.drag().is_some()) {
                return false;
            }
            let (Some(w), Ok(files)) = (me.upgrade(), v.get::<gdk::FileList>()) else { return false };
            w.open_files(&files.files());
            true
        });
        self.window.add_controller(drop);

        let me = Rc::downgrade(self);
        self.window.connect_close_request(move |window| {
            if let Some(w) = me.upgrade() {
                w.player.remember();
                let s = w.settings.borrow_mut();
                s.set_int("volume", w.player.mpv.number("volume") as i32);
                // the size of the media centre, not of the last video
                if !w.fitted.get() && !window.is_maximized() && !window.is_fullscreen() {
                    s.set_int("width", window.width());
                    s.set_int("height", window.height());
                }
            }
            WINDOW.set(None);
            glib::Propagation::Proceed
        });
        // the session ends the app
        let me = Rc::downgrade(self);
        app.connect_shutdown(move |_| {
            if let Some(w) = me.upgrade() {
                w.player.remember();
            }
        });
    }

    fn choose(self: &Rc<Self>, title: &str, types: &[&str], f: impl Fn(&Rc<Window>, Vec<gio::File>) + 'static) {
        let filter = gtk::FileFilter::new();
        types.iter().for_each(|t| filter.add_mime_type(t));
        filter.set_name(Some("Videos, Music and Pictures"));
        let all = gtk::FileFilter::new();
        all.add_pattern("*");
        all.set_name(Some("All Files"));
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.extend_from_slice(&[filter, all]);
        let dialog = gtk::FileDialog::builder().title(title).filters(&filters).modal(true).build();
        let me = Rc::downgrade(self);
        dialog.open_multiple(Some(&self.window), gio::Cancellable::NONE, move |r| {
            if let (Some(w), Ok(files)) = (me.upgrade(), r) {
                f(&w, files.iter::<gio::File>().flatten().collect());
            }
        });
    }

    fn ask_address(self: &Rc<Self>) {
        let entry = adw::EntryRow::builder().title("Address").input_purpose(gtk::InputPurpose::Url).activates_default(true).build();
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        list.append(&entry);
        let dialog = adw::AlertDialog::builder().heading("Open an Address").body("A video page, such as one of YouTube, or the address of a stream.").extra_child(&list).default_response("open").close_response("cancel").build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("open", "_Open")]);
        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("open", false);
        dialog.set_default_response(Some("open"));
        let d = dialog.downgrade();
        entry.connect_changed(move |e| {
            if let Some(d) = d.upgrade() {
                d.set_response_enabled("open", address(&e.text()).is_some());
            }
        });
        let me = Rc::downgrade(self);
        let e = entry.clone();
        dialog.connect_response(Some("open"), move |_, _| {
            if let (Some(w), Some(a)) = (me.upgrade(), address(&e.text())) {
                w.player.open(&[a]);
                w.show_player();
            }
        });
        dialog.present(Some(&self.window));
        entry.grab_focus();
    }
}

/// What someone typed, as an address: streams of the network only.
fn address(text: &str) -> Option<String> {
    let t = text.trim();
    let t = if t.contains("://") || t.is_empty() { t.to_string() } else { format!("https://{t}") };
    let (scheme, rest) = t.split_once("://")?;
    let known = ["https", "http", "rtsp", "rtsps", "rtmp", "rtmps", "srt", "udp", "rtp"].contains(&scheme.to_ascii_lowercase().as_str());
    let host = rest.split('/').next().unwrap_or("");
    (known && !t.contains(char::is_whitespace) && (host.contains('.') || host.contains(':') || host == "localhost")).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn addresses() {
        assert_eq!(address(" youtu.be/x ").as_deref(), Some("https://youtu.be/x"));
        assert_eq!(address("http://localhost/a").as_deref(), Some("http://localhost/a"));
        for bad in ["", "hello", "two words.com", "file:///etc/passwd", "av://lavfi:x"] {
            assert_eq!(address(bad), None, "{bad}");
        }
    }
}
