//! The window: the media centre and the player, one at a time.

use crate::history::History;
use crate::home::{Card, Home};
use crate::player::Player;
use crate::prefs::{self, Prefs};
use crate::ui::{self, Settings};
use crate::web::{self, Ask};
use crate::{mpris, APP_ID};
use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct Window {
    pub window: adw::ApplicationWindow,
    pub pages: gtk::Stack,
    pub home: Rc<Home>,
    pub player: Rc<Player>,
    /// what plays while the media centre is shown
    pub mini: gtk::Revealer,
    pub mini_title: gtk::Label,
    settings: RefCell<Settings>,
    /// the user's own window size is not changed
    fitted: Cell<bool>,
    /// something was loaded
    had: Cell<bool>,
    awake: Cell<u32>,
    watch: RefCell<Option<gio::FileMonitor>>,
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<Window>>> = const { RefCell::new(None) };
}

pub fn startup(app: &adw::Application) {
    ui::style(include_str!("style.css"));
    ui::about(app, APP_ID, "Media Player");
}

/// The one window; made when there is none.
pub fn activate(app: &adw::Application) -> Option<Rc<Window>> {
    if let Some(w) = WINDOW.with_borrow(|w| w.clone()) {
        w.window.present();
        return Some(w);
    }
    let history = History::open(glib::user_data_dir().join("splash-player/history.json"));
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
                    w.player.set_prefs(p);
                }
            }));
            WINDOW.set(Some(w.clone()));
            Some(w)
        }
        Err(e) => {
            eprintln!("splash-player: {e}");
            None
        }
    }
}

pub fn open(app: &adw::Application, files: &[gio::File]) {
    if let Some(w) = activate(app) {
        w.player.open_files(files);
        w.show_player();
    }
}

impl Window {
    /// `extra`: options for mpv (the tests have no sound card).
    pub fn new(app: &adw::Application, prefs: Prefs, history: History, ask: Ask, extra: &[(&str, &str)]) -> Result<Rc<Window>, String> {
        let settings = Settings::open("splash-player");
        let history = Rc::new(history);
        let player = Player::new(prefs, history.clone(), ask.clone(), extra)?;
        player.mpv.set("volume", &settings.int("volume", 100).clamp(0, 100).to_string());

        let slot: Rc<RefCell<std::rc::Weak<Window>>> = Rc::default();
        let s = slot.clone();
        let home = Home::new(history, ask, move |c| {
            if let Some(w) = s.borrow().upgrade() {
                w.play(c);
            }
        });
        let menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append(Some("_Open…"), Some("win.open"));
        first.append(Some("Open _Address…"), Some("win.address"));
        menu.append_section(None, &first);
        let second = gio::Menu::new();
        second.append(Some("_Clear Watch History"), Some("win.clear-history"));
        second.append(Some("_Settings"), Some("win.settings"));
        second.append(Some("_About Media Player"), Some("app.about"));
        menu.append_section(None, &second);
        home.header.pack_end(&gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).tooltip_text("Main Menu").primary(true).build());

        // the bar with what plays, below the media centre
        let mini_title = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["heading"]).build();
        let to_player = gtk::Button::builder().child(&mini_title).css_classes(["flat"]).hexpand(true).tooltip_text("Back to the Player").action_name("win.player").build();
        let mini_play = gtk::Button::builder().css_classes(["circular", "flat"]).build();
        let mini_stop = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Stop").css_classes(["circular", "flat"]).build();
        player.play.bind_property("icon-name", &mini_play, "icon-name").sync_create().build();
        player.play.bind_property("tooltip-text", &mini_play, "tooltip-text").sync_create().build();
        let bar = gtk::Box::builder().spacing(6).css_classes(["toolbar"]).build();
        bar.append(&to_player);
        bar.append(&mini_play);
        bar.append(&mini_stop);
        let mini = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideUp).child(&bar).build();
        home.page.add_bottom_bar(&mini);

        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        pages.add_named(&home.page, Some("home"));
        pages.add_named(&player.page, Some("player"));
        let window = adw::ApplicationWindow::builder().application(app).title("Media Player").width_request(360).height_request(294).content(&pages).build();
        window.set_default_size(settings.int("width", 1040), settings.int("height", 700));
        // tabs below on a narrow window
        let below = adw::ViewSwitcherBar::builder().stack(&home.stack).build();
        home.page.add_bottom_bar(&below);
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 620.0, adw::LengthUnit::Sp));
        narrow.add_setter(&below, "reveal", Some(&true.to_value()));
        narrow.add_setter(&home.header, "title-widget", Some(&adw::WindowTitle::new("Media Player", "").to_value()));
        narrow.add_setter(&player.page, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);

        let w = Rc::new(Window { window, pages, home, player, mini, mini_title, settings: RefCell::new(settings), fitted: Cell::new(false), had: Cell::new(false), awake: Cell::new(0), watch: RefCell::default() });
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

    pub fn show_player(&self) {
        self.pages.set_visible_child_name("player");
        self.show_mini();
        self.player.area.grab_focus();
        self.player.poke();
    }

    pub fn show_home(&self) {
        self.window.unfullscreen();
        self.player.remember();
        self.pages.set_visible_child_name("home");
        self.show_mini();
        self.home.refresh();
    }

    /// A page of SplashOS Settings.
    fn show_settings(&self, page: &str) {
        let Some(bus) = self.window.application().and_then(|a| a.dbus_connection()) else { return };
        let args = ("show-panel", vec![page.to_variant()], std::collections::HashMap::<String, glib::Variant>::new()).to_variant();
        bus.call(Some("com.splashos.Settings"), "/com/splashos/Settings", "org.freedesktop.Application", "ActivateAction", Some(&args), None, gio::DBusCallFlags::NONE, -1, gio::Cancellable::NONE, |r| {
            if let Err(e) = r {
                eprintln!("splash-player: Settings: {e}");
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
        add("open", &["<Ctrl>o"], |w| w.choose("Open", &["video/*", "audio/*"], |w, files| {
            w.player.open_files(&files);
            w.show_player();
        }));
        add("add-subtitles", &[], |w| w.choose("Add Subtitles", &["application/x-subrip", "text/vtt", "text/x-ssa", "text/*"], |w, files| {
            for f in files.iter().filter_map(|f| f.path()) {
                w.player.mpv.command(&["sub-add", &f.to_string_lossy(), "select"]);
            }
        }));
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
        self.player.fullscreen.set_action_name(Some("win.fullscreen"));
        let p = Rc::downgrade(&self.player);
        self.window.connect_fullscreened_notify(move |w| {
            if let Some(p) = p.upgrade() {
                let (icon, tip) = if w.is_fullscreen() { ("view-restore-symbolic", "Leave Fullscreen (Esc)") } else { ("view-fullscreen-symbolic", "Fullscreen (F)") };
                p.fullscreen.set_icon_name(icon);
                p.fullscreen.set_tooltip_text(Some(tip));
                p.back.set_visible(!w.is_fullscreen());
            }
        });

        let (me, a) = (Rc::downgrade(self), app.clone());
        self.player.follow(move |n| {
            let Some(w) = me.upgrade() else { return };
            w.window.set_title(Some(if n.title.is_empty() { "Media Player" } else { &n.title }));
            w.mini_title.set_label(&n.title);
            // stopped: nothing to look at any longer
            let had = w.had.replace(!n.uri.is_empty());
            if had && n.uri.is_empty() && !w.at_home() {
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
        // the first video gives the window its shape
        let me = Rc::downgrade(self);
        self.player.sized.replace(Some(Box::new(move |vw, vh| {
            let Some(w) = me.upgrade().filter(|w| !w.window.is_maximized() && !w.window.is_fullscreen() && !w.fitted.replace(true)) else { return };
            let screen = w.window.surface().and_then(|s| gtk::prelude::WidgetExt::display(&w.window).monitor_at_surface(&s)).map(|m| m.geometry());
            let (mw, mh) = screen.map_or((1280.0, 720.0), |g| (g.width() as f64 * 0.75, g.height() as f64 * 0.75));
            let (vw, vh) = (vw as f64, vh as f64);
            // its own size, but not smaller than the window was, nor larger than the screen
            let now = (w.window.width() as f64 / vw).min(w.window.height() as f64 / vh);
            let k = now.max(1.0).min(mw / vw).min(mh / vh);
            w.window.set_default_size((vw * k) as i32, (vh * k) as i32);
        })));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(w) = me.upgrade() else { return glib::Propagation::Proceed };
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
                return glib::Propagation::Proceed;
            }
            let ours = match key.to_lower() {
                gdk::Key::f => {
                    w.player.fullscreen.emit_clicked();
                    true
                }
                gdk::Key::Escape if w.window.is_fullscreen() => {
                    w.window.unfullscreen();
                    true
                }
                _ => w.player.key(key),
            };
            if ours { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.player.page.add_controller(keys);

        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = Rc::downgrade(self);
        drop.connect_drop(move |_, v, _, _| {
            let (Some(w), Ok(files)) = (me.upgrade(), v.get::<gdk::FileList>()) else { return false };
            w.player.open_files(&files.files());
            w.show_player();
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
        filter.set_name(Some("Media"));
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
        let entry = adw::EntryRow::builder().title("Address").input_purpose(gtk::InputPurpose::Url).build();
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        list.append(&entry);
        let dialog = adw::AlertDialog::builder().heading("Open an Address").body("A video page, such as one of YouTube, or the address of a stream.").extra_child(&list).default_response("open").close_response("cancel").build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("open", "_Open")]);
        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("open", false);
        let d = dialog.downgrade();
        entry.connect_changed(move |e| {
            if let Some(d) = d.upgrade() {
                d.set_response_enabled("open", address(&e.text()).is_some());
            }
        });
        let d = dialog.downgrade();
        entry.connect_entry_activated(move |e| {
            if let Some(d) = d.upgrade().filter(|_| address(&e.text()).is_some()) {
                d.emit_by_name::<()>("response", &[&"open"]);
                d.force_close();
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
