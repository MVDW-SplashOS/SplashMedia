//! The page with the picture: mpv, the controls over it that go away while
//! a video plays, and the playlist at the side.

use crate::still::Still;
use crate::history::{Entry, History};
use crate::library;
use crate::mpv::{Event, Mpv};
use crate::playlists::Entry as Track;
use crate::prefs::Prefs;
use crate::sponsor::{self, Part};
use crate::web::{self, Ask};
use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Without the mouse moving, the controls go after this.
const AWAY: Duration = Duration::from_millis(2500);
const SUBTITLES: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "sup"];
const SPEEDS: &[&str] = &["0.5", "0.75", "1", "1.25", "1.5", "1.75", "2"];

/// What is played now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// empty: nothing
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// of an online video: name and id
    pub channel: String,
    pub channel_id: String,
    pub picture: String,
    /// a file: address with a picture of it, for the shell
    pub art: String,
    pub duration: f64,
    pub playing: bool,
    pub video: bool,
    pub first: bool,
    pub last: bool,
}

pub struct Player {
    pub mpv: Rc<Mpv>,
    pub page: adw::OverlaySplitView,
    pub area: gtk::GLArea,
    pub history: Rc<History>,
    pub now: RefCell<Now>,
    pub position: Cell<f64>,
    /// the text of a paused video
    pub still: Rc<Still>,
    pub controls: gtk::Revealer,
    pub header: gtk::Revealer,
    pub play: gtk::Button,
    pub seek: gtk::Scale,
    pub volume: gtk::Scale,
    pub list: gtk::ListBox,
    pub back: gtk::Button,
    pub fullscreen: gtk::Button,
    pub tracks: gio::Menu,
    pub toasts: adw::ToastOverlay,
    pub actions: gio::SimpleActionGroup,
    title: adw::WindowTitle,
    /// what is shown for music
    pub music: gtk::Overlay,
    pub cover: gtk::Picture,
    backdrop: gtk::Picture,
    note: gtk::Image,
    /// over the last picture of the video before, until there is a new one
    pub curtain: gtk::Picture,
    music_title: gtk::Label,
    music_artist: gtk::Label,
    /// whose cover it is
    cover_of: RefCell<String>,
    busy: gtk::Spinner,
    elapsed: gtk::Label,
    left: gtk::Label,
    pub previous: gtk::Button,
    pub next: gtk::Button,
    volume_button: gtk::MenuButton,
    menus: Vec<gtk::MenuButton>,
    pub chapters: gio::Menu,
    pub chapters_button: gtk::MenuButton,
    /// where the chapters start, and their names
    names: RefCell<Vec<(f64, String)>>,
    /// the chapter that plays, on the button with all of them
    pub chapter: gtk::Label,
    /// the chapters in the seek bar, and what is skipped
    pub marks: gtk::DrawingArea,
    /// above the seek bar: the time below the pointer, and its chapter
    pub bubble: gtk::Label,
    bubble_timer: RefCell<Option<glib::SourceId>>,
    /// what SponsorBlock knows of this video, and which of it is played after all
    pub parts: RefCell<Vec<Part>>,
    kept: RefCell<HashSet<usize>>,
    skip_toast: RefCell<Option<adw::Toast>>,
    /// on the way past one of them: the position is still in it
    skipping: Cell<bool>,
    /// when somebody last moved to another place
    moved: Cell<Option<Instant>>,
    /// chapters and subtitles for this address, once it is open
    extras: RefCell<Option<(String, web::Extras)>>,
    prefs: RefCell<Prefs>,
    ask: Ask,
    /// title and picture of online videos, by address
    known: RefCell<HashMap<String, (String, String)>>,
    looking: RefCell<Option<web::Job>>,
    /// stopped by us: not an error to show
    quiet: Cell<bool>,
    /// where to start with what is opened next, and which that is
    from: RefCell<Option<(String, f64)>>,
    /// something is about to open: what mpv says is about the one before
    loading: Cell<bool>,
    syncing: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    pointer: Cell<(f64, f64)>,
    /// `sub-pos` of mpv
    raised: Cell<i32>,
    changed: RefCell<Vec<Rc<dyn Fn(&Now)>>>,
    seeked: RefCell<Option<Box<dyn Fn(f64)>>>,
    pub sized: RefCell<Option<Box<dyn Fn(i32, i32)>>>,
}

/// 3:07, 1:02:03
pub fn clock(seconds: f64) -> String {
    let s = if seconds.is_finite() { seconds.max(0.0) as u64 } else { 0 };
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// An address for what mpv calls a path.
pub fn uri(path: &str) -> String {
    if path.contains("://") { path.into() } else { gio::File::for_path(path).uri().into() }
}

fn round(icon: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["circular", "flat"]).valign(gtk::Align::Center).build()
}

impl Player {
    pub fn new(prefs: Prefs, history: Rc<History>, ask: Ask, extra: &[(&str, &str)]) -> Result<Rc<Player>, String> {
        let shots = glib::user_special_dir(glib::UserDirectory::Pictures).unwrap_or_else(glib::home_dir).join("Screenshots");
        let shots = shots.to_string_lossy().into_owned();
        let own = prefs.options();
        let mut options = vec![
            ("vo", "libmpv"), ("idle", "yes"), ("keep-open", "yes"), ("ytdl", "no"), ("terminal", "no"), ("osd-level", "0"),
            ("input-default-bindings", "no"), ("input-vo-keyboard", "no"), ("sub-auto", "fuzzy"), ("audio-client-name", "Media"),
            ("volume-max", "100"), ("image-display-duration", "inf"), ("audio-display", "no"), ("screenshot-directory", shots.as_str()), ("screenshot-template", "%F %P"),
        ];
        // Only through the sound server. mpv's own list goes on to ALSA, which
        // keeps the card for itself: every other program then stands still at
        // its first sound. Without a server the video plays silently.
        options.push(("ao", "pipewire,pulse"));
        options.extend(own.iter().map(|(k, v)| (*k, v.as_str())));
        options.extend(extra);
        let mpv = Mpv::new(&options)?;

        let area = crate::video::new(&mpv);
        let picture = |class: &str| gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).css_classes([class]).build();
        let (cover, backdrop) = (picture("cover-art"), picture("backdrop"));
        let note = gtk::Image::builder().icon_name("audio-x-generic-symbolic").pixel_size(96).css_classes(["dim-label"]).build();
        let art = gtk::Overlay::builder().child(&note).overflow(gtk::Overflow::Hidden).css_classes(["art"]).build();
        art.add_overlay(&cover);
        // square, and as large as there is room for
        let square = gtk::AspectFrame::builder().ratio(1.0).obey_child(false).child(&art).vexpand(true).build();
        let text = |class: &str| gtk::Label::builder().css_classes([class]).ellipsize(pango::EllipsizeMode::End).justify(gtk::Justification::Center).build();
        let (music_title, music_artist) = (text("title-1"), text("title-4"));
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["now-playing"]).build();
        words.append(&adw::Clamp::builder().maximum_size(420).child(&square).build());
        music_title.set_margin_top(18);
        words.append(&music_title);
        words.append(&music_artist);
        let music = gtk::Overlay::builder().child(&backdrop).css_classes(["picture"]).overflow(gtk::Overflow::Hidden).visible(false).can_target(false).build();
        music.add_overlay(&words);
        let busy = gtk::Spinner::builder().width_request(48).height_request(48).halign(gtk::Align::Center).valign(gtk::Align::Center).visible(false).can_target(false).build();

        // the bar at the top
        let title = adw::WindowTitle::new("", "");
        let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Media Centre").build();
        let list_button = gtk::ToggleButton::builder().icon_name("view-list-symbolic").tooltip_text("Playlist (P)").build();
        let bar = adw::HeaderBar::builder().title_widget(&title).build();
        bar.pack_start(&back);
        bar.pack_end(&list_button);
        let header = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::Crossfade).reveal_child(true).child(&bar).valign(gtk::Align::Start).build();

        // the controls
        let time = |chars| gtk::Label::builder().css_classes(["numeric", "caption"]).width_chars(chars).label("0:00").build();
        let (elapsed, left) = (time(5), time(6));
        let seek = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 5.0);
        seek.set_hexpand(true);
        seek.update_property(&[gtk::accessible::Property::Label("Position")]);
        let line = gtk::Box::builder().spacing(6).build();
        line.append(&elapsed);
        let marks = gtk::DrawingArea::builder().can_target(false).build();
        let bar_with_marks = gtk::Overlay::builder().child(&seek).build();
        bar_with_marks.add_overlay(&marks);
        line.append(&bar_with_marks);
        line.append(&left);
        // the chapter that plays; pressed: all of them
        let chapter = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).css_classes(["caption-heading"]).build();
        let words = gtk::Box::builder().spacing(6).build();
        words.append(&gtk::Image::from_icon_name("user-bookmarks-symbolic"));
        words.append(&chapter);
        let chapters_button = gtk::MenuButton::builder().child(&words).tooltip_text("Chapters").css_classes(["flat", "chapter"]).direction(gtk::ArrowType::Up).halign(gtk::Align::Start).visible(false).build();
        let bubble = gtk::Label::builder().css_classes(["bubble", "caption-heading", "numeric"]).ellipsize(pango::EllipsizeMode::End).max_width_chars(48).halign(gtk::Align::Start).valign(gtk::Align::End).can_target(false).visible(false).build();
        let previous = round("media-skip-backward-symbolic", "Previous (Page Up)");
        let rewind = round("media-seek-backward-symbolic", "Back 10 Seconds (←)");
        let play = round("media-playback-start-symbolic", "Play (Space)");
        play.add_css_class("play");
        let forward = round("media-seek-forward-symbolic", "Forward 10 Seconds (→)");
        let next = round("media-skip-forward-symbolic", "Next (Page Down)");
        let middle = gtk::Box::builder().spacing(6).build();
        for b in [&previous, &rewind, &play, &forward, &next] {
            middle.append(b);
        }

        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
        volume.set_width_request(180);
        volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
        let volume_popover = gtk::Popover::builder().child(&volume).build();
        let menu_button = |icon: &str, tip: &str| gtk::MenuButton::builder().icon_name(icon).tooltip_text(tip).css_classes(["circular", "flat"]).direction(gtk::ArrowType::Up).valign(gtk::Align::Center).build();
        let volume_button = menu_button("audio-volume-high-symbolic", "Volume (↑ ↓, M mutes)");
        volume_button.set_popover(Some(&volume_popover));

        let tracks = gio::Menu::new();
        let tracks_button = menu_button("media-view-subtitles-symbolic", "Subtitles and Audio");
        tracks_button.set_menu_model(Some(&tracks));
        let chapters = gio::Menu::new();
        chapters_button.set_menu_model(Some(&chapters));
        let more = gio::Menu::new();
        let speeds = gio::Menu::new();
        for s in SPEEDS {
            speeds.append(Some(&if *s == "1" { "Normal".to_string() } else { format!("{s}×") }), Some(&format!("player.speed::{s}")));
        }
        more.append_submenu(Some("_Speed"), &speeds);
        let repeat = gio::Menu::new();
        repeat.append(Some("_Repeat This"), Some("player.repeat"));
        repeat.append(Some("Repeat _Playlist"), Some("player.repeat-list"));
        repeat.append(Some("S_huffle Playlist"), Some("player.shuffle"));
        more.append_section(None, &repeat);
        let keep = gio::Menu::new();
        keep.append(Some("_Add to Playlist…"), Some("win.add-playing"));
        let save = gio::MenuItem::new(Some("Sa_ve with Downloads"), Some("win.save"));
        save.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        keep.append_item(&save);
        let channel = gio::MenuItem::new(Some("_Go to Channel"), Some("win.channel"));
        channel.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        keep.append_item(&channel);
        more.append_section(None, &keep);
        let picture = gio::Menu::new();
        picture.append(Some("Save the P_icture"), Some("player.screenshot"));
        more.append_section(None, &picture);
        let more_button = menu_button("view-more-symbolic", "More");
        more_button.set_menu_model(Some(&more));
        let fullscreen = round("view-fullscreen-symbolic", "Fullscreen (F)");
        let end = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
        end.append(&volume_button);
        end.append(&tracks_button);
        end.append(&more_button);
        end.append(&fullscreen);
        let buttons = gtk::CenterBox::builder().center_widget(&middle).end_widget(&end).build();
        // SplashAdwaita's glass; the rest of it is in style.css
        let panel = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).css_classes(["controls", "liquid-glass"]).build();
        panel.append(&chapters_button);
        panel.append(&line);
        panel.append(&buttons);
        let clamp = adw::Clamp::builder().maximum_size(760).child(&panel).margin_start(12).margin_end(12).margin_bottom(12).build();
        let controls = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::Crossfade).reveal_child(true).child(&clamp).valign(gtk::Align::End).build();

        let over = gtk::Overlay::builder().child(&area).css_classes(["picture"]).build();
        let curtain = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).can_target(false).css_classes(["curtain"]).build();
        over.add_overlay(&curtain);
        let still = Still::new();
        over.add_overlay(&still.canvas);
        over.add_overlay(&music);
        over.add_overlay(&busy);
        over.add_overlay(&controls);
        over.add_overlay(&bubble);
        over.add_overlay(&still.bar);
        over.add_overlay(&header);
        let toasts = adw::ToastOverlay::new();
        toasts.add_css_class("above-controls");
        toasts.set_child(Some(&over));

        // the playlist
        let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        list.update_property(&[gtk::accessible::Property::Label("Playlist")]);
        let side = adw::ToolbarView::new();
        let side_bar = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).title_widget(&adw::WindowTitle::new("Playing", "")).build();
        side_bar.pack_end(&gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Save as Playlist…").action_name("win.save-queue").build());
        side.add_top_bar(&side_bar);
        side.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).build()));
        let page = adw::OverlaySplitView::builder().pin_sidebar(true).content(&toasts).sidebar(&side).sidebar_position(gtk::PackType::End).show_sidebar(false).min_sidebar_width(240.0).max_sidebar_width(320.0).build();
        page.bind_property("show-sidebar", &list_button, "active").bidirectional().sync_create().build();

        let menus = vec![volume_button.clone(), tracks_button, more_button, chapters_button.clone()];
        let actions = gio::SimpleActionGroup::new();
        page.insert_action_group("player", Some(&actions));
        let p = Rc::new(Player {
            mpv, page, area, history, now: RefCell::default(), position: Cell::new(0.0), still, controls, header, play, seek, volume, list, back, fullscreen, tracks, toasts, actions, title, music, cover, backdrop, note, curtain, music_title, music_artist, cover_of: RefCell::default(), busy, elapsed, left, previous, next, volume_button, menus,
            chapters, chapters_button, names: RefCell::default(), chapter, marks, bubble, bubble_timer: RefCell::default(), parts: RefCell::default(), kept: RefCell::default(), skip_toast: RefCell::default(), skipping: Cell::new(false), moved: Cell::new(None), extras: RefCell::default(), prefs: RefCell::new(prefs), ask, known: RefCell::default(), looking: RefCell::default(), quiet: Cell::new(false), from: RefCell::default(), loading: Cell::new(false), syncing: Cell::new(false), timer: RefCell::default(), pointer: Cell::new((-1.0, -1.0)), raised: Cell::new(100), changed: RefCell::default(), seeked: RefCell::default(), sized: RefCell::default(),
        });
        p.history.enabled.set(p.prefs.borrow().resume);
        p.make_actions();
        p.wire(&over, &rewind, &forward);
        p.still.wire(&p);
        let me = Rc::downgrade(&p);
        p.mpv.listen(move |e| {
            if let Some(p) = me.upgrade() {
                p.event(e);
            }
        });
        p.mpv.observe(&["pause", "time-pos", "duration", "media-title", "metadata", "track-list", "playlist", "chapter-list", "chapter", "volume", "mute", "speed", "idle-active", "paused-for-cache", "seekable", "loop-file", "loop-playlist", "dwidth"]);
        Ok(p)
    }

    // ---- what others use --------------------------------------------------

    /// Plays these addresses, as a new playlist.
    pub fn open(self: &Rc<Self>, uris: &[String]) {
        let Some((first, rest)) = uris.split_first() else { return };
        self.stop_looking();
        self.mpv.set("pause", "no");
        self.mpv.command(&["loadfile", first, "replace"]);
        self.add(rest);
        self.poke();
    }

    /// Plays these, starting with number `at`.
    pub fn open_tracks(self: &Rc<Self>, tracks: &[Track], at: usize) {
        let Some(first) = tracks.get(at) else { return };
        for t in tracks {
            // mpv knows better what a file is called
            if t.path().is_none() {
                self.know(&t.uri, &t.title, &t.art());
            }
        }
        let uris = |t: &[Track]| t.iter().map(|t| t.uri.clone()).collect::<Vec<_>>();
        self.open(&[first.uri.clone()]);
        self.add(&uris(&tracks[at + 1..]));
        // the ones before it go before it
        for (i, u) in uris(&tracks[..at]).iter().enumerate() {
            self.mpv.command(&["loadfile", u, "append"]);
            self.mpv.command(&["playlist-move", &(tracks.len() - at + i).to_string(), &i.to_string()]);
        }
    }

    /// When this is opened next, it plays from there, wherever it was left.
    pub fn start_at(&self, uri: &str, seconds: f64) {
        self.from.replace(Some((uri.into(), seconds.max(0.0))));
    }

    /// What is playing, and what comes with it.
    pub fn tracks_now(&self) -> (Vec<Track>, Option<usize>) {
        let v = self.mpv.get("playlist");
        let all = v.as_array().cloned().unwrap_or_default();
        let known = self.known.borrow();
        let tracks = all.iter().map(|e| {
            let address = uri(e["filename"].as_str().unwrap_or(""));
            let (title, picture) = known.get(&address).cloned().unwrap_or_default();
            let title = if title.is_empty() { e["title"].as_str().map_or_else(|| name(&address), String::from) } else { title };
            Track { uri: address, title, picture, ..Default::default() }
        }).collect();
        (tracks, all.iter().position(|e| e["current"] == true))
    }

    /// At the end of the playlist.
    pub fn add(&self, uris: &[String]) {
        for u in uris {
            self.mpv.command(&["loadfile", u, "append"]);
        }
    }

    /// Online videos: what they are called before they are asked.
    pub fn know(&self, uri: &str, title: &str, picture: &str) {
        self.known.borrow_mut().insert(uri.into(), (title.into(), picture.into()));
    }

    /// Files and folders someone chose or dropped. Subtitles go to the video.
    pub fn open_files(self: &Rc<Self>, files: &[gio::File]) {
        let mut uris = Vec::new();
        for f in files {
            let Some(path) = f.path() else {
                uris.push(f.uri().to_string());
                continue;
            };
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            if path.is_dir() {
                uris.extend(library::files(&path).iter().map(|p| gio::File::for_path(p).uri().to_string()));
            } else if SUBTITLES.contains(&ext.as_str()) && self.playing_something() {
                self.mpv.command(&["sub-add", &path.to_string_lossy(), "select"]);
            } else {
                uris.push(f.uri().to_string());
            }
        }
        if uris.is_empty() && !self.playing_something() {
            self.say("There is nothing to play there.");
        }
        self.open(&uris);
    }

    pub fn playing_something(&self) -> bool {
        !self.now.borrow().uri.is_empty()
    }

    pub fn stop(&self) {
        self.remember();
        self.stop_looking();
        self.mpv.command(&["stop"]);
    }

    pub fn toggle(&self) {
        // at the end: again
        if self.mpv.get("eof-reached") == Value::Bool(true) {
            self.mpv.command(&["seek", "0", "absolute"]);
            return self.mpv.set("pause", "no");
        }
        self.mpv.command(&["cycle", "pause"]);
    }

    pub fn seek_to(&self, seconds: f64) {
        self.moved.set(Some(Instant::now()));
        self.skipping.set(false);
        self.mpv.command(&["seek", &format!("{seconds:.3}"), "absolute"]);
    }

    pub fn seek_by(self: &Rc<Self>, seconds: i32) {
        self.skipping.set(false);
        self.mpv.command(&["seek", &seconds.to_string(), "relative"]);
        self.poke();
    }

    pub fn louder(self: &Rc<Self>, by: i32) {
        self.mpv.set("mute", "no");
        self.mpv.command(&["add", "volume", &by.to_string()]);
        self.poke();
    }

    /// Calls `f` when what plays changes (not the position).
    pub fn follow(&self, f: impl Fn(&Now) + 'static) {
        self.changed.borrow_mut().push(Rc::new(f));
    }

    pub fn on_seek(&self, f: impl Fn(f64) + 'static) {
        self.seeked.replace(Some(Box::new(f)));
    }

    pub fn set_prefs(self: &Rc<Self>, p: Prefs) {
        let skip = self.prefs.borrow().skip != p.skip;
        for (k, v) in p.options() {
            self.mpv.set(k, &v);
        }
        self.history.enabled.set(p.resume);
        self.prefs.replace(p);
        if skip {
            self.find_parts();
        }
    }

    /// Asks SponsorBlock about what plays.
    fn find_parts(self: &Rc<Self>) {
        self.parts.take();
        self.kept.take();
        self.skipping.set(false);
        self.marks.queue_draw();
        let address = self.now.borrow().uri.clone();
        let skip = self.prefs.borrow().skip.clone();
        let Some(id) = sponsor::video(&address).filter(|_| !skip.is_empty()).map(String::from) else { return };
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let asked = skip.clone();
            let found = gio::spawn_blocking(move || sponsor::find(&id, &asked)).await.unwrap_or_default();
            // another video, or other settings, by now
            let Some(p) = me.upgrade().filter(|p| p.now.borrow().uri == address && p.prefs.borrow().skip == skip) else { return };
            p.parts.replace(found);
            p.marks.queue_draw();
        });
    }

    /// Does not skip these.
    fn show_part(&self, which: impl Fn(&Part) -> bool) {
        let parts = self.parts.borrow();
        self.kept.borrow_mut().extend(parts.iter().enumerate().filter(|(_, p)| which(p)).map(|(i, _)| i));
    }

    /// Past what is not to be seen, also when somebody goes there.
    fn skip(self: &Rc<Self>, at: f64) {
        let duration = self.now.borrow().duration;
        // the knob is held, and may only pass it
        let moving = self.moved.get().is_some_and(|t| t.elapsed() < Duration::from_millis(500));
        if !self.now.borrow().playing || duration <= 0.0 || moving {
            return;
        }
        let found = sponsor::past(&self.parts.borrow(), |i| !self.kept.borrow().contains(&i), at);
        let Some((to, over)) = found else { return self.skipping.set(false) };
        if self.skipping.replace(true) {
            return;
        }
        let mut names: Vec<&str> = Vec::new();
        for i in &over {
            let name = self.parts.borrow()[*i].kind.name;
            if !names.contains(&name) {
                names.push(name);
            }
        }
        self.mpv.command(&["seek", &format!("{:.3}", to.min(duration)), "absolute"]);
        let toast = adw::Toast::builder().title(format!("Skipped: {}", names.join(", "))).button_label("Undo").timeout(5).priority(adw::ToastPriority::High).build();
        let (me, address) = (Rc::downgrade(self), self.now.borrow().uri.clone());
        toast.connect_button_clicked(move |_| {
            if let Some(p) = me.upgrade().filter(|p| p.now.borrow().uri == address) {
                p.kept.borrow_mut().extend(&over);
                p.skipping.set(false);
                p.mpv.command(&["seek", &format!("{at:.3}"), "absolute"]);
            }
        });
        // instead of the one before: its Undo would go back further
        if let Some(t) = self.skip_toast.replace(Some(toast.clone())) {
            t.dismiss();
        }
        self.toasts.add_toast(toast);
    }

    pub fn say(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }

    /// Where it is now goes into the history.
    pub fn remember(&self) {
        let n = self.now.borrow();
        if n.uri.is_empty() || !n.video || n.duration <= 0.0 {
            return;
        }
        self.history.put(Entry { uri: n.uri.clone(), title: n.title.clone(), position: self.position.get(), duration: n.duration, picture: n.picture.clone(), subtitle: n.channel.clone(), channel: n.channel_id.clone(), ..Default::default() });
    }

    // ---- mpv --------------------------------------------------------------

    fn event(self: &Rc<Self>, e: Event) {
        match e {
            Event::Load(id) => self.load(id),
            Event::Loaded => {
                self.loading.set(false);
                self.busy.set_visible(false);
                // mpv does not tell what is the same as for the one before
                for name in ["media-title", "metadata", "duration", "chapter-list"] {
                    self.property(name, self.mpv.get(name));
                }
                self.add_extras();
            }
            Event::Restart => {
                self.busy.set_visible(false);
                self.curtain.set_visible(false);
                if let Some(f) = &*self.seeked.borrow() {
                    f(self.position.get());
                }
                self.still.changed();
            }
            Event::End(error) => {
                self.busy.set_visible(false);
                if let Some(e) = error.filter(|_| !self.quiet.replace(false)) {
                    let title = self.now.borrow().title.clone();
                    self.say(&format!("“{title}” cannot be played: {e}"));
                }
            }
            Event::Property(name, v) => self.property(&name, v),
        }
    }

    /// mpv is about to open something: where to start, and the streams of a page.
    fn load(self: &Rc<Self>, id: u64) {
        self.remember();
        let path = self.mpv.get("path").as_str().unwrap_or("").to_string();
        let address = uri(&path);
        let (title, picture) = self.known.borrow().get(&address).cloned().unwrap_or_else(|| (name(&address), String::new()));
        self.loading.set(true);
        self.position.set(0.0);
        self.quiet.set(false);
        self.extras.take();
        self.cover_of.take();
        if let Some((_, at)) = self.from.take().filter(|f| f.0 == address) {
            self.mpv.set("file-local-options/start", &format!("{at:.2}"));
        } else if let Some(at) = self.history.position(&address) {
            // a little before, to get into it again
            self.mpv.set("file-local-options/start", &format!("{:.1}", (at - 3.0).max(0.0)));
        }
        self.busy.set_visible(true);
        self.draw_curtain(&address, &picture);
        {
            let n = &mut *self.now.borrow_mut();
            // mpv only tells when it changes
            let playing = self.mpv.get("pause") == Value::Bool(false);
            *n = Now { uri: address.clone(), title: title.clone(), picture, playing, first: n.first, last: n.last, ..Default::default() };
        }
        self.still.changed();
        self.tell();
        // nothing of the one before in the seek bar
        self.property("chapter-list", Value::Null);
        self.property("duration", Value::Null);
        if let Some(t) = self.skip_toast.take() {
            t.dismiss();
        }
        self.find_parts();
        if !web::is_page(&address) {
            return self.mpv.go_on(id);
        }
        self.mpv.set("file-local-options/force-media-title", &title);
        let me = Rc::downgrade(self);
        let quality = self.prefs.borrow().quality.clone();
        let languages = self.languages();
        let page = address.clone();
        let p = web::find(&self.ask, &page, &quality, languages, move |r| {
            let Some(p) = me.upgrade() else { return };
            p.looking.replace(None);
            match r {
                Ok(s) => {
                    p.know(&address, &s.title, &s.picture);
                    let same = p.now.borrow().uri == address;
                    if same {
                        let n = &mut *p.now.borrow_mut();
                        n.title = s.title.clone();
                        n.picture = s.picture;
                        n.channel = s.channel;
                        n.channel_id = s.channel_id;
                    }
                    p.extras.replace(Some((address, s.extras)));
                    p.mpv.set("file-local-options/force-media-title", &s.title);
                    if !s.agent.is_empty() {
                        p.mpv.set("file-local-options/user-agent", &s.agent);
                    }
                    if !s.referrer.is_empty() {
                        p.mpv.set("file-local-options/referrer", &s.referrer);
                    }
                    p.mpv.set("stream-open-filename", &s.source);
                    p.tell();
                }
                Err(e) => {
                    if !p.quiet.replace(true) {
                        p.say(&e);
                    }
                    p.mpv.set("stream-open-filename", "null://");
                }
            }
            p.mpv.go_on(id);
        });
        self.looking.replace(Some(p));
    }

    /// Covers what mpv showed last; with the picture of what comes, if it has one.
    fn draw_curtain(self: &Rc<Self>, address: &str, picture: &str) {
        self.curtain.set_paintable(gdk::Paintable::NONE);
        self.curtain.set_visible(true);
        if picture.is_empty() {
            return;
        }
        let (me, address, picture) = (Rc::downgrade(self), address.to_string(), picture.to_string());
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || gio::File::for_uri(&picture).path().or_else(|| library::download(&picture))).await.ok().flatten();
            let Some(p) = me.upgrade().filter(|p| p.now.borrow().uri == address) else { return };
            if let Some(t) = found.and_then(|f| gdk::Texture::from_filename(f).ok()) {
                p.curtain.set_paintable(Some(&t));
            }
        });
    }

    /// Subtitles somebody can read: Settings', then the system's.
    fn languages(&self) -> Vec<String> {
        let chosen = self.prefs.borrow().subtitle_language.clone();
        let system = glib::language_names();
        let system = system.iter().map(|l| l.split(['.', '@']).next().unwrap_or("").replace('_', "-")).filter(|l| l != "C" && l != "POSIX");
        let mut all: Vec<String> = Vec::new();
        for l in chosen.split(',').map(|l| l.trim().to_string()).chain(system).filter(|l| !l.is_empty()) {
            if !all.contains(&l) {
                all.push(l);
            }
        }
        all
    }

    /// What the page says about the video that just opened.
    fn add_extras(&self) {
        let here = self.now.borrow().uri.clone();
        let Some((_, e)) = self.extras.take().filter(|(a, _)| *a == here) else { return };
        if !e.chapters.is_empty() {
            self.mpv.set_chapters(&e.chapters);
        }
        // as mpv does with the ones in a file: on when Settings names the language
        let base = |l: &str| l.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        let wanted: Vec<String> = self.prefs.borrow().subtitle_language.split(',').map(|l| base(l.trim())).filter(|l| !l.is_empty()).collect();
        let on = wanted.iter().find_map(|w| e.subtitles.iter().position(|s| base(&s.language) == *w));
        for (i, s) in e.subtitles.iter().enumerate() {
            self.mpv.command(&["sub-add", &s.source(), if on == Some(i) { "select" } else { "auto" }, &s.title, &s.language]);
        }
    }

    fn stop_looking(&self) {
        if let Some(p) = self.looking.take() {
            self.quiet.set(true);
            p.force_exit();
        }
    }

    fn property(self: &Rc<Self>, name: &str, v: Value) {
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        self.syncing.set(true);
        match name {
            "time-pos" => {
                if let Some(at) = v.as_f64().filter(|_| !self.loading.get()) {
                    let before = self.position.replace(at);
                    self.skip(at);
                    if (before * 4.0).floor() != (at * 4.0).floor() {
                        self.show_time();
                    }
                    if !self.now.borrow().playing {
                        self.still.changed();
                    }
                }
            }
            "duration" => {
                let d = v.as_f64().unwrap_or(0.0);
                self.now.borrow_mut().duration = d;
                self.seek.set_range(0.0, d.max(0.001));
                self.marks.queue_draw();
                self.show_time();
                self.tell();
            }
            "seekable" => self.seek.set_sensitive(v != Value::Bool(false)),
            "pause" => {
                self.now.borrow_mut().playing = v == Value::Bool(false);
                self.tell();
                self.poke();
                self.still.changed();
            }
            "idle-active" if v == Value::Bool(true) => {
                self.now.replace(Now::default());
                self.cover_of.take();
                self.draw_curtain("", "");
                self.music.set_visible(false);
                self.position.set(0.0);
                self.busy.set_visible(false);
                self.tell();
                self.still.changed();
            }
            "media-title" => {
                let mut n = self.now.borrow_mut();
                // mpv's own guess is the file name with its ending
                let guess = text(&v);
                if !guess.is_empty() && !n.uri.is_empty() && gio::File::for_uri(&n.uri).basename().is_none_or(|b| b.to_string_lossy() != guess) {
                    n.title = guess;
                }
                drop(n);
                self.tell();
            }
            "metadata" => {
                let get = |k: &str| v.as_object().into_iter().flatten().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| text(v)).unwrap_or_default();
                {
                    let mut n = self.now.borrow_mut();
                    n.artist = get("artist");
                    n.album = get("album");
                }
                self.tell();
            }
            "track-list" => self.show_tracks(&v),
            "playlist" => self.show_playlist(&v),
            "chapter-list" => {
                self.chapters.remove_all();
                let mut names = Vec::new();
                for (i, c) in v.as_array().into_iter().flatten().enumerate() {
                    let t = text(&c["title"]);
                    let t = if t.is_empty() { format!("Chapter {}", i + 1) } else { t };
                    let label = format!("{}  {t}", clock(c["time"].as_f64().unwrap_or(0.0))).replace('_', "__");
                    let item = gio::MenuItem::new(Some(&label), None);
                    item.set_action_and_target_value(Some("player.chapter"), Some(&(i as i64).to_string().to_variant()));
                    self.chapters.append_item(&item);
                    names.push((c["time"].as_f64().unwrap_or(0.0), t));
                }
                self.chapters_button.set_visible(names.len() > 1);
                self.names.replace(names);
                self.marks.queue_draw();
                self.show_title();
            }
            "chapter" => {
                self.state("chapter", &v.as_i64().unwrap_or(-1).to_string().to_variant());
                self.show_title();
            }
            "volume" => {
                self.volume.set_value(v.as_f64().unwrap_or(100.0));
                self.show_volume();
            }
            "mute" => self.show_volume(),
            "speed" => self.state("speed", &format!("{}", v.as_f64().unwrap_or(1.0)).to_variant()),
            "loop-file" => self.state("repeat", &on(&v).to_variant()),
            "loop-playlist" => self.state("repeat-list", &on(&v).to_variant()),
            "paused-for-cache" => self.busy.set_visible(v == Value::Bool(true)),
            "dwidth" => {
                if let (Some(w), Some(h)) = (v.as_i64(), self.mpv.get("dheight").as_i64()) {
                    if let Some(f) = self.sized.borrow().as_ref().filter(|_| self.now.borrow().video) {
                        f(w as i32, h as i32);
                    }
                }
            }
            _ => {}
        }
        self.syncing.set(false);
    }

    fn state(&self, name: &str, v: &glib::Variant) {
        if let Some(a) = self.actions.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            a.set_state(v);
        }
    }

    // ---- showing ----------------------------------------------------------

    fn tell(&self) {
        let n = self.now.borrow().clone();
        self.show_title();
        let (icon, tip) = if n.playing { ("media-playback-pause-symbolic", "Pause (Space)") } else { ("media-playback-start-symbolic", "Play (Space)") };
        self.play.set_icon_name(icon);
        self.play.set_tooltip_text(Some(tip));
        self.previous.set_sensitive(!n.first);
        self.next.set_sensitive(!n.last);
        self.music_title.set_label(&n.title);
        self.music_artist.set_label(&[by(&n), n.album.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
        let listeners = self.changed.borrow().clone();
        for f in listeners {
            f(&n);
        }
    }

    /// The title, whose it is, and the chapter.
    fn show_title(&self) {
        let at = self.actions.action_state("chapter").and_then(|s| s.str()?.parse::<usize>().ok());
        let chapter = at.and_then(|i| self.names.borrow().get(i).map(|c| c.1.clone())).filter(|_| self.names.borrow().len() > 1).unwrap_or_default();
        self.chapter.set_label(if chapter.is_empty() { "Chapters" } else { &chapter });
        let n = self.now.borrow();
        self.title.set_title(&n.title);
        self.title.set_subtitle(&[by(&n), chapter.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
    }

    fn show_time(&self) {
        let (at, d) = (self.position.get(), self.now.borrow().duration);
        let was = self.syncing.replace(true);
        self.seek.set_value(at);
        self.syncing.set(was);
        self.elapsed.set_label(&clock(at));
        self.left.set_label(&if d > 0.0 { format!("-{}", clock(d - at)) } else { String::new() });
    }

    fn show_volume(&self) {
        let v = self.volume.value();
        let icon = match v {
            _ if self.mpv.get("mute") == Value::Bool(true) || v < 1.0 => "audio-volume-muted-symbolic",
            v if v < 34.0 => "audio-volume-low-symbolic",
            v if v < 67.0 => "audio-volume-medium-symbolic",
            _ => "audio-volume-high-symbolic",
        };
        self.volume_button.set_icon_name(icon);
    }

    fn show_tracks(self: &Rc<Self>, v: &Value) {
        self.tracks.remove_all();
        let all = v.as_array().cloned().unwrap_or_default();
        for (kind, heading, action) in [("sub", "Subtitles", "subtitles"), ("audio", "Audio", "audio")] {
            let section = gio::Menu::new();
            let of: Vec<&Value> = all.iter().filter(|t| t["type"] == kind).collect();
            let mut chosen = "no".to_string();
            if kind == "sub" && !of.is_empty() {
                section.append(Some("Off"), Some("player.subtitles::no"));
            }
            for t in &of {
                let id = t["id"].as_i64().unwrap_or(0).to_string();
                let parts: Vec<&str> = [&t["title"], &t["lang"]].into_iter().filter_map(|p| p.as_str()).filter(|p| !p.is_empty()).collect();
                let label = if parts.is_empty() { format!("{heading} {id}") } else { parts.join(" · ") };
                section.append(Some(&label.replace('_', "__")), Some(&format!("player.{action}::{id}")));
                if t["selected"] == true {
                    chosen = id;
                }
            }
            if kind == "sub" {
                section.append(Some("_Add a Subtitle File…"), Some("win.add-subtitles"));
            }
            self.tracks.append_section(Some(heading), &section);
            self.state(action, &chosen.to_variant());
        }
        // the cover of a song is a picture, not a video
        let video = all.iter().any(|t| t["type"] == "video" && t["selected"] == true && t["albumart"] != true);
        self.now.borrow_mut().video = video;
        let music = !video && !all.is_empty() && self.playing_something();
        self.music.set_visible(music);
        if !all.is_empty() && self.playing_something() {
            self.show_cover();
        }
        self.tell();
        self.poke();
    }

    /// The cover of what is heard, here and in the shell; the shell also shows
    /// one of a video.
    fn show_cover(self: &Rc<Self>) {
        let (address, picture) = (self.now.borrow().uri.clone(), self.now.borrow().picture.clone());
        if self.cover_of.replace(address.clone()) == address {
            return;
        }
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let a = address.clone();
            let found = gio::spawn_blocking(move || match gio::File::for_uri(&a).path() {
                Some(p) => library::picture(&p, false),
                // the history may know a file
                None => gio::File::for_uri(&picture).path().or_else(|| library::download(&picture)),
            }.and_then(|f| Some((gdk::Texture::from_filename(&f).ok()?, f)))).await.ok().flatten();
            let Some(p) = me.upgrade().filter(|p| *p.cover_of.borrow() == address) else { return };
            let t = found.as_ref().map(|f| &f.0);
            p.cover.set_paintable(t);
            p.backdrop.set_paintable(t);
            p.note.set_visible(t.is_none());
            if let Some((_, f)) = found.filter(|_| p.now.borrow().uri == address) {
                p.now.borrow_mut().art = gio::File::for_path(f).uri().into();
                p.tell();
            }
        });
    }

    fn show_playlist(self: &Rc<Self>, v: &Value) {
        let all = v.as_array().cloned().unwrap_or_default();
        let current = all.iter().position(|e| e["current"] == true);
        {
            let mut n = self.now.borrow_mut();
            n.first = current.unwrap_or(0) == 0;
            n.last = current.is_none_or(|c| c + 1 == all.len());
        }
        // the same number of rows: only the words change
        while self.list.row_at_index(all.len() as i32).is_some_and(|r| {
            self.list.remove(&r);
            true
        }) {}
        for (i, e) in all.iter().enumerate() {
            let address = uri(e["filename"].as_str().unwrap_or(""));
            let title = self.known.borrow().get(&address).map(|k| k.0.clone()).filter(|t| !t.is_empty()).or_else(|| e["title"].as_str().map(Into::into)).unwrap_or_else(|| name(&address));
            let label = match self.list.row_at_index(i as i32).and_then(|r| r.child()).and_downcast::<gtk::Label>() {
                Some(l) => l,
                None => {
                    let l = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::End).margin_top(8).margin_bottom(8).build();
                    self.list.append(&l);
                    l
                }
            };
            label.set_label(&title);
            label.set_tooltip_text(Some(&title));
        }
        self.list.select_row(current.and_then(|c| self.list.row_at_index(c as i32)).as_ref());
        self.tell();
    }

    // ---- the user -----------------------------------------------------------

    fn make_actions(self: &Rc<Self>) {
        let add = |name: &str, state: Option<glib::Variant>, f: fn(&Player, &str)| {
            let a = match &state {
                Some(s) if s.is::<String>() => gio::SimpleAction::new_stateful(name, Some(glib::VariantTy::STRING), s),
                Some(s) => gio::SimpleAction::new_stateful(name, None, s),
                None => gio::SimpleAction::new(name, None),
            };
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, v| {
                if let Some(p) = me.upgrade() {
                    f(&p, v.and_then(|v| v.str()).unwrap_or(""));
                }
            });
            self.actions.add_action(&a);
        };
        let s = |s: &str| Some(s.to_variant());
        add("subtitles", s("no"), |p, v| p.mpv.set("sid", v));
        add("audio", s("no"), |p, v| p.mpv.set("aid", v));
        add("speed", s("1"), |p, v| p.mpv.set("speed", v));
        add("chapter", s("-1"), |p, v| {
            // chosen by name: it is played, whatever it is
            if let Some((at, _)) = v.parse::<usize>().ok().and_then(|i| p.names.borrow().get(i).cloned()) {
                p.show_part(|part| part.from <= at + 0.5 && at < part.to);
            }
            p.mpv.set("chapter", v);
        });
        add("repeat", Some(false.to_variant()), |p, _| p.mpv.command(&["cycle-values", "loop-file", "inf", "no"]));
        add("repeat-list", Some(false.to_variant()), |p, _| p.mpv.command(&["cycle-values", "loop-playlist", "inf", "no"]));
        add("shuffle", None, |p, _| p.mpv.command(&["playlist-shuffle"]));
        add("screenshot", None, |p, _| {
            let dir = p.mpv.get("screenshot-directory").as_str().unwrap_or("").to_string();
            let _ = std::fs::create_dir_all(dir);
            p.mpv.command(&["screenshot", "video"]);
            p.say("Saved in Pictures › Screenshots");
        });
    }

    fn wire(self: &Rc<Self>, over: &gtk::Overlay, rewind: &gtk::Button, forward: &gtk::Button) {
        let on = |b: &gtk::Button, f: fn(&Rc<Player>)| {
            let me = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = me.upgrade() {
                    f(&p);
                }
            });
        };
        on(&self.play, |p| p.toggle());
        on(&self.previous, |p| p.mpv.command(&["playlist-prev"]));
        on(&self.next, |p| p.mpv.command(&["playlist-next"]));
        on(rewind, |p| p.seek_by(-10));
        on(forward, |p| p.seek_by(10));
        let me = Rc::downgrade(self);
        self.seek.connect_change_value(move |_, _, v| {
            if let Some(p) = me.upgrade() {
                let v = v.clamp(0.0, p.now.borrow().duration.max(0.0));
                p.position.set(v);
                p.show_time();
                p.seek_to(v);
                p.show_bubble(v);
            }
            glib::Propagation::Stop
        });
        let me = Rc::downgrade(self);
        self.volume.connect_value_changed(move |s| {
            if let Some(p) = me.upgrade().filter(|p| !p.syncing.get()) {
                p.mpv.set("mute", "no");
                p.mpv.set("volume", &format!("{:.0}", s.value()));
            }
        });
        let me = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, r| {
            if let Some(p) = me.upgrade() {
                p.stop_looking();
                p.mpv.command(&["playlist-play-index", &r.index().to_string()]);
                p.mpv.set("pause", "no");
            }
        });

        let me = Rc::downgrade(self);
        self.marks.set_draw_func(move |a, c, _, h| {
            let Some(p) = me.upgrade() else { return };
            let d = p.now.borrow().duration;
            let (start, width) = Player::seek_line(&p.seek);
            let rtl = a.direction() == gtk::TextDirection::Rtl;
            for part in p.parts.borrow().iter().filter(|p| p.from < d) {
                let (a, b) = (part.from / d, (part.to / d).min(1.0));
                let (a, b) = if rtl { (1.0 - b, 1.0 - a) } else { (a, b) };
                let (r, g, bl) = part.kind.colour;
                c.set_source_rgba(r, g, bl, 0.9);
                c.rectangle(start + a * width, h as f64 / 2.0 - 2.0, ((b - a) * width).max(2.0), 4.0);
                let _ = c.fill();
            }
            for at in p.chapter_marks() {
                let f = if rtl { 1.0 - at / d } else { at / d };
                let (x, y) = (start + f * width, h as f64 / 2.0);
                // dark around light: to be seen on both parts of the bar
                c.set_source_rgba(0.0, 0.0, 0.0, 0.6);
                c.rectangle(x - 2.0, y - 5.0, 4.0, 10.0);
                let _ = c.fill();
                c.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                c.rectangle(x - 1.0, y - 4.0, 2.0, 8.0);
                let _ = c.fill();
            }
        });
        let hover = gtk::EventControllerMotion::new();
        for signal in ["enter", "motion"] {
            let me = Rc::downgrade(self);
            hover.connect_local(signal, false, move |v| {
                if let (Some(p), Ok(x)) = (me.upgrade(), v[1].get::<f64>()) {
                    p.show_bubble(p.time_at(x));
                }
                None
            });
        }
        let me = Rc::downgrade(self);
        hover.connect_leave(move |_| {
            if let Some(p) = me.upgrade() {
                p.bubble.set_visible(false);
            }
        });
        self.seek.add_controller(hover);

        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            // GTK also tells when only what is below the pointer moved
            if let Some(p) = me.upgrade().filter(|p| p.pointer.replace((x, y)) != (x, y)) {
                p.poke();
            }
        });
        over.add_controller(motion);
        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |g, n, _, _| {
            let Some(p) = me.upgrade() else { return };
            if g.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen) {
                return if p.controls.reveals_child() { p.hide() } else { p.poke() };
            }
            // the second click undoes the first one
            p.toggle();
            if n == 2 {
                p.fullscreen.emit_clicked();
            }
        });
        self.area.add_controller(click);
        for w in [self.area.upcast_ref::<gtk::Widget>(), self.still.canvas.upcast_ref()] {
            let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
            let me = Rc::downgrade(self);
            scroll.connect_scroll(move |_, _, dy| {
                if let Some(p) = me.upgrade() {
                    p.louder(if dy < 0.0 { 5 } else { -5 });
                }
                glib::Propagation::Stop
            });
            w.add_controller(scroll);
        }
    }

    /// Where the middle of the knob is at the start of the seek bar, and how
    /// far it goes.
    fn seek_line(seek: &gtk::Scale) -> (f64, f64) {
        let (r, (from, to)) = (seek.range_rect(), seek.slider_range());
        let knob = (to - from) as f64;
        (r.x() as f64 + knob / 2.0, (r.width() as f64 - knob).max(1.0))
    }

    /// The times in the seek bar where another chapter starts.
    pub fn chapter_marks(&self) -> Vec<f64> {
        let d = self.now.borrow().duration;
        self.names.borrow().iter().map(|c| c.0).filter(|at| *at > 0.0 && *at < d).collect()
    }

    /// The time below a place in the seek bar.
    fn time_at(&self, x: f64) -> f64 {
        let d = self.now.borrow().duration;
        let (start, width) = Player::seek_line(&self.seek);
        let mut f = ((x - start) / width).clamp(0.0, 1.0);
        if self.seek.direction() == gtk::TextDirection::Rtl {
            f = 1.0 - f;
        }
        f * d
    }

    /// That time, its chapter, and what is skipped there.
    pub fn seek_words(&self, x: f64) -> Option<String> {
        self.words_at(self.time_at(x))
    }

    fn words_at(&self, at: f64) -> Option<String> {
        let chapter = self.names.borrow().iter().rev().find(|c| c.0 <= at).map(|c| c.1.clone()).filter(|_| self.names.borrow().len() > 1);
        let part = self.parts.borrow().iter().find(|p| p.from <= at && at < p.to).map(|p| p.kind.name.to_string());
        (self.now.borrow().duration > 0.0).then(|| [Some(clock(at)), chapter, part].into_iter().flatten().collect::<Vec<_>>().join(" · "))
    }

    /// Shows them above the seek bar, for as long as the pointer moves there or
    /// the knob is held.
    fn show_bubble(self: &Rc<Self>, at: f64) {
        if let Some(t) = self.bubble_timer.take() {
            t.remove();
        }
        let d = self.now.borrow().duration;
        let (Some(words), Some(over)) = (self.words_at(at), self.bubble.parent()) else { return self.bubble.set_visible(false) };
        let (start, width) = Player::seek_line(&self.seek);
        let f = if self.seek.direction() == gtk::TextDirection::Rtl { 1.0 - at / d } else { at / d };
        let Some(knob) = self.seek.compute_point(&over, &gtk::graphene::Point::new((start + f * width) as f32, 0.0)) else { return };
        let Some(panel) = self.controls.child().and_then(|c| c.first_child()).and_then(|p| p.compute_bounds(&over)) else { return };
        self.bubble.set_label(&words);
        self.bubble.set_visible(true);
        let wide = self.bubble.measure(gtk::Orientation::Horizontal, -1).1 - self.bubble.margin_start();
        let left = (knob.x() as i32 - wide / 2).clamp(6, (over.width() - wide - 6).max(6));
        self.bubble.set_margin_start(if self.bubble.direction() == gtk::TextDirection::Rtl { (over.width() - left - wide).max(6) } else { left });
        self.bubble.set_margin_bottom((over.height() as f32 - panel.y()) as i32 + 6);
        // a finger that is lifted leaves nothing behind
        let me = Rc::downgrade(self);
        self.bubble_timer.replace(Some(glib::timeout_add_local_once(Duration::from_secs(3), move || {
            if let Some(p) = me.upgrade() {
                p.bubble_timer.replace(None);
                p.bubble.set_visible(false);
            }
        })));
    }

    /// Shows the controls, and hides them in a while.
    pub fn poke(self: &Rc<Self>) {
        self.controls.set_reveal_child(true);
        self.header.set_reveal_child(true);
        self.area.set_cursor(None);
        self.lift_subtitles(true);
        if let Some(t) = self.timer.take() {
            t.remove();
        }
        let me: Weak<Player> = Rc::downgrade(self);
        self.timer.replace(Some(glib::timeout_add_local_once(AWAY, move || {
            if let Some(p) = me.upgrade() {
                p.timer.replace(None);
                p.hide();
            }
        })));
    }

    /// Subtitles go above the controls.
    fn lift_subtitles(&self, up: bool) {
        let (h, bar) = (self.area.height(), self.controls.height());
        let at = if up && h > 0 { (100 - 100 * bar / h).clamp(50, 100) } else { 100 };
        if self.raised.replace(at) != at {
            self.mpv.set("sub-pos", &at.to_string());
        }
    }

    fn hide(self: &Rc<Self>) {
        let n = self.now.borrow();
        if !n.playing || !n.video {
            return;
        }
        // in use
        let over = |w: &gtk::Revealer| w.state_flags().contains(gtk::StateFlags::PRELIGHT);
        if self.menus.iter().any(|m| m.is_active()) || over(&self.controls) || over(&self.header) {
            drop(n);
            return self.poke();
        }
        self.controls.set_reveal_child(false);
        self.header.set_reveal_child(false);
        self.bubble.set_visible(false);
        self.lift_subtitles(false);
        self.area.set_cursor(gdk::Cursor::from_name("none", None).as_ref());
    }

    /// Keys, wherever the focus is on the page. False: not one of ours.
    pub fn key(self: &Rc<Self>, key: gdk::Key) -> bool {
        // menus, and the playlist for moving through it
        let in_list = self.list.focus_child().is_some();
        if self.menus.iter().any(|m| m.is_active()) || (in_list && matches!(key, gdk::Key::Up | gdk::Key::Down | gdk::Key::Page_Up | gdk::Key::Page_Down | gdk::Key::Return | gdk::Key::space)) {
            return false;
        }
        match key.to_lower() {
            gdk::Key::space | gdk::Key::k => self.toggle(),
            gdk::Key::Left | gdk::Key::j => self.seek_by(-10),
            gdk::Key::Right | gdk::Key::l => self.seek_by(10),
            gdk::Key::Up => self.louder(5),
            gdk::Key::Down => self.louder(-5),
            gdk::Key::Page_Up => self.mpv.command(&["playlist-prev"]),
            gdk::Key::Page_Down => self.mpv.command(&["playlist-next"]),
            gdk::Key::m => self.mpv.command(&["cycle", "mute"]),
            gdk::Key::c => self.mpv.command(&["cycle", "sub"]),
            gdk::Key::p => self.page.set_show_sidebar(!self.page.shows_sidebar()),
            gdk::Key::period => self.mpv.command(&["frame-step"]),
            gdk::Key::comma => self.mpv.command(&["frame-back-step"]),
            gdk::Key::bracketleft => self.mpv.command(&["multiply", "speed", "0.8"]),
            gdk::Key::bracketright => self.mpv.command(&["multiply", "speed", "1.25"]),
            _ => return false,
        }
        self.poke();
        true
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        for t in [self.timer.take(), self.bubble_timer.take()].into_iter().flatten() {
            t.remove();
        }
    }
}

/// Who made it.
pub fn by(n: &Now) -> &str {
    if n.artist.is_empty() { &n.channel } else { &n.artist }
}

fn on(v: &Value) -> bool {
    !(v.is_null() || *v == Value::Bool(false) || v == "no")
}

/// What to call it before anything is known: the file name, or the address.
fn name(address: &str) -> String {
    match gio::File::for_uri(address).path() {
        Some(p) => library::title(&p),
        None => address.split_once("://").map_or(address, |(_, a)| a).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert_eq!((clock(7.9), clock(187.0), clock(3723.0), clock(-1.0), clock(f64::NAN)), ("0:07".into(), "3:07".into(), "1:02:03".into(), "0:00".into(), "0:00".into()));
        assert_eq!(uri("/a b.mkv"), "file:///a%20b.mkv");
        assert_eq!(uri("https://x/y"), "https://x/y");
        assert_eq!(name("file:///v/My_Film.mkv"), "My Film");
        assert_eq!(name("https://x.org/y"), "x.org/y");
        assert!(on(&"inf".into()) && on(&Value::from(3)) && !on(&"no".into()) && !on(&Value::Bool(false)));
    }
}
