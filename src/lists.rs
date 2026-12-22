//! The page of an album or a playlist, and putting things into playlists.

use crate::account::{self, Change};
use crate::gui::Window;
use crate::home::{show_picture, Card, Source, What};
use crate::library;
use crate::player::clock;
use crate::playlists::{Entry, Place, Playlist};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Longer playlists have numbers instead of pictures.
const PICTURES: usize = 200;

pub struct Collection {
    pub page: adw::NavigationPage,
    pub list: gtk::ListBox,
    pub entries: RefCell<Vec<Entry>>,
    pub place: RefCell<What>,
    pub pages: gtk::Stack,
    pub title: gtk::Label,
    pub about: gtk::Label,
    pub play: gtk::Button,
    pub shuffle: gtk::Button,
    cover: gtk::Picture,
    note: gtk::Image,
    status: adw::StatusPage,
    more: gtk::MenuButton,
    editable: Cell<bool>,
    /// for Home, once it plays
    card: RefCell<Card>,
    window: Weak<Window>,
}

/// Runs `job` on a thread and tells the window how it went.
fn away<T: Send + 'static>(w: &Rc<Window>, job: impl FnOnce() -> Result<T, String> + Send + 'static, done: impl FnOnce(&Rc<Window>, Result<T, String>) + 'static) {
    let me = Rc::downgrade(w);
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(job).await.unwrap_or_else(|_| Err("It failed.".into()));
        if let Some(w) = me.upgrade() {
            done(&w, r);
        }
    });
}

fn ids(entries: &[Entry]) -> Option<Vec<String>> {
    entries.iter().map(|e| e.youtube().map(String::from)).collect()
}

impl Collection {
    pub fn open(w: &Rc<Window>, card: &Card) -> Rc<Collection> {
        let label = |class: &str| gtk::Label::builder().xalign(0.0).wrap(true).css_classes([class]).build();
        let (title, about) = (label("title-1"), label("dim-label"));
        title.set_lines(2);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_label(&card.title);
        let cover = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let note = gtk::Image::builder().icon_name(card.icon()).pixel_size(64).css_classes(["dim-label"]).build();
        let art = gtk::Overlay::builder().child(&note).width_request(168).height_request(168).overflow(gtk::Overflow::Hidden).css_classes(["cover", "track-art"]).valign(gtk::Align::Center).build();
        art.add_overlay(&cover);
        let button = |text: &str, icon: &str| gtk::Button::builder().child(&adw::ButtonContent::builder().label(text).icon_name(icon).use_underline(true).build()).css_classes(["pill"]).build();
        let (play, shuffle) = (button("_Play", "media-playback-start-symbolic"), button("_Shuffle", "media-playlist-shuffle-symbolic"));
        play.add_css_class("suggested-action");
        let buttons = gtk::Box::builder().spacing(12).margin_top(12).build();
        buttons.append(&play);
        buttons.append(&shuffle);
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).valign(gtk::Align::Center).hexpand(true).build();
        for x in [title.upcast_ref::<gtk::Widget>(), about.upcast_ref(), buttons.upcast_ref()] {
            words.append(x);
        }
        let top = gtk::Box::builder().spacing(24).margin_bottom(24).build();
        top.append(&art);
        top.append(&words);
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).valign(gtk::Align::Start).build();
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(18).margin_bottom(24).margin_start(18).margin_end(18).build();
        all.append(&top);
        all.append(&list);

        let status = adw::StatusPage::new();
        let pages = gtk::Stack::new();
        pages.add_named(&gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("busy"));
        pages.add_named(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&adw::Clamp::builder().maximum_size(800).child(&all).build()).build(), Some("list"));
        pages.add_named(&status, Some("status"));

        let menu = gio::Menu::new();
        menu.append(Some("_Rename…"), Some("list.rename"));
        menu.append(Some("_Delete…"), Some("list.delete"));
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("Playlist Menu").menu_model(&menu).visible(false).build();
        let bar = adw::HeaderBar::builder().show_title(false).build();
        bar.pack_end(&more);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&bar);
        view.set_content(Some(&pages));
        let page = adw::NavigationPage::builder().title(if card.title.is_empty() { "Playlist" } else { &card.title }).child(&view).build();

        let c = Rc::new(Collection { page, list, entries: RefCell::default(), place: RefCell::new(card.what.clone()), pages, title, about, play, shuffle, cover, note, status, more, editable: Cell::new(false), card: RefCell::new(card.clone()), window: Rc::downgrade(w) });
        c.wire();
        c.load();
        c
    }

    fn wire(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.play.connect_clicked(move |_| {
            if let Some(c) = me.upgrade() {
                c.start(0, false);
            }
        });
        let me = Rc::downgrade(self);
        self.shuffle.connect_clicked(move |_| {
            if let Some(c) = me.upgrade() {
                c.start(0, true);
            }
        });
        let me = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, r| {
            if let Some(c) = me.upgrade() {
                c.start(r.index() as usize, false);
            }
        });
        let actions = gio::SimpleActionGroup::new();
        for (name, f) in [("rename", Collection::ask_name as fn(&Rc<Collection>)), ("delete", Collection::ask_delete)] {
            let a = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(c) = me.upgrade() {
                    f(&c);
                }
            });
            actions.add_action(&a);
        }
        self.page.insert_action_group("list", Some(&actions));
    }

    fn fail(&self, text: &str) {
        self.status.set_icon_name(Some("dialog-warning-symbolic"));
        self.status.set_title("This Playlist Cannot Be Shown");
        self.status.set_description(Some(&glib::markup_escape_text(text)));
        self.pages.set_visible_child_name("status");
    }

    /// Reads what is in it.
    pub fn load(self: &Rc<Self>) {
        let Some(w) = self.window.upgrade() else { return };
        let me = Rc::downgrade(self);
        let place = self.place.borrow().clone();
        match place {
            What::Album(dir) => self.fill(library::album(&dir).iter().map(|p| Entry::file(p)).collect(), false),
            What::List(Place::File(p)) => match w.home.store.read(&p) {
                Ok(l) => {
                    self.title.set_label(&l.title);
                    self.fill(l.entries, true);
                }
                Err(e) => self.fail(&e),
            },
            What::List(Place::YouTube(id)) => {
                away(&w, move || {
                    if !account::signed_in() {
                        return crate::youtube::playlist(&id);
                    }
                    // somebody else's, perhaps
                    account::playlist(&id).or_else(|e| crate::youtube::playlist(&id).map_err(|_| e))
                }, move |_, r| {
                    let Some(c) = me.upgrade() else { return };
                    match r {
                        Ok(l) => {
                            if !l.title.is_empty() {
                                c.title.set_label(&l.title);
                            }
                            c.fill(l.entries, l.editable);
                        }
                        Err(e) => c.fail(&e),
                    }
                });
            }
            _ => {}
        }
    }

    fn fill(self: &Rc<Self>, entries: Vec<Entry>, editable: bool) {
        self.editable.set(editable);
        self.more.set_visible(editable);
        self.entries.replace(entries);
        self.show();
        self.read_tags();
        let source = match self.entries.borrow().first() {
            Some(e) => e.path().map_or(Source::Web(e.art()), Source::File),
            None => return,
        };
        if let Some(w) = self.window.upgrade() {
            let note = self.note.clone();
            show_picture(&w.home.pictures, &source, false, &self.cover, move || note.set_visible(false));
        }
    }

    /// What the files say they are; the names are there until then.
    fn read_tags(self: &Rc<Self>) {
        let files: Vec<_> = self.entries.borrow().iter().filter(|e| e.length == 0.0).filter_map(|e| Some((e.uri.clone(), e.path()?))).collect();
        if files.is_empty() {
            return;
        }
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            for part in files.chunks(12) {
                let part = part.to_vec();
                let Ok(tags) = gio::spawn_blocking(move || part.into_iter().map(|(u, p)| (u, library::tags(&p))).collect::<Vec<_>>()).await else { return };
                let Some(c) = me.upgrade() else { return };
                for (uri, t) in tags {
                    for e in c.entries.borrow_mut().iter_mut().filter(|e| e.uri == uri) {
                        e.length = t.length;
                        if !t.title.is_empty() {
                            e.title = t.title.clone();
                        }
                        if !t.artist.is_empty() {
                            e.artist = t.artist.clone();
                        }
                    }
                }
                c.show_words();
            }
        });
    }

    fn show(self: &Rc<Self>) {
        self.list.remove_all();
        let n = self.entries.borrow().len();
        for i in 0..n {
            self.list.append(&self.row(i, n));
        }
        self.show_words();
        self.pages.set_visible_child_name("list");
        self.list.set_visible(n > 0);
        self.play.set_sensitive(n > 0);
        self.shuffle.set_sensitive(n > 1);
    }

    /// The words of the rows, without making the rows again.
    fn show_words(&self) {
        let all = self.entries.borrow();
        for (i, e) in all.iter().enumerate() {
            let Some(row) = self.list.row_at_index(i as i32).and_downcast::<adw::ActionRow>() else { continue };
            row.set_title(&e.title);
            row.set_subtitle(&e.artist);
            if let Some(l) = find(row.upcast_ref(), "length").and_downcast::<gtk::Label>() {
                l.set_label(&if e.length > 0.0 { clock(e.length) } else { String::new() });
            }
        }
        let time: f64 = all.iter().map(|e| e.length).sum();
        let count = match all.len() {
            0 => "Empty. Add something with “Add to Playlist…” in its menu.".to_string(),
            1 => "1 item".into(),
            n => format!("{n} items"),
        };
        let whole = all.iter().all(|e| e.length > 0.0) && !all.is_empty();
        self.about.set_label(&if whole { format!("{count} · {}", clock(time)) } else { count });
    }

    fn row(self: &Rc<Self>, i: usize, n: usize) -> adw::ActionRow {
        let row = adw::ActionRow::builder().use_markup(false).activatable(true).title_lines(1).subtitle_lines(1).build();
        let e = self.entries.borrow()[i].clone();
        if self.editable.get() && n <= PICTURES {
            let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
            let over = gtk::Overlay::builder().child(&gtk::Box::builder().width_request(64).height_request(36).build()).overflow(gtk::Overflow::Hidden).css_classes(["cover", "small"]).valign(gtk::Align::Center).build();
            over.add_overlay(&picture);
            row.add_prefix(&over);
            if let Some(w) = self.window.upgrade() {
                show_picture(&w.home.pictures, &e.path().map_or(Source::Web(e.art()), Source::File), false, &picture, || {});
            }
        } else {
            row.add_prefix(&gtk::Label::builder().label((i + 1).to_string()).width_chars(3).css_classes(["dim-label", "numeric"]).build());
        }
        let length = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
        length.set_widget_name("length");
        row.add_suffix(&length);

        let menu = gio::Menu::new();
        menu.append(Some("_Add to Playlist…"), Some("entry.add"));
        if self.editable.get() {
            let order = gio::Menu::new();
            order.append(Some("Move _Up"), Some("entry.up"));
            order.append(Some("Move _Down"), Some("entry.down"));
            menu.append_section(None, &order);
            let end = gio::Menu::new();
            end.append(Some("_Remove"), Some("entry.remove"));
            menu.append_section(None, &end);
        }
        let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("More").menu_model(&menu).css_classes(["flat"]).valign(gtk::Align::Center).build();
        row.add_suffix(&more);
        let actions = gio::SimpleActionGroup::new();
        let act = |name: &str, on: bool, f: fn(&Rc<Collection>, usize)| {
            let a = gio::SimpleAction::new(name, None);
            a.set_enabled(on);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                // after the menu closed: the row may go
                let me = me.clone();
                glib::idle_add_local_once(move || {
                    if let Some(c) = me.upgrade() {
                        f(&c, i);
                    }
                });
            });
            actions.add_action(&a);
        };
        act("add", true, |c, i| {
            let e = c.entries.borrow()[i].clone();
            if let Some(w) = c.window.upgrade() {
                add_to_playlist(&w, vec![e]);
            }
        });
        act("up", i > 0, |c, i| c.shift(i, i - 1));
        act("down", i + 1 < n, |c, i| c.shift(i, i + 1));
        act("remove", true, Collection::remove);
        row.insert_action_group("entry", Some(&actions));

        if self.editable.get() {
            let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).content(&gdk::ContentProvider::for_value(&(i as i32).to_value())).build();
            let r = row.downgrade();
            drag.connect_drag_begin(move |d, _| {
                if let Some(r) = r.upgrade() {
                    d.set_icon(Some(&gtk::WidgetPaintable::new(Some(&r))), 24, 24);
                }
            });
            row.add_controller(drag);
            let drop = gtk::DropTarget::new(glib::Type::I32, gdk::DragAction::MOVE);
            let me = Rc::downgrade(self);
            drop.connect_drop(move |_, v, _, _| {
                let (Some(c), Ok(from)) = (me.upgrade(), v.get::<i32>()) else { return false };
                let me = Rc::downgrade(&c);
                glib::idle_add_local_once(move || {
                    if let Some(c) = me.upgrade() {
                        c.shift(from as usize, i);
                    }
                });
                true
            });
            row.add_controller(drop);
        }
        row
    }

    fn start(&self, at: usize, shuffled: bool) {
        let Some(w) = self.window.upgrade() else { return };
        let mut all = self.entries.borrow().clone();
        if shuffled {
            for i in (1..all.len()).rev() {
                all.swap(i, glib::random_int_range(0, i as i32 + 1) as usize);
            }
        }
        if all.is_empty() {
            return;
        }
        if let Some(mut e) = self.card.borrow().remembered() {
            e.title = self.title.label().into();
            if e.picture.is_empty() {
                e.picture = all[0].art();
            }
            w.player.history.put(e);
        }
        w.player.open_tracks(&all, at);
        w.show_player();
    }

    /// Writes a change down: in the file, or on YouTube.
    fn keep(self: &Rc<Self>, change: Change) {
        self.show();
        let (Some(w), place) = (self.window.upgrade(), self.place.borrow().clone()) else { return };
        match place {
            What::List(Place::File(p)) => {
                if let Err(e) = w.home.store.write(&p, &self.title.label(), &self.entries.borrow()) {
                    w.say(&format!("The playlist was not saved: {e}"));
                }
                w.home.refresh_lists(false);
            }
            What::List(Place::YouTube(id)) => {
                let me = Rc::downgrade(self);
                away(&w, move || account::change(&id, &change), move |w, r| {
                    if let Err(e) = r {
                        w.say(&e);
                        // as it still is there
                        if let Some(c) = me.upgrade() {
                            c.load();
                        }
                    }
                });
            }
            _ => {}
        }
    }

    pub fn remove(self: &Rc<Self>, i: usize) {
        if i < self.entries.borrow().len() {
            let e = self.entries.borrow_mut().remove(i);
            self.keep(Change::Remove(e));
        }
    }

    pub fn shift(self: &Rc<Self>, from: usize, to: usize) {
        let n = self.entries.borrow().len();
        if from == to || from >= n || to >= n {
            return;
        }
        let change = {
            let mut all = self.entries.borrow_mut();
            let e = all.remove(from);
            let after = to.checked_sub(1).map(|i| all[i].clone());
            let first = all[0].clone();
            all.insert(to, e.clone());
            Change::Move(e, after, first)
        };
        self.keep(change);
    }

    pub fn rename(self: &Rc<Self>, title: &str) {
        let (Some(w), place) = (self.window.upgrade(), self.place.borrow().clone()) else { return };
        match place {
            What::List(Place::File(p)) => match w.home.store.rename(&p, title) {
                Ok(to) => {
                    let _ = w.player.history.forget(&gio::File::for_path(&p).uri());
                    let to = What::List(Place::File(to));
                    self.card.borrow_mut().what = to.clone();
                    self.place.replace(to);
                    w.home.refresh_lists(false);
                }
                Err(e) => return w.say(&e),
            },
            What::List(Place::YouTube(id)) => {
                let t = title.to_string();
                away(&w, move || account::change(&id, &Change::Rename(t)), |w, r| match r {
                    Ok(()) => w.home.refresh_lists(true),
                    Err(e) => w.say(&e),
                });
            }
            _ => return,
        }
        self.title.set_label(title);
        self.page.set_title(title);
    }

    fn ask_name(self: &Rc<Self>) {
        let entry = adw::EntryRow::builder().title("Name").text(self.title.label()).activates_default(true).build();
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        list.append(&entry);
        let dialog = adw::AlertDialog::builder().heading("Rename Playlist").extra_child(&list).default_response("rename").close_response("cancel").build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("rename", "_Rename")]);
        dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
        let me = Rc::downgrade(self);
        dialog.connect_response(Some("rename"), move |_, _| {
            let t = entry.text().trim().to_string();
            if let Some(c) = me.upgrade().filter(|c| !t.is_empty() && c.title.label() != t) {
                c.rename(&t);
            }
        });
        dialog.present(Some(&self.page));
    }

    fn ask_delete(self: &Rc<Self>) {
        let online = matches!(*self.place.borrow(), What::List(Place::YouTube(_)));
        let body = if online { "It is deleted from your YouTube account, for good. The videos stay on YouTube." } else { "It goes to the Trash. The videos and music in it stay where they are." };
        let dialog = adw::AlertDialog::builder().heading(format!("Delete “{}”?", self.title.label())).body(body).close_response("cancel").build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("delete", "_Delete")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let me = Rc::downgrade(self);
        dialog.connect_response(Some("delete"), move |_, _| {
            if let Some(c) = me.upgrade() {
                c.delete();
            }
        });
        dialog.present(Some(&self.page));
    }

    pub fn delete(self: &Rc<Self>) {
        let (Some(w), place) = (self.window.upgrade(), self.place.borrow().clone()) else { return };
        let seen = self.card.borrow().remembered();
        let gone = move |w: &Rc<Window>, online| {
            if let Some(e) = seen {
                w.player.history.forget(&e.uri);
            }
            w.nav.pop_to_tag("home");
            w.home.refresh_lists(online);
            w.home.show_start();
        };
        match place {
            What::List(Place::File(p)) => match w.home.store.delete(&p) {
                Ok(()) => gone(&w, false),
                Err(e) => w.say(&e),
            },
            What::List(Place::YouTube(id)) => away(&w, move || account::delete(&id), |w, r| match r {
                Ok(()) => gone(w, true),
                Err(e) => w.say(&e),
            }),
            _ => {}
        }
    }
}

/// The widget with this name in another one.
fn find(w: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if w.widget_name() == name {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = find(&x, name) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

/// Puts entries into a playlist.
pub fn put(w: &Rc<Window>, p: &Playlist, entries: &[Entry]) {
    let title = p.title.clone();
    match &p.place {
        Place::File(path) => {
            let r = w.home.store.add(path, entries);
            w.say(&match r {
                Ok(0) => format!("It is already in “{title}”"),
                Ok(_) => format!("Added to “{title}”"),
                Err(e) => format!("The playlist was not saved: {e}"),
            });
            w.home.refresh_lists(false);
        }
        Place::YouTube(id) => {
            let (Some(videos), id) = (ids(entries), id.clone()) else { return };
            away(w, move || account::change(&id, &Change::Add(videos)), move |w, r| match r {
                Ok(()) => {
                    w.say(&format!("Added to “{title}” on YouTube"));
                    w.home.refresh_lists(true);
                }
                Err(e) => w.say(&e),
            });
        }
    }
}

/// Makes a playlist with these in it.
pub fn create(w: &Rc<Window>, title: &str, online: bool, entries: &[Entry]) {
    let t = title.to_string();
    if !online {
        match w.home.store.create(title, entries) {
            Ok(_) => w.say(&format!("Made “{t}”")),
            Err(e) => w.say(&format!("The playlist was not saved: {e}")),
        }
        return w.home.refresh_lists(false);
    }
    let Some(videos) = ids(entries) else { return };
    let name = t.clone();
    away(w, move || account::create(&name, &videos), move |w, r| match r {
        Ok(_) => {
            w.say(&format!("Made “{t}” on YouTube. Only you can see it."));
            w.home.refresh_lists(true);
        }
        Err(e) => w.say(&e),
    });
}

/// Asks which playlist. Without entries: only makes a new one.
pub fn add_to_playlist(w: &Rc<Window>, entries: Vec<Entry>) -> adw::Dialog {
    let making = entries.is_empty();
    let videos = ids(&entries).filter(|_| w.home.signed_in.get());
    let page = adw::PreferencesPage::new();
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.set_content(Some(&page));
    let dialog = adw::Dialog::builder().title(if making { "New Playlist" } else { "Add to Playlist" }).content_width(420).child(&bar).build();
    let entries = Rc::new(entries);

    let new = adw::PreferencesGroup::builder().title(if making { "" } else { "New Playlist" }).build();
    let name = adw::EntryRow::builder().title("Name").build();
    let keep = adw::ComboRow::builder().title("Keep It").model(&gtk::StringList::new(&["On This Computer", "On YouTube"])).visible(videos.is_some()).build();
    if making && w.home.stack.visible_child_name().as_deref() == Some("online") {
        keep.set_selected(1);
    }
    let make = gtk::Button::builder().label(if making { "_Create" } else { "_Create and Add" }).use_underline(true).css_classes(["pill", "suggested-action"]).halign(gtk::Align::Center).margin_top(18).sensitive(false).build();
    new.add(&name);
    new.add(&keep);
    let (m, n) = (make.downgrade(), name.downgrade());
    name.connect_changed(move |e| {
        if let Some(m) = m.upgrade() {
            m.set_sensitive(!e.text().trim().is_empty());
        }
    });
    let m = make.downgrade();
    name.connect_entry_activated(move |_| {
        if let Some(m) = m.upgrade().filter(|m| m.is_sensitive()) {
            m.emit_clicked();
        }
    });
    let (me, d, e) = (Rc::downgrade(w), dialog.downgrade(), entries.clone());
    make.connect_clicked(move |_| {
        let (Some(w), Some(n), Some(d)) = (me.upgrade(), n.upgrade(), d.upgrade()) else { return };
        create(&w, n.text().trim(), keep.is_visible() && keep.selected() == 1, &e);
        d.close();
    });
    new.add(&make);

    if !making {
        // a click on a playlist is all there is to do
        let fill = {
            let (me, d, e) = (Rc::downgrade(w), dialog.downgrade(), entries.clone());
            move |g: &adw::PreferencesGroup, lists: Vec<Playlist>| {
                for p in lists {
                    let row = adw::ActionRow::builder().title(&p.title).use_markup(false).activatable(true).build();
                    if p.count > 0 {
                        row.set_subtitle(&if p.count == 1 { "1 item".to_string() } else { format!("{} items", p.count) });
                    }
                    row.add_suffix(&gtk::Image::from_icon_name("list-add-symbolic"));
                    let (me, d, e) = (me.clone(), d.clone(), e.clone());
                    row.connect_activated(move |_| {
                        if let (Some(w), Some(d)) = (me.upgrade(), d.upgrade()) {
                            put(&w, &p, &e);
                            d.close();
                        }
                    });
                    g.add(&row);
                }
            }
        };
        let lists = w.home.store.all();
        if !lists.is_empty() {
            let here = adw::PreferencesGroup::builder().title("On This Computer").build();
            fill(&here, lists);
            page.add(&here);
        }
        if let Some(v) = videos {
            let there = adw::PreferencesGroup::builder().title("On YouTube").description("Asking YouTube…").build();
            page.add(&there);
            away(w, move || account::targets(&v), move |_, r| match r {
                Ok(l) => {
                    there.set_description(l.is_empty().then_some("You have none yet."));
                    fill(&there, l);
                }
                Err(e) => there.set_description(Some(&glib::markup_escape_text(&e))),
            });
        }
    }
    page.add(&new);
    dialog.present(Some(&w.window));
    if making {
        name.grab_focus();
    }
    dialog
}
