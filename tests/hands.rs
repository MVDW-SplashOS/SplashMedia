//! What hands do in the window: keys, pointer, menus, dialogs, full screen.

mod common;
use common::*;

const NONE: gdk::ModifierType = gdk::ModifierType::empty();
const CTRL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;

fn main() {
    // files are chosen in GTK's own dialog, not in the desktop's
    std::env::set_var("GDK_DEBUG", "no-portals");
    let s = stage();
    let kwin = s.manager();
    let w = s.window();
    let (p, m, v) = (w.player.clone(), w.home.clone(), w.viewer.clone());
    let page = || w.pages.visible_child_name().unwrap().to_string();
    let act = |name: &str| gtk::prelude::WidgetExt::activate_action(&w.window, name, None).unwrap();
    let dialog = || w.window.visible_dialog();
    let says_it = |t: &str| says(w.window.upcast_ref(), t);
    let gone = || until("the dialog goes", || dialog().is_none());
    until("the files are found", || m.videos.n_items() == 2 && m.images.n_items() == 5 && m.music.n_items() == 1);
    let film = gio::File::for_path(&s.film);

    // -- the media centre: a press on a card, and its menu
    m.go(Spot::Videos);
    settle(500);
    let view = every::<gtk::GridView>(&m.stack.visible_child().unwrap()).remove(0);
    let first = m.cards(&m.videos, 1).remove(0);
    view.emit_by_name::<()>("activate", &[&0u32]);
    until("the card opens", || page() == "player" && p.now.borrow().uri == first.uris[0]);
    until("it plays", || p.position.get() > 0.3);
    w.show_home();
    let menu_of = |name: &str| {
        // the right button on the first card in sight; then this in the menu
        let over = every::<gtk::Widget>(&m.stack.visible_child().unwrap()).into_iter().find(|x| x.is_mapped() && touch::<gtk::GestureClick>(x, "pressed", &[&1i32, &5f64, &5f64]) > 0 && every::<gtk::PopoverMenu>(x).len() == 1).expect("a menu");
        settle(300);
        shot(&w.window, "menu");
        over.activate_action(&format!("card.{name}"), None).unwrap();
        every::<gtk::PopoverMenu>(&over)[0].popdown();
        settle(300);
    };
    menu_of("add");
    until("where to", || dialog().is_some_and(|d| says(d.upcast_ref(), "Name")));
    dialog().unwrap().force_close();
    gone();
    menu_of("open");
    until("opened from its menu", || page() == "player");
    w.show_home();
    m.go(Spot::Home);
    until("seen", || says(m.start.upcast_ref(), "Recently Viewed") || says(m.start.upcast_ref(), "Continue Watching"));
    settle(300);
    let before = p.history.unfinished().len() + p.history.seen().len();
    menu_of("forget");
    until("forgotten", || p.history.unfinished().len() + p.history.seen().len() == before - 1);
    // the rows on Home are buttons
    let b = every::<gtk::Button>(&m.start).into_iter().find(|b| b.is_mapped() && b.has_css_class("card-button")).unwrap();
    b.emit_clicked();
    until("a card on Home", || page() != "home");
    w.show_home();
    // a long press is a right click
    let n: usize = every::<gtk::Widget>(&m.start).iter().filter(|x| x.is_mapped()).map(|x| touch::<gtk::GestureLongPress>(x, "pressed", &[&5f64, &5f64])).sum();
    println!("hands: {n} long presses");
    settle(300);
    every::<gtk::PopoverMenu>(&m.start).iter().for_each(|p| p.popdown());
    settle(300);

    // a row stays where it was moved to
    let row = || every::<gtk::Box>(&m.start).into_iter().find(|b| b.widget_name() == "New Videos").and_then(|b| every::<gtk::ScrolledWindow>(&b).pop()).unwrap().hadjustment();
    let size = (w.window.width(), w.window.height());
    w.window.set_default_size(360, 600);
    until("more than fits", || row().upper() > row().page_size() + 60.0);
    let old = row();
    old.set_value(50.0);
    // something new on the page: it is made again
    p.history.put(history::Entry { uri: gio::File::for_path(s.shots.join("Trip/a 2.png")).uri().into(), title: "a 2".into(), kind: Kind::Picture, ..Default::default() });
    m.show_start();
    assert!(row() != old);
    until("still there", || row().value() == 50.0);
    w.window.set_default_size(size.0, size.1);
    settle(300);

    // -- the sidebar: a press on the page that is there already
    w.open_card(&m.cards(&m.music, 1)[0]);
    let open = || w.collection.borrow().clone().unwrap();
    until("the album", || open().entries.borrow().len() == 2);
    m.sidebar.emit_by_name::<()>("row-activated", &[&m.sidebar.row_at_index(0).unwrap()]);
    until("back to it", || w.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("home"));
    act("win.find");
    until("the search", || m.spot.get() == Spot::Search);

    // media keys, twice: the second time there is no place
    let bus = s.app.dbus_connection().or_else(|| gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()).unwrap();
    for _ in 0..2 {
        mpris::start(&bus, &p, || {}, || {});
    }

    // -- an album: play, shuffle, a song's menu
    w.open_card(&m.cards(&m.music, 1)[0]);
    until("the album", || open().entries.borrow().len() == 2);
    open().play.emit_clicked();
    until("the first song", || page() == "player" && p.now.borrow().title == "Song");
    w.show_home();
    open().shuffle.emit_clicked();
    until("both, in some order", || p.tracks_now().0.len() == 2 && page() == "player");
    // the queue
    act("win.save-queue");
    until("a name for it", || dialog().is_some());
    let d = dialog().unwrap();
    let name = every::<adw::EntryRow>(&d).remove(0);
    name.emit_by_name::<()>("entry-activated", &[]);
    assert!(dialog().is_some(), "it has no name yet");
    name.set_text("Both");
    name.emit_by_name::<()>("entry-activated", &[]);
    until("the playlist", || titles(&m.lists) == ["Both"]);
    gone();
    act("win.add-playing");
    until("where to", || dialog().is_some_and(|d| says(d.upcast_ref(), "Both")));
    let row = every::<adw::ActionRow>(&dialog().unwrap()).into_iter().find(|r| r.title() == "Both").unwrap();
    row.emit_by_name::<()>("activated", &[]);
    until("it was there", || says_it("It is already in “Both”"));
    gone();
    w.show_home();
    act("win.new-playlist");
    until("a new one", || dialog().is_some());
    dialog().unwrap().force_close();
    gone();

    // -- a playlist: rows, its name, away with it
    w.nav.pop_to_tag("home");
    m.go(Spot::Lists);
    w.open_card(&m.cards(&m.lists, 1)[0]);
    until("two in it", || open().entries.borrow().len() == 2);
    let order = || open().entries.borrow().iter().map(|e| e.uri.clone()).collect::<Vec<_>>();
    let was = order();
    let row = open().list.row_at_index(0).unwrap();
    assert!(touch::<gtk::DropTarget>(&row, "drop", &[&glib::BoxedValue(1i32.to_value()), &1f64, &1f64]) > 0);
    until("dragged", || order() == [was[1].clone(), was[0].clone()]);
    act_on(&open().list.row_at_index(0).unwrap(), "down");
    until("down again", || order() == was);
    act_on(&open().list.row_at_index(1).unwrap(), "up");
    until("and up", || order() != was);
    act_on(&open().list.row_at_index(0).unwrap(), "add");
    until("a song to a playlist", || dialog().is_some());
    dialog().unwrap().force_close();
    gone();
    act_on(&open().list.row_at_index(1).unwrap(), "remove");
    until("one less", || order().len() == 1);
    // nothing to do
    open().shift(0, 0);
    open().remove(9);
    open().page.activate_action("list.rename", None).unwrap();
    until("its name", || dialog().is_some());
    every::<adw::EntryRow>(&dialog().unwrap())[0].set_text("One");
    assert!(click(dialog().unwrap().upcast_ref(), "Rename"));
    until("another name", || titles(&m.lists) == ["One"]);
    gone();
    open().page.activate_action("list.delete", None).unwrap();
    until("sure?", || dialog().is_some_and(|d| says(d.upcast_ref(), "Delete “One”?")));
    assert!(click(dialog().unwrap().upcast_ref(), "Delete"));
    until("it is gone", || m.lists.n_items() == 0);
    gone();

    // -- the player
    p.open(&[film.uri().to_string()]);
    w.show_player();
    until("the film", || p.position.get() > 0.5 && p.now.borrow().duration > 80.0);
    let key = |k| assert!(press(&p.page, k, NONE), "{k:?}");
    assert!(!press(&p.page, gdk::Key::o, CTRL) && !press(&p.page, gdk::Key::x, NONE));
    let mute = || p.mpv.get("mute") == true;
    key(gdk::Key::m);
    until("no sound", mute);
    p.volume.set_value(40.0);
    until("sound", || !mute() && p.mpv.number("volume") == 40.0);
    key(gdk::Key::Up);
    until("louder", || p.mpv.number("volume") == 45.0);
    touch::<gtk::EventControllerScroll>(&p.area, "scroll", &[&0f64, &1f64]);
    until("softer by wheel", || p.mpv.number("volume") == 40.0);
    key(gdk::Key::bracketright);
    until("faster", || p.mpv.number("speed") > 1.2);
    key(gdk::Key::bracketleft);
    until("as before", || (p.mpv.number("speed") - 1.0).abs() < 0.01);
    key(gdk::Key::c);
    until("subtitles", || p.mpv.get("sid") == 1);
    key(gdk::Key::p);
    assert!(p.page.shows_sidebar());
    p.list.row_at_index(0).unwrap().grab_focus();
    assert!(p.list.focus_child().is_none() || !press(&p.page, gdk::Key::Down, NONE), "the arrows are the list's");
    key(gdk::Key::p);
    p.seek.emit_by_name::<bool>("change-value", &[&gtk::ScrollType::Jump, &40f64]);
    until("sought", || p.position.get() >= 40.0);
    key(gdk::Key::Left);
    until("back a bit", || p.position.get() < 36.0);
    key(gdk::Key::period);
    until("a frame at a time", || !p.now.borrow().playing);
    key(gdk::Key::comma);
    let at = p.position.get();
    let buttons = every::<gtk::Button>(&p.controls);
    let button = |icon: &str| buttons.iter().find(|b| b.icon_name().is_some_and(|i| i.contains(icon))).unwrap_or_else(|| panic!("{icon} in {:?}", buttons.iter().map(|b| b.icon_name()).collect::<Vec<_>>())).clone();
    button("seek-forward").emit_clicked();
    until("on", || p.position.get() > at + 5.0);
    button("seek-backward").emit_clicked();
    until("back", || p.position.get() < at + 5.0);
    p.play.emit_clicked();
    until("it plays", || p.now.borrow().playing);
    touch::<gtk::EventControllerMotion>(&every::<gtk::Overlay>(&p.page)[0], "motion", &[&7f64, &7f64]);
    p.actions.activate_action("screenshot", None);
    let pictures = s.home.join("Pictures/Screenshots");
    until("a still", || std::fs::read_dir(&pictures).is_ok_and(|d| d.count() == 1));
    for (name, property) in [("repeat", "loop-file"), ("repeat-list", "loop-playlist")] {
        p.actions.activate_action(name, None);
        until(property, || p.mpv.get(property) == "inf" || p.mpv.get(property) == true);
        p.actions.activate_action(name, None);
        until("not again", || p.mpv.get(property) == "no" || p.mpv.get(property) == false);
    }
    // from right to left
    let words = p.seek_words(0.0).unwrap();
    p.seek.set_direction(gtk::TextDirection::Rtl);
    p.marks.set_direction(gtk::TextDirection::Rtl);
    assert_ne!(p.seek_words(0.0).unwrap(), words);
    settle(200);
    p.seek.set_direction(gtk::TextDirection::Ltr);
    p.marks.set_direction(gtk::TextDirection::Ltr);
    touch::<gtk::EventControllerMotion>(&p.seek, "enter", &[&50f64, &5f64]);
    assert!(p.bubble.is_visible() && Some(p.bubble.label().to_string()) == p.seek_words(50.0));
    touch::<gtk::EventControllerMotion>(&p.seek, "leave", &[]);
    // a click: pause; two: full screen
    touch::<gtk::GestureClick>(&p.area, "released", &[&1i32, &5f64, &5f64]);
    until("a click pauses", || !p.now.borrow().playing);
    let full = || w.window.is_fullscreen();
    if kwin.is_some() {
        touch::<gtk::GestureClick>(&p.area, "released", &[&2i32, &5f64, &5f64]);
        until("full screen", full);
        assert!(!p.back.is_visible());
        until("it plays again", || p.now.borrow().playing);
        settle(200);
        shot(&w.window, "fullscreen");
        key(gdk::Key::Escape);
        until("a window", || !full());
        key(gdk::Key::f);
        until("full screen by key", full);
        act("win.fullscreen");
        until("a window again", || !full());
    }
    // rows of the playlist
    p.open_files(&[gio::File::for_path(&s.music)]);
    until("two songs", || p.list.row_at_index(1).is_some() && p.now.borrow().title == "Song");
    p.list.emit_by_name::<()>("row-activated", &[&p.list.row_at_index(1).unwrap()]);
    until("the second", || p.now.borrow().title == "Other");
    key(gdk::Key::Page_Up);
    until("the first", || p.now.borrow().title == "Song");
    p.next.emit_clicked();
    until("the next", || p.now.borrow().title == "Other");
    p.previous.emit_clicked();
    until("the one before", || p.now.borrow().title == "Song");
    // the small bar below the media centre
    w.show_home();
    let mini = every::<gtk::Button>(&w.mini);
    let skip = |to: &str| mini.iter().find(|b| b.icon_name().is_some_and(|i| i.contains(to))).unwrap();
    assert!(!skip("skip-backward").is_sensitive() && skip("skip-forward").is_sensitive());
    skip("skip-forward").emit_clicked();
    until("the next from below", || p.now.borrow().title == "Other" && w.mini_title.label() == "Other");
    until("no other after it", || skip("skip-backward").is_sensitive() && !skip("skip-forward").is_sensitive());
    skip("skip-backward").emit_clicked();
    until("the one before from below", || p.now.borrow().title == "Song");
    assert_eq!(w.pages.visible_child_name().as_deref(), Some("home"));
    p.actions.activate_action("shuffle", None);
    let playing = p.now.borrow().playing;
    mini.iter().find(|b| b.icon_name().is_some_and(|i| i.contains("playback"))).unwrap().emit_clicked();
    until("paused from below", || p.now.borrow().playing != playing);
    mini.iter().find(|b| b.icon_name().is_some_and(|i| i.contains("close"))).unwrap().emit_clicked();
    until("nothing plays", || !p.playing_something());
    // an address among the files
    p.open_files(&[gio::File::for_uri("http://127.0.0.1:1/x.mkv")]);
    until("nobody there", || !p.playing_something());
    // a video of a page, from a playlist: with its own title until the page is read
    p.open_tracks(&[Entry { uri: "https://www.youtube.com/watch?v=1".into(), title: "Its Title".into(), picture: gio::File::for_path(s.music.join("Band/Record/cover.jpg")).uri().into(), ..Default::default() }], 0);
    until("its title", || p.now.borrow().title == "Its Title");
    until("its picture", || p.curtain.paintable().is_some());
    until("the video", || p.position.get() > 0.2);
    p.stop();
    until("it stops", || !p.playing_something());
    // nothing to play
    let empty = s.home.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    p.open_files(&[gio::File::for_path(&empty)]);
    until("it says so", || says(p.toasts.upcast_ref(), "There is nothing to play there."));
    w.show_player();
    act("win.player");
    w.show_home();

    // -- an address
    act("win.address");
    until("which", || dialog().is_some());
    let entry = every::<adw::EntryRow>(&dialog().unwrap()).remove(0);
    entry.set_text("not one");
    let answer = every::<gtk::Button>(&dialog().unwrap()).into_iter().find(|b| b.label().as_deref() == Some("_Open")).unwrap();
    assert!(!answer.is_sensitive());
    entry.set_text("youtube.com/watch?v=1");
    assert!(answer.is_sensitive());
    until("the dialog is there", || answer.is_mapped());
    settle(300);
    every::<gtk::Text>(&entry)[0].emit_activate();
    until("Enter opens it", || page() == "player" && p.now.borrow().uri.ends_with("watch?v=1"));
    gone();
    p.stop();
    until("home", || page() == "home");

    // -- files
    let choose = |files: &[&Path]| {
        let find = || gtk::Window::list_toplevels().into_iter().find_map(|t| t.downcast::<gtk::FileChooserDialog>().ok()).filter(|d| d.is_visible());
        until("the file dialog", || find().is_some());
        let d = find().unwrap();
        settle(300);
        #[allow(deprecated)]
        for f in files {
            d.set_file(&gio::File::for_path(f)).unwrap();
        }
        settle(700);
        #[allow(deprecated)]
        d.response(gtk::ResponseType::Accept);
        until("it closes", || find().is_none());
    };
    act("win.open");
    choose(&[&s.film]);
    until("the chosen film", || page() == "player" && p.position.get() > 0.2);
    act("win.add-subtitles");
    let subtitles = |p: &player::Player| p.mpv.get("track-list").as_array().unwrap().iter().filter(|t| t["type"] == "sub").count();
    let n = subtitles(&p);
    choose(&[&s.home.join("s.srt")]);
    until("other subtitles", || subtitles(&p) == n + 1);
    w.show_home();
    // -- the end
    act("win.close");
    settle(300);
    assert!(!w.window.is_visible());
    if let Some(mut k) = kwin {
        let _ = k.kill();
        let _ = k.wait();
    }
    drop((p, m, v, w));
    s.end();
    println!("hands: all passed");
}

/// An action of a row in a playlist: "add", "up", "down", "remove".
fn act_on(row: &gtk::ListBoxRow, name: &str) {
    row.activate_action(&format!("entry.{name}"), None).unwrap();
}
