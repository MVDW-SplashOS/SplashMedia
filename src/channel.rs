//! The page of a YouTube channel: its videos, playlists, and searching in it.

use crate::gui::Window;
use crate::home::{parts, show_avatar, Card, Endless, EDGE};
use crate::youtube::{self, Tab, Who};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub struct Channel {
    pub page: adw::NavigationPage,
    pub who: RefCell<Who>,
    pub items: Rc<Endless>,
    pub tabs: Vec<gtk::ToggleButton>,
    pub search: gtk::SearchEntry,
    pub pages: gtk::Stack,
    pub about: gtk::Label,
    name: gtk::Label,
    avatar: adw::Avatar,
    status: adw::StatusPage,
    turn: Cell<u32>,
    window: Weak<Window>,
}

impl Channel {
    pub fn open(w: &Rc<Window>, who: &Who) -> Rc<Channel> {
        let label = |class: &str| gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes([class]).build();
        let (name, about) = (label("title-2"), label("dim-label"));
        let avatar = adw::Avatar::builder().size(72).show_initials(true).build();
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).valign(gtk::Align::Center).hexpand(true).build();
        words.append(&name);
        words.append(&about);
        let top = gtk::Box::builder().spacing(18).margin_top(12).margin_bottom(6).margin_start(EDGE).margin_end(EDGE).build();
        top.append(&avatar);
        top.append(&words);
        let (choose, tabs) = parts(&Tab::ALL.map(Tab::title));
        let items = Endless::new(&w.home.pictures, &w.home.hands);
        // all of them are from this channel: said once, above
        items.one_channel.set(true);
        let status = adw::StatusPage::new();
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_named(&gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("busy"));
        pages.add_named(&items.view, Some("grid"));
        pages.add_named(&status, Some("status"));
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.append(&top);
        all.append(&choose);
        all.append(&pages);
        let search = gtk::SearchEntry::builder().placeholder_text("Search This Channel").hexpand(true).build();
        let bar = adw::HeaderBar::builder().title_widget(&adw::Clamp::builder().maximum_size(400).child(&search).build()).build();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&bar);
        view.set_content(Some(&all));
        let page = adw::NavigationPage::builder().title(if who.name.is_empty() { "Channel" } else { &who.name }).child(&view).build();
        let c = Rc::new(Channel { page, who: RefCell::default(), items, tabs, search, pages, about, name, avatar, status, turn: Cell::new(0), window: Rc::downgrade(w) });
        c.introduce(who.clone());
        for (b, tab) in c.tabs.iter().zip(Tab::ALL) {
            let me = Rc::downgrade(&c);
            b.connect_clicked(move |_| {
                if let Some(c) = me.upgrade() {
                    c.search.set_text("");
                    c.show(tab);
                }
            });
        }
        let me = Rc::downgrade(&c);
        c.search.connect_activate(move |s| {
            if let Some(c) = me.upgrade() {
                c.show(if s.text().trim().is_empty() { Tab::Videos } else { Tab::Search });
            }
        });
        c.show(Tab::Videos);
        c
    }

    fn introduce(&self, who: Who) {
        self.name.set_label(&who.name);
        self.about.set_label(&who.about);
        self.avatar.set_text(Some(&who.name));
        if !who.name.is_empty() {
            self.page.set_title(&who.name);
        }
        if let Some(w) = self.window.upgrade().filter(|_| !who.picture.is_empty() && self.who.borrow().picture != who.picture) {
            show_avatar(&w.home.pictures, &who.picture, &self.avatar);
        }
        self.who.replace(who);
    }

    pub fn show(self: &Rc<Self>, tab: Tab) {
        for (b, t) in self.tabs.iter().zip(Tab::ALL) {
            b.set_active(t == tab);
        }
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        self.pages.set_visible_child_name("busy");
        let (id, words) = (self.who.borrow().id.clone(), self.search.text().trim().to_string());
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || youtube::channel(&id, tab, &words)).await.unwrap_or_else(|_| Err("It failed.".into()));
            let Some(c) = me.upgrade().filter(|c| c.turn.get() == turn) else { return };
            match r {
                Ok(found) => {
                    if !found.who.name.is_empty() {
                        c.introduce(found.who);
                    }
                    // the ones it does not have
                    for (b, t) in c.tabs.iter().zip(Tab::ALL) {
                        b.set_visible(found.tabs.is_empty() || found.tabs.contains(&t));
                    }
                    if found.page.items.is_empty() {
                        return c.say("Nothing Here", if tab == Tab::Search { "Try other words." } else { "This channel has none." });
                    }
                    c.items.show(found.page.items.iter().map(Card::found).collect(), found.page.more);
                    c.pages.set_visible_child_name("grid");
                }
                Err(e) => c.say("YouTube Did Not Answer", &e),
            }
        });
    }

    fn say(&self, title: &str, text: &str) {
        self.status.set_title(title);
        self.status.set_description(Some(&glib::markup_escape_text(text)));
        self.pages.set_visible_child_name("status");
    }
}
