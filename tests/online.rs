//! The real window under Xvfb, with a made-up YouTube.

mod common;
use common::*;

fn main() {
    let s = stage();
    let (home, film) = (s.home.clone(), s.film.clone());
    let make = || s.window();
    let w = make();
    let (p, m) = (w.player.clone(), w.home.clone());
    let page = || w.pages.visible_child_name().unwrap().to_string();
    let state = |n: &str| p.actions.action_state(n).unwrap().str().unwrap_or("").to_string();
    let open = || w.collection.borrow().clone().unwrap();
    let names = || open().entries.borrow().iter().map(|e| e.title.clone()).collect::<Vec<_>>();
    let online = Entry { uri: "https://www.youtube.com/watch?v=abcdefghi_9".into(), title: "A Video".into(), artist: "Somebody".into(), length: 61.0, ..Default::default() };
    until("the files are found", || m.videos.n_items() == 2);
    // something to go away from
    p.open(&[gio::File::for_path(&film).uri().to_string()]);
    until("a video plays", || p.position.get() > 1.5);
    w.show_player();

    // signed in, in Settings: YouTube's recommendations
    w.show_home();
    assert!(!m.has_feeds());
    s.youtube();
    // the accounts service: None is signed out
    let session: Rc<RefCell<Option<String>>> = Rc::default();
    let allowed = Rc::new(Cell::new(false));
    accounts(&session, &allowed);
    session.replace(Some(".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n".into()));
    m.go(Spot::Recommended);
    // the user does not let it
    m.read_feeds();
    let status = || m.feed.shows();
    until("refused", || m.has_feeds() && status() == "status");
    assert_eq!(m.feed.list.store.n_items(), 0);
    // then does, and presses the button again
    allowed.set(true);
    m.go(Spot::Home);
    m.go(Spot::Recommended);
    until("recommendations, and more of them", || titles(&m.feed.list.store) == ["For You", "Even More"]);
    until("the session is renewed", || session.borrow().as_ref().is_some_and(|s| s.matches("# renewed").count() >= 4));
    let runtime = glib::user_runtime_dir();
    until("no cookies are left", || !std::fs::read_dir(&runtime).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with(&format!("splash-media-{}-", std::process::id()))));
    settle(300);
    shot(&w.window, "recommended");
    m.go(Spot::Subscriptions);
    assert_eq!(titles(&m.feed.list.store), ["From a Friend"]);
    // their playlists there
    m.go(Spot::Channels);
    until("the channels", || titles(&m.feed.list.store) == ["Chan", "Chan Two"]);
    settle(300);
    shot(&w.window, "subscribed");
    m.go(Spot::OnlineLists);
    assert_eq!(titles(&m.feed.list.store), ["My Mix"]);
    settle(300);
    shot(&w.window, "online-playlists");
    w.open_card(&m.cards(&m.feed.list.store, 9)[0]);
    until("all of it, in two parts", || names() == ["Video 1", "Video 2", "Video 3"]);
    let calls = |what: &str| s.called(what);
    open().shift(2, 0);
    until("the move", || calls("browse/edit_playlist|ACTION_MOVE_VIDEO_BEFORE|\"movedSetVideoIdSuccessor\":\"S1\"|\"setVideoId\":\"S3\"|\"playlistId\":\"PLone\""));
    open().remove(1);
    until("the removal", || calls("ACTION_REMOVE_VIDEO|\"setVideoId\":\"S1\""));
    let dialog = lists::add_to_playlist(&w, vec![online.clone()]);
    until("where it can go", || says(dialog.upcast_ref(), "My Mix") && says(dialog.upcast_ref(), "On YouTube"));
    settle(300);
    shot(&w.window, "add-online");
    dialog.force_close();
    lists::put(&w, &playlists::Playlist { place: playlists::Place::YouTube("PLone".into()), title: "My Mix".into(), entries: vec![], count: 0, picture: String::new(), editable: true }, &[online.clone()]);
    until("the video is added", || calls("ACTION_ADD_VIDEO|\"addedVideoId\":\"abcdefghi_9\""));
    lists::create(&w, "New \"one\"", true, &[online.clone()]);
    until("the new one", || calls("playlist/create|\"privacyStatus\":\"PRIVATE\"|\"title\":\"New \\\"one\\\"\"|abcdefghi_9"));
    open().delete();
    until("the deletion", || calls("playlist/delete|PLone") && w.nav.visible_page().and_then(|p| p.tag()).as_deref() == Some("home"));
    m.go(Spot::Home);
    settle(300);
    shot(&w.window, "signed-in");

    // YouTube
    m.go(Spot::Search);
    m.look_for("--exec x");
    until("results", || m.results.list.store.n_items() == 2);
    assert_eq!(s.asked.borrow().last().unwrap()[2..], ["--".to_string(), "ytsearch24:--exec x".to_string()]);
    shot(&w.window, "youtube");
    let found = m.cards(&m.results.list.store, 9);
    // YouTube itself answers: with more when the end is in sight
    m.look_for("cats");
    until("the first part", || m.results.list.store.n_items() == 24);
    let c = m.cards(&m.results.list.store, 1).remove(0);
    assert_eq!((c.about.as_str(), c.by.as_ref().map(|b| b.id.as_str()), c.says().as_str()), ("2.5M views · 1 year ago", Some("UCchan"), "Video · YouTube"));
    shot(&w.window, "results");
    fn scroller(w: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
        let mut c = w.first_child();
        while let Some(x) = c {
            if let Some(s) = x.downcast_ref::<gtk::ScrolledWindow>().cloned().or_else(|| scroller(&x)) {
                return Some(s);
            }
            c = x.next_sibling();
        }
        None
    }
    let list = scroller(m.results.pages.visible_child().unwrap().upcast_ref()).unwrap().vadjustment();
    for n in [48, 49] {
        until("the next part", || {
            list.set_value(list.upper());
            m.results.list.store.n_items() >= n
        });
    }
    settle(300);
    shot(&w.window, "more-results");
    m.filters.kinds[2].set_active(true);
    until("channels only", || titles(&m.results.list.store) == ["Chan"]);
    settle(300);
    shot(&w.window, "channels");
    m.filters.kinds[1].set_active(true);
    m.filters.rows[0].set_selected(2);
    m.filters.rows[2].set_selected(2);
    until("the filters", || calls("public|\"params\":\"CAMSBAgDEAE=\""));
    until("filtered", || m.results.list.store.n_items() == 24);
    // a channel
    w.open_card(&splash_media::home::Card::channel(c.by.as_ref().unwrap()));
    let ch = w.channels.borrow().last().unwrap().clone();
    let shown = || m.cards(&ch.items.store, 9).iter().map(|c| c.title.clone()).collect::<Vec<_>>();
    until("its videos", || shown() == ["Found 10001"] && ch.about.label() == "1.2M subscribers" && ch.page.title() == "The Channel");
    assert!(ch.tabs[0].is_visible() && !ch.tabs[1].is_visible() && ch.tabs[3].is_visible());
    settle(500);
    shot(&w.window, "channel");
    ch.search.set_text("in it");
    ch.search.emit_by_name::<()>("activate", &[]);
    until("searched in it", || shown() == ["Found 10001", "Found 10007"]);
    ch.tabs[3].emit_clicked();
    until("another page than asked for", || ch.pages.visible_child_name().as_deref() == Some("status"));
    w.nav.pop_to_tag("home");
    // signed out: nothing of it stays, and the search does
    session.take();
    let public = splash_media::playlists::Playlist { place: playlists::Place::YouTube("PLpublic".into()), title: "Public".into(), entries: vec![], count: 0, picture: String::new(), editable: false };
    until("it is signed out", || {
        m.read_feeds();
        !m.has_feeds() && m.feed.list.store.n_items() == 0
    });
    w.open_card(&splash_media::home::Card::list(&public));
    until("a playlist without an account", || names() == ["Video 1", "Video 7"]);
    w.nav.pop_to_tag("home");
    assert!(p.seek.value() > 1.0 && !p.curtain.is_visible());
    w.play(&found[0]);
    // while it loads: from the start, and nothing of the one before
    until("the next one loads", || p.now.borrow().uri == found[0].uris[0]);
    assert!(p.seek.value() < 0.1 && p.position.get() == 0.0 && p.curtain.is_visible() && p.chapters.n_items() == 0);
    shot(&w.window, "loading");
    until("its picture", || !p.curtain.is_visible());
    until("the online video", || p.position.get() > 0.5 && p.now.borrow().uri == found[0].uris[0]);
    assert_eq!(p.now.borrow().title, "Online & Video");
    // what the page says about it: chapters, and subtitles somebody reads
    until("its chapters", || p.chapters.n_items() == 3 && p.chapters_button.is_visible());
    let labels = || {
        let s = p.tracks.item_link(0, "section").unwrap();
        (0..s.n_items()).filter_map(|i| s.item_attribute_value(i, "label", None)?.get::<String>()).collect::<Vec<_>>()
    };
    until("its subtitles", || labels().iter().any(|l| l == "German · de") && labels().iter().any(|l| l == "English, automatic · en"));
    assert!(!labels().iter().any(|l| l.contains("af")), "{:?}", labels());
    let sid = p.mpv.get("track-list").as_array().unwrap().iter().find(|t| t["lang"] == "de").unwrap()["id"].to_string();
    p.actions.activate_action("subtitles", Some(&sid.to_variant()));
    until("it is fetched and shown", || p.mpv.get("sub-text") == "From the page");
    p.actions.activate_action("chapter", Some(&"1".to_variant()));
    assert_eq!(p.chapter_marks(), [20.0, 60.0]);
    assert!(p.seek_words(0.0).unwrap().ends_with("0:00 · One") && p.seek_words(9999.0).unwrap().ends_with(" · Three"));
    until("the second chapter", || p.position.get() >= 20.0 && state("chapter") == "1");
    // which one it is stands above the seek bar, and below the pointer
    until("its name", || p.chapter.label() == "Two" && p.chapter.is_mapped());
    p.poke();
    touch::<gtk::EventControllerMotion>(&p.seek, "motion", &[&(p.seek.width() as f64 * 0.8), &5.0]);
    assert!(p.bubble.is_visible() && p.bubble.label().ends_with(" · Three"), "{}", p.bubble.label());
    shot(&w.window, "chapters");
    settle(200);
    let (b, panel) = (p.bubble.compute_bounds(&p.page).unwrap(), p.controls.child().unwrap().first_child().unwrap().compute_bounds(&p.page).unwrap());
    let at = p.seek.compute_point(&p.page, &gtk::graphene::Point::new(p.seek.width() as f32 * 0.8, 0.0)).unwrap();
    assert!(b.y() + b.height() < panel.y() && b.y() + b.height() > panel.y() - 20.0, "{b:?} {panel:?}");
    assert!((b.x() + b.width() / 2.0 - at.x()).abs() < 3.0, "{b:?} {at:?}");
    // at the edge it stays in the window
    w.window.set_default_size(360, 600);
    settle(500);
    touch::<gtk::EventControllerMotion>(&p.seek, "motion", &[&(p.seek.width() as f64), &5.0]);
    settle(100);
    let b = p.bubble.compute_bounds(&p.page).unwrap();
    assert!(b.x() >= 0.0 && b.x() + b.width() <= p.page.width() as f32, "{b:?}");
    shot(&w.window, "chapters-narrow");
    touch::<gtk::EventControllerMotion>(&p.seek, "leave", &[]);
    assert!(!p.bubble.is_visible());
    w.window.set_default_size(1000, 700);

    // what other viewers marked is not played
    assert!(!s.called("skipSegments"), "that was no address of a real video");
    p.open(&[online.uri.clone()]);
    until("what to skip", || p.parts.borrow().len() == 1);
    assert!(s.called("skipSegments/fcf5?actionType=skip&category=sponsor") && !s.called("abcdefghi_9|skipSegments") && !s.called("category=intro"));
    until("it plays", || p.position.get() > 0.5 && p.now.borrow().uri == online.uri && p.chapters.n_items() == 3);
    assert!(p.seek_words(p.seek.width() as f64 * 26.0 / 90.0).unwrap().ends_with(" · Two · Sponsor"));
    p.seek_to(21.0);
    until("the sponsor is skipped", || p.position.get() >= 30.0);
    assert!(p.position.get() < 33.0 && says(p.toasts.upcast_ref(), "Skipped: Sponsor"));
    p.poke();
    shot(&w.window, "skipped");
    // again when somebody goes back to before it, or into the middle, or
    // moves the knob across it
    p.seek_to(20.5);
    until("back", || p.position.get() < 22.0);
    until("skipped again", || p.position.get() >= 30.0);
    p.seek_to(26.0);
    until("in the middle", || p.position.get() < 28.0);
    until("skipped from there", || p.position.get() >= 30.0);
    for at in [25.0, 27.0, 24.0, 21.0] {
        p.seek.emit_by_name::<bool>("change-value", &[&gtk::ScrollType::Jump, &at]);
        settle(60);
    }
    until("before it", || p.position.get() < 22.0);
    until("skipped after moving the knob across it", || p.position.get() >= 30.0);
    assert!(p.position.get() < 33.0);
    // undone: it plays, to the end
    let undo = || every::<gtk::Button>(&p.toasts).into_iter().filter(|b| b.label().as_deref() == Some("Undo")).collect::<Vec<_>>();
    until("one message, however often it skipped", || undo().len() == 1);
    undo()[0].emit_clicked();
    until("back in it", || p.position.get() < 24.0);
    settle(1500);
    assert!(p.position.get() < 28.0, "{}", p.position.get());
    // the settings change: asked again, and two in a row go at once
    std::fs::create_dir_all(prefs::path().parent().unwrap()).unwrap();
    std::fs::write(prefs::path(), r#"{"skip-intros": true}"#).unwrap();
    p.set_prefs(prefs::read(&prefs::path()));
    until("the intro too", || p.parts.borrow().len() == 2);
    until("past both", || p.position.get() >= 33.0);
    assert!(says(p.toasts.upcast_ref(), "Skipped: Sponsor, Intro"));
    // asked again: nothing is undone any more, and its chapter plays it
    p.set_prefs(prefs::Prefs { skip: vec![], ..prefs::read(&prefs::path()) });
    assert!(p.parts.borrow().is_empty());
    p.set_prefs(prefs::read(&prefs::path()));
    until("known again", || p.parts.borrow().len() == 2);
    p.parts.borrow_mut()[0].from = 20.0;
    p.actions.activate_action("chapter", Some(&"1".to_variant()));
    until("in it", || p.position.get() < 22.0);
    settle(1500);
    assert!(p.position.get() < 24.5, "{}", p.position.get());
    std::fs::remove_file(prefs::path()).unwrap();
    p.set_prefs(prefs::read(&prefs::path()));
    assert!(w.window.lookup_action("channel").unwrap().is_enabled());
    gtk::prelude::WidgetExt::activate_action(&w.window, "win.channel", None).unwrap();
    until("its channel", || page() == "home" && w.nav.visible_page().is_some_and(|p| p.title() == "The Channel"));
    w.nav.pop_to_tag("home");
    // with the cookies of the default browser, and only after it was asked for
    let last = |n: usize| s.asked.borrow().iter().rev().nth(n).unwrap().clone();
    assert_ne!(last(0)[0], "--cookies-from-browser");
    p.open(&["https://www.youtube.com/watch?v=3".into()]);
    until("the video that wants a sign-in", || p.position.get() > 0.5 && p.now.borrow().uri.ends_with("v=3"));
    assert_eq!(last(0)[..2], ["--cookies-from-browser", "firefox"]);
    assert!(last(1)[0] != "--cookies-from-browser" && last(1)[..] == last(0)[2..]);
    // from now on at once; other sites never get to it
    p.open(&["https://www.youtube.com/watch?v=1".into()]);
    until("the next one", || last(0)[0] == "--cookies-from-browser" && last(0).last().unwrap().ends_with("v=1"));
    p.open(&["https://notyoutube.com/v=1".into()]);
    until("another site", || last(0).last().unwrap().contains("notyoutube") && last(0)[0] != "--cookies-from-browser");
    // signed in on youtube.com in the default browser: that does too
    std::fs::create_dir_all(home.join(".mozilla/firefox/x.default")).unwrap();
    let made = Command::new("python3").args(["-I", "-c", "import sqlite3,sys\nd=sqlite3.connect(sys.argv[1])\nd.execute('create table moz_cookies(host,name,value,path,expiry,isSecure)')\nfor h,n in (('.youtube.com','SAPISID'),('.youtube.com','LOGIN_INFO'),('.bank.test','SECRET')): d.execute('insert into moz_cookies values(?,?,?,?,?,?)',(h,n,'v','/',4102444800,1))\nd.commit()"]).arg(home.join(".mozilla/firefox/x.default/cookies.sqlite")).status().unwrap();
    assert!(made.success());
    if glib::find_program_in_path("yt-dlp").is_some() {
        until("the browser's recommendations", || {
            m.read_feeds();
            settle(200);
            m.has_feeds() && says(m.start.upcast_ref(), "For You")
        });
        println!("gui: the browser's session ok");
    }
    // one that is gone: said, and back
    w.play(&found[1]);
    until("back at home", || page() == "home" && !p.playing_something());


    // narrow
    w.window.set_default_size(360, 600);
    settle(600);
    // Home's cards are where Online's are, and as wide, however wide the window is
    for width in [360, 640, 1040, 1250] {
        w.window.set_default_size(width, 700);
        settle(400);
        let mut at = Vec::new();
        for page in ["home", "online"] {
            w.home.go(if page == "home" { Spot::Home } else { Spot::Search });
            if page == "online" {
                w.home.look_for("cats");
                until("cats", || w.home.results.list.store.n_items() >= 24);
            }
            settle(500);
            shot(&w.window, &format!("{page}-{width}"));
            let c = covers(w.home.stack.visible_child().unwrap().upcast_ref(), &w.home.stack);
            at.push((c[0], c.get(1).filter(|c| c.0 > 100).copied()));
        }
        println!("online: cards at {width} ({}): {at:?}", w.window.width());
        let near = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1;
        assert!(at[0].0 .0 == 20 && near(at[0].0, at[1].0), "{at:?}");
        if let (Some(a), Some(b)) = (at[0].1, at[1].1) {
            assert!(near(a, b), "{at:?}");
        }
    }
    w.window.close();
    drop((p, m, w));
    s.end();
    println!("online: all passed");
}
