//! The real window under Xvfb, with files of this computer.

mod common;
use common::*;

fn main() {
    let s = stage();
    let (home, music, shots, film, history) = (s.home.clone(), s.music.clone(), s.shots.clone(), s.film.clone(), s.history.clone());
    let make = || s.window();
    let w = make();
    let (p, m) = (w.player.clone(), w.home.clone());
    let page = || w.pages.visible_child_name().unwrap().to_string();
    let has_class = |c: &str| w.player.controls.child().and_then(|c| c.first_child()).is_some_and(|b| b.has_css_class(c));

    // the media centre
    until("the files are found", || m.videos.n_items() == 2 && m.music.n_items() == 1 && m.images.n_items() == 5);
    assert_eq!(page(), "home");
    assert!(titles(&m.videos).contains(&"film one".to_string()) && titles(&m.music) == ["Record"]);
    assert!(library::picture(&film, false).is_some_and(|p| p.exists()));
    settle(1200);
    shot(&w.window, "home");
    m.go(Spot::Videos);
    settle(600);
    shot(&w.window, "videos");

    // pictures
    m.go(Spot::Pictures);
    settle(1200);
    shot(&w.window, "pictures");
    let v = w.viewer.clone();
    let name = || v.title.title().to_string();
    let card = m.cards(&m.images, 9).into_iter().find(|c| c.title == "a 1").unwrap();
    w.open_card(&card);
    until("the picture", || page() == "viewer" && v.canvas.size() == (400.0, 600.0));
    v.back.emit_clicked();
    assert_eq!(page(), "home");
    // from Files: with the others of its folder, in order
    w.open_files(&[gio::File::for_path(shots.join("Trip/a 1.jpg"))]);
    until("the picture again", || v.canvas.size() == (400.0, 600.0));
    assert_eq!((name(), v.title.subtitle().to_string()), ("a 1.jpg".into(), "1 of 5".into()));
    shot(&w.window, "upright");
    v.key(gdk::Key::Right);
    until("the next", || v.canvas.size() == (1600.0, 1000.0) && v.canvas.percent() < 100);
    settle(200);
    let fits = v.canvas.percent();
    v.key(gdk::Key::r);
    assert!(v.canvas.size() == (1000.0, 1600.0) && v.canvas.percent() < fits);
    v.key(gdk::Key::_1);
    assert!(v.canvas.percent() == 100 && !v.canvas.fits());
    v.zoom(2.0, (50.0, 50.0));
    assert_eq!(v.percent.label().as_deref(), Some("200%"));
    v.key(gdk::Key::_0);
    assert!(v.canvas.fits());
    shot(&w.window, "viewer");
    v.key(gdk::Key::Right);
    until("the moving one", || v.canvas.size() == (320.0, 240.0));
    v.key(gdk::Key::Right);
    until("the WebP", || v.canvas.size() == (1200.0, 800.0) && name() == "a 10.webp");
    v.key(gdk::Key::Right);
    until("what is no picture", || name() == "b.jpg" && v.canvas.size() == (0.0, 0.0));
    settle(500);
    shot(&w.window, "no-picture");
    v.seconds.set(1);
    v.slides.set_active(true);
    until("the slideshow goes round", || name() == "a 1.jpg");
    v.slides.set_active(false);
    v.go(4);
    v.trash();
    until("it is gone", || !shots.join("Trip/b.jpg").exists() && name() == "a 10.webp");
    v.back.emit_clicked();
    let seen = |kind| w.player.history.seen().iter().filter(|e| e.kind == kind).count();
    assert_eq!(seen(Kind::Picture), 1);

    // a video from a card
    let before = (w.window.width(), w.window.height());
    let card = m.cards(&m.videos, 9).into_iter().find(|c| c.title == "film one").unwrap();
    w.play(&card);
    until("the video plays", || p.position.get() > 0.5 && p.now.borrow().video);
    assert_eq!(page(), "player");
    let now = p.now.borrow().clone();
    assert_eq!((now.title.as_str(), now.playing, now.duration.round()), ("The Test Film", true, 90.0));
    p.poke();
    assert!(has_class("controls") && p.controls.reveals_child());
    assert_eq!(w.window.title().as_deref(), Some("The Test Film"));
    // the picture is really drawn: not one colour
    settle(500);
    let picture = gtk::WidgetPaintable::new(Some(&p.page));
    let draw = || {
        let snapshot = gtk::Snapshot::new();
        picture.snapshot(&snapshot, 640.0, 400.0);
        snapshot.to_node()
    };
    until("something is drawn", || draw().is_some());
    let texture = w.window.renderer().unwrap().render_texture(draw().unwrap(), None);
    // larger than it is: mpv scales
    assert!(p.area.height() > 400);
    let mut px = vec![0u8; (texture.width() * texture.height() * 4) as usize];
    texture.download(&mut px, texture.width() as usize * 4);
    let colours: std::collections::HashSet<[u8; 3]> = px.chunks(4).map(|c| [c[0] >> 5, c[1] >> 5, c[2] >> 5]).collect();
    assert!(colours.len() > 20, "{} colours", colours.len());
    // the test picture is bright: no black grid over it
    let dark = px.chunks(4).filter(|c| c[..3].iter().all(|v| *v < 24)).count() * 100 / (px.len() / 4);
    assert!(dark < 20, "{dark}% is black");

    // tracks: subtitles and two languages
    assert_eq!(p.tracks.n_items(), 2);
    let state = |n: &str| p.actions.action_state(n).unwrap().str().unwrap_or("").to_string();
    let sections: Vec<i32> = (0..2).map(|i| p.tracks.item_link(i, "section").unwrap().n_items()).collect();
    assert_eq!(sections, [3, 2]);
    p.actions.activate_action("subtitles", Some(&"1".to_variant()));
    p.actions.activate_action("audio", Some(&"2".to_variant()));
    until("the tracks change", || state("subtitles") == "1" && state("audio") == "2");
    p.actions.activate_action("speed", Some(&"1.5".to_variant()));
    until("the speed", || state("speed") == "1.5");
    p.actions.activate_action("speed", Some(&"1".to_variant()));
    p.actions.activate_action("chapter", Some(&"1".to_variant()));
    until("the chapter", || p.position.get() >= 30.0 && state("chapter") == "1");
    p.poke();
    until("its name", || p.chapter.label() == "Middle");
    until("above the controls", || p.mpv.number("sub-pos") < 95.0);
    shot(&w.window, "player");

    // keys
    assert!(p.key(gdk::Key::space));
    until("it pauses", || !p.now.borrow().playing);
    assert_eq!(p.play.icon_name().as_deref(), Some("media-playback-start-symbolic"));
    let at = p.position.get();
    p.key(gdk::Key::Right);
    until("10 seconds on", || p.position.get() > at + 8.0);
    p.key(gdk::Key::Down);
    until("softer", || p.volume.value() == 95.0);
    assert!(!p.key(gdk::Key::x));
    // paused: the controls stay
    settle(2800);
    assert!(p.controls.reveals_child());
    p.key(gdk::Key::space);
    until("the controls go", || !p.controls.reveals_child() && !p.header.reveals_child());
    p.poke();
    assert!(p.controls.reveals_child());

    // back to the media centre: it plays on
    p.back.emit_clicked();
    assert_eq!(page(), "home");
    assert!(w.mini.reveals_child() && w.mini_title.label() == "The Test Film" && p.now.borrow().playing);
    // and on while a picture is looked at
    w.open_card(&m.cards(&m.images, 9).into_iter().find(|c| c.title == "a 1").unwrap());
    until("a picture over the film", || page() == "viewer" && v.canvas.size() == (400.0, 600.0));
    let at = p.position.get();
    until("the film goes on", || p.position.get() > at + 0.5);
    assert!(p.now.borrow().playing);
    v.back.emit_clicked();
    assert!(page() == "home" && w.mini.reveals_child());
    m.go(Spot::Home);
    until("continue watching", || says(m.start.upcast_ref(), "Continue Watching") && says(m.start.upcast_ref(), "Recently Viewed"));
    settle(700);
    shot(&w.window, "continue");
    // the desktop does not shine through the bar below
    let bar = s.home.join("bar.png");
    until("a picture of the bar", || ui::screenshot(&w.mini, &bar));
    let bar = gtk::gdk_pixbuf::Pixbuf::from_file(&bar).unwrap();
    assert!(!bar.has_alpha() || bar.read_pixel_bytes().chunks(bar.rowstride() as usize).all(|r| r[..bar.width() as usize * 4].chunks(4).all(|p| p[3] == 255)), "the bar is see-through");
    // the window has its own shape again
    until("the shape of before", || (w.window.width(), w.window.height()) == before);
    // what it is, and off the page and on again
    assert_eq!((card.says(), album_says(&m)), ("Video · This Computer".to_string(), "Album · This Computer".to_string()));
    let gone = m.cards(&m.images, 9).into_iter().find(|c| c.title == "a 1").unwrap();
    assert_eq!(gone.says(), "Picture · This Computer");
    w.forget(&gone);
    assert_eq!(seen(Kind::Picture), 0);
    let toast = |t: &str| says(w.window.upcast_ref(), t);
    until("the toast", || toast("Removed “a 1” from the history (Picture · This Computer)"));
    shot(&w.window, "removed");
    click(w.window.upcast_ref(), "Undo");
    until("it is back", || seen(Kind::Picture) == 1);

    // subtitles from a file go to the video, music makes a playlist
    p.open_files(&[gio::File::for_path(home.join("s.srt"))]);
    until("a second subtitle", || p.tracks.item_link(0, "section").unwrap().n_items() == 4);
    p.open_files(&[gio::File::for_path(&music)]);
    w.show_player();
    until("the song", || p.now.borrow().title == "Song" && p.now.borrow().artist == "Singer" && !p.now.borrow().video);
    assert!(p.now.borrow().first && !p.now.borrow().last);
    p.page.set_show_sidebar(true);
    p.key(gdk::Key::Page_Down);
    until("the other song", || p.now.borrow().title == "Other" && p.now.borrow().last);
    until("two rows", || p.list.row_at_index(1).is_some_and(|r| r.is_selected()) && p.list.row_at_index(2).is_none());
    until("it is heard", || p.position.get() > 1.0);
    until("its cover", || p.cover.paintable().is_some() && p.now.borrow().art.ends_with("cover.jpg"));
    assert!(p.music.is_visible());
    shot(&w.window, "music");
    p.page.set_show_sidebar(false);

    // an album
    w.show_home();
    m.go(Spot::Videos);
    let album = m.cards(&m.music, 9).remove(0);
    w.open_card(&album);
    let open = || w.collection.borrow().clone().unwrap();
    let names = || open().entries.borrow().iter().map(|e| e.title.clone()).collect::<Vec<_>>();
    until("the songs say who they are", || names() == ["Song", "Other"] && open().about.label() == "2 items · 2:20");
    settle(500);
    shot(&w.window, "album");
    open().list.emit_by_name::<()>("row-activated", &[&open().list.row_at_index(1).unwrap()]);
    until("the second one", || page() == "player" && p.now.borrow().title == "Other" && p.now.borrow().last && !p.now.borrow().first);
    until("both in order", || p.tracks_now().0.iter().map(|t| t.uri.clone()).collect::<Vec<_>>() == album.uris);
    assert_eq!(seen(Kind::Album), 1);

    // playlists on this computer
    w.show_home();
    w.nav.pop();
    m.go(Spot::Lists);
    settle(300);
    shot(&w.window, "no-playlists");
    lists::create(&w, "Evening", false, &album.entries());
    until("the playlist", || titles(&m.lists) == ["Evening"]);
    let file = music.join("Playlists/Evening.m3u8");
    let online = Entry { uri: "https://www.youtube.com/watch?v=abcdefghi_9".into(), title: "A Video".into(), artist: "Somebody".into(), length: 61.0, ..Default::default() };
    lists::put(&w, &m.store.read(&file).unwrap(), &[online.clone()]);
    w.open_card(&m.cards(&m.lists, 9)[0]);
    until("three in it", || names() == ["Song", "Other", "A Video"]);
    settle(600);
    shot(&w.window, "playlist");
    open().shift(2, 0);
    open().remove(1);
    let kept = |f: &Path| m.store.read(f).unwrap().entries.iter().map(|e| e.title.clone()).collect::<Vec<_>>();
    assert_eq!(kept(&file), ["A Video", "Other"]);
    open().rename("Night");
    let file = music.join("Playlists/Night.m3u8");
    assert!(titles(&m.lists) == ["Night"] && kept(&file).len() == 2);
    let dialog = lists::add_to_playlist(&w, vec![Entry::file(&film)]);
    settle(400);
    shot(&w.window, "add");
    assert!(says(dialog.upcast_ref(), "Night") && !says(dialog.upcast_ref(), "On YouTube"));
    dialog.force_close();
    open().delete();
    until("no playlists", || m.lists.n_items() == 0 && !file.exists());

    // it goes on where it stopped, in a new window too
    p.open(&card.uris);
    w.show_player();
    until("it resumes", || p.position.get() > 30.0);
    p.seek_to(50.0);
    until("at 50", || p.position.get() >= 50.0);
    w.window.close();
    settle(200);
    let position = History::open(history.clone()).position(&card.uris[0]).unwrap();
    assert!((50.0..60.0).contains(&position), "{position}");
    drop((p, m, v));
    let w = make();
    w.play(&card);
    until("it resumes again", || w.player.position.get() > 45.0);

    // the end, and again
    w.player.seek_to(89.0);
    until("the end", || w.player.mpv.get("eof-reached") == true);
    w.player.toggle();
    until("from the start", || w.player.now.borrow().playing && w.player.position.get() < 10.0);

    // MPRIS
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        mpris::start(&bus, &w.player, || {}, || {});
        settle(300);
        let answer: Rc<RefCell<Option<glib::Variant>>> = Rc::default();
        let ask = |iface: &str, method: &str, args: Option<glib::Variant>| {
            answer.replace(None);
            let a = answer.clone();
            bus.call(Some("org.mpris.MediaPlayer2.splashmedia"), "/org/mpris/MediaPlayer2", iface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 3000, gio::Cancellable::NONE, move |r| {
                a.replace(Some(r.expect("an answer")));
            });
            until("D-Bus answers", || answer.borrow().is_some());
            answer.take().unwrap()
        };
        const P: &str = "org.mpris.MediaPlayer2.Player";
        let get = |n: &str| ask("org.freedesktop.DBus.Properties", "Get", Some((P, n).to_variant())).child_value(0).as_variant().unwrap();
        assert_eq!(get("PlaybackStatus").str(), Some("Playing"));
        ask(P, "Pause", None);
        until("paused over D-Bus", || !w.player.now.borrow().playing);
        assert_eq!(get("PlaybackStatus").str(), Some("Paused"));
        ask(P, "Seek", Some((20_000_000i64,).to_variant()));
        until("sought over D-Bus", || w.player.position.get() >= 20.0);
        println!("gui: media controls ok");
    }
    // a watched film is not offered again; clearing forgets
    w.show_home();
    gtk::prelude::WidgetExt::activate_action(&w.window, "win.clear-history", None).unwrap();
    assert!(w.player.history.unfinished().is_empty() && w.player.history.seen().is_empty());

    w.window.close();
    drop(w);
    s.end();
    println!("gui: all passed");
}
