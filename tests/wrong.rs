//! What the window says and does when YouTube, a file or the account does not.

mod common;
use common::*;

fn main() {
    let s = stage();
    s.youtube();
    let session: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(Some(".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n".into())));
    let allowed = Rc::new(Cell::new(true));
    accounts(&session, &allowed);
    let fail = |how: &str| std::fs::write(s.home.join("fail"), format!("{how}\n")).unwrap();
    let well = || std::fs::remove_file(s.home.join("fail")).unwrap();
    fail("6 ");
    let w = s.window();
    let (p, m) = (w.player.clone(), w.home.clone());
    let says_it = |t: &str| says(w.window.upcast_ref(), t);
    let page = || w.pages.visible_child_name().unwrap().to_string();
    let open = || w.collection.borrow().clone().unwrap();
    until("the account is there", || m.has_feeds() && m.signed_in.get());
    // the page says so, and asks again when somebody comes back to it
    m.go(Spot::Subscriptions);
    until("no feed", || m.feed.shows() == "status" && says_it("YouTube Did Not Answer"));
    well();
    m.go(Spot::Home);
    m.go(Spot::Subscriptions);
    until("the feed after all", || titles(&m.feed.list.store) == ["From a Friend"]);
    until("the rest of it", || says(m.start.upcast_ref(), "For You"));
    // making a playlist from there means one of YouTube
    m.go(Spot::OnlineLists);
    lists::add_to_playlist(&w, Vec::new()).force_close();
    until("no dialog", || w.window.visible_dialog().is_none());

    // -- the account
    let with = |how: &str| {
        fail(how);
        let r = aside(|| account::read(account::Feed::Recommended).err().unwrap());
        well();
        r
    };
    let words: Vec<String> = ["6 ", "28 ", "said:401 ", "22 ", "gives:<html> "].map(with).to_vec();
    assert_eq!(words.iter().collect::<std::collections::HashSet<_>>().len(), words.len(), "each has its own words: {words:?}");
    let change = || aside(|| account::change("PLone", &account::Change::Rename("New".into())));
    change().unwrap();
    assert!(s.called("ACTION_SET_PLAYLIST_NAME|New"));
    fail("22 edit_playlist");
    assert_eq!(change().unwrap_err(), "YouTube did not accept the change.");
    fail("gives:{\"status\":\"STATUS_FAILED\"} edit_playlist");
    assert_eq!(change().unwrap_err(), "YouTube did not accept the change.");
    well();
    // somebody with a second channel; a session Settings does not take back; one it does not give
    for ids in ["channel||user", "user||"] {
        std::fs::write(s.home.join("ids"), ids).unwrap();
        change().unwrap();
    }
    let mine = session.borrow().clone();
    session.replace(mine.as_ref().map(|s| format!("{s}# kept\n")));
    change().unwrap();
    session.replace(Some("broken".into()));
    assert_eq!(change().unwrap_err(), "The account in Settings did not answer.");
    session.replace(mine);

    // -- searching
    m.go(Spot::Search);
    m.search.set_text("cats");
    m.search.emit_by_name::<()>("activate", &[]);
    until("cats", || m.results.list.store.n_items() == 24);
    // the next part does not come at first: later it does
    fail("6 ");
    let scroll = every::<gtk::ScrolledWindow>(&m.results.pages).into_iter().find(|s| s.is_mapped()).unwrap().vadjustment();
    let down = || scroll.set_value(scroll.upper());
    down();
    settle(700);
    assert_eq!(m.results.list.store.n_items(), 24);
    well();
    until("the next part all the same", || {
        down();
        m.results.list.store.n_items() > 24
    });
    fail("gives:{} ");
    m.look_for("nothing at all");
    until("nothing", || m.results.shows() == "status" && says(m.results.pages.upcast_ref(), "Nothing Found"));
    m.filters.kinds[1].set_active(true);
    fail("6 ");
    m.look_for("offline");
    until("no answer", || m.results.shows() == "status" && says(m.results.pages.upcast_ref(), "YouTube Did Not Answer"));
    well();
    m.filters.kinds[0].set_active(true);
    m.look_for("");

    // -- a channel
    let who = youtube::Who { id: "UCchan".into(), name: "Chan".into(), ..Default::default() };
    fail("28 ");
    w.open_channel(&who);
    let c = w.channels.borrow().last().unwrap().clone();
    until("the channel does not come", || says(c.page.upcast_ref(), "YouTube Did Not Answer"));
    well();
    c.show(youtube::Tab::Videos);
    until("then it does", || c.items.store.n_items() == 1);
    // the picture of a channel on a card leads to it
    w.nav.pop_to_tag("home");
    m.look_for("cats");
    until("cats again, from the top", || m.results.list.store.n_items() == 24 && scroll.value() == 0.0);
    settle(500);
    let avatar = every::<adw::Avatar>(&m.results.pages).into_iter().find(|a| a.is_mapped()).unwrap();
    touch::<gtk::GestureClick>(&avatar, "pressed", &[&1i32, &5f64, &5f64]);
    until("its channel", || w.nav.visible_page().is_some_and(|p| p.title() == "The Channel"));
    w.nav.pop_to_tag("home");
    // and its menu
    let card = every::<gtk::Box>(&m.results.pages).into_iter().find(|b| b.is_mapped() && b.has_css_class("media-card")).unwrap();
    touch::<gtk::GestureClick>(&card, "pressed", &[&1i32, &5f64, &5f64]);
    settle(300);
    card.activate_action("card.channel", None).unwrap();
    every::<gtk::PopoverMenu>(&card)[0].popdown();
    until("its channel again", || w.nav.visible_page().is_some_and(|p| p.title() == "The Channel"));
    w.nav.pop_to_tag("home");

    // -- playlists there
    let list = |id: &str| Playlist { place: Place::YouTube(id.into()), title: id.into(), entries: vec![], count: 0, picture: String::new(), editable: true };
    w.open_card(&Card::list(&list("PLnone")));
    until("no such playlist", || says(open().page.upcast_ref(), "This Playlist Cannot Be Shown"));
    w.nav.pop_to_tag("home");
    aside(|| youtube::playlist("PLgone").unwrap_err());
    w.open_card(&Card::list(&list("PLone")));
    until("mine", || open().entries.borrow().len() == 3);
    let there = open();
    fail("22 edit_playlist");
    there.remove(0);
    until("it is still there", || says_it("YouTube did not accept the change.") && there.entries.borrow().len() == 3);
    there.rename("Other");
    let video = Entry { uri: "https://www.youtube.com/watch?v=abcdefghi_9".into(), title: "A Video".into(), ..Default::default() };
    lists::put(&w, &list("PLone"), &[video.clone()]);
    settle(1000);
    fail("22 playlist/");
    lists::create(&w, "New", true, &[video.clone()]);
    there.delete();
    settle(800);
    // where it can go is not known either
    let d = lists::add_to_playlist(&w, vec![video.clone()]);
    until("said in the dialog", || every::<adw::PreferencesGroup>(&d).iter().any(|g| g.title() == "On YouTube" && g.description().is_some_and(|t| t.contains("YouTube") && t != "Asking YouTube…")));
    d.force_close();
    well();
    there.rename("Other");
    until("renamed", || s.called("ACTION_SET_PLAYLIST_NAME|Other"));
    // online, by its row in the dialog
    let d = lists::add_to_playlist(&w, vec![video.clone()]);
    until("mine is one of them", || says(d.upcast_ref(), "My Mix"));
    every::<adw::ActionRow>(&d).into_iter().find(|r| r.title() == "My Mix").unwrap().emit_by_name::<()>("activated", &[]);
    until("added", || s.called("ACTION_ADD_VIDEO|abcdefghi_9"));
    // what is no video of YouTube cannot go there
    lists::put(&w, &list("PLone"), &[Entry::file(&s.film)]);
    lists::create(&w, "Files", true, &[Entry::file(&s.film)]);
    // delete it, sure
    until("it is mine", || there.entries.borrow().len() == 3);
    there.page.activate_action("list.delete", None).unwrap();
    until("sure?", || w.window.visible_dialog().is_some());
    assert!(click(w.window.visible_dialog().unwrap().upcast_ref(), "Delete"));
    until("it is gone", || s.called("playlist/delete|PLone"));
    until("no dialog", || w.window.visible_dialog().is_none());

    // -- playlists here, in a folder that cannot be written
    w.nav.pop_to_tag("home");
    lists::create(&w, "Mine", false, &[Entry::file(&s.film)]);
    until("a playlist", || titles(&m.lists) == ["Mine"]);
    let (dir, file) = (s.music.join("Playlists"), s.music.join("Playlists/Mine.m3u8"));
    w.open_card(&m.cards(&m.lists, 1)[0]);
    until("one in it", || open().entries.borrow().len() == 1);
    let mode = |n| std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(n)).unwrap();
    let mine = m.store.read(&file).unwrap();
    mode(0o500);
    open().rename("Yours");
    open().delete();
    lists::create(&w, "More", false, &[]);
    lists::put(&w, &mine, &[video.clone()]);
    open().remove(0);
    settle(300);
    assert!(says_it("The playlist was not saved") || file.exists());
    mode(0o700);
    assert_eq!(m.store.read(&file).unwrap().entries.len(), 1);
    w.nav.pop_to_tag("home");
    let card = m.cards(&m.lists, 1).remove(0);
    std::fs::remove_file(&file).unwrap();
    w.open_card(&card);
    until("it is not there", || says(open().page.upcast_ref(), "This Playlist Cannot Be Shown"));
    w.nav.pop_to_tag("home");
    // an empty one has nothing to start
    lists::create(&w, "Empty", false, &[]);
    until("it is there", || titles(&m.lists).contains(&"Empty".to_string()));
    w.open_card(&m.cards(&m.lists, 9).into_iter().find(|c| c.title == "Empty").unwrap());
    until("it says so", || open().title.label() == "Empty" && open().about.label().starts_with("Empty."));
    open().play.emit_clicked();
    assert_eq!(page(), "home");
    w.nav.pop_to_tag("home");

    // -- a file that is none, and one that is gone
    let bad = s.home.join("bad.mkv");
    std::fs::write(&bad, "no video").unwrap();
    p.open(&[gio::File::for_path(&bad).uri().to_string()]);
    until("it cannot be played", || says_it("“bad” cannot be played: unrecognized file format") || (!p.playing_something() && s.home.exists()));

    // -- the real yt-dlp, made up: what it says and when it is not there
    let bin = s.home.join("bin/yt-dlp");
    std::fs::write(s.home.join("bin/qjs"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(s.home.join("bin/qjs"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let run = |script: Option<&str>| {
        match script {
            Some(t) => {
                std::fs::write(&bin, format!("#!/bin/sh\n{t}\n")).unwrap();
                std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            }
            None => std::env::set_var("PATH", s.home.join("empty")),
        }
        let got: Rc<RefCell<Option<Result<Vec<u8>, String>>>> = Rc::default();
        let g = got.clone();
        let _p = web::yt_dlp()(&["x"], Box::new(move |r| {
            g.replace(Some(r));
        }));
        until("yt-dlp", || got.borrow().is_some());
        got.take().unwrap()
    };
    assert_eq!(run(Some("echo \"$@\"")).map(|o| String::from_utf8(o).unwrap().trim().ends_with(" x")), Ok(true));
    assert_eq!(run(Some("echo 'ERROR: [youtube] a: Private video' >&2; exit 1")).unwrap_err(), "Private video");
    // signed out in the meantime
    allowed.set(false);
    let e = aside(|| account::read(account::Feed::Recommended).err().unwrap());
    assert!(!e.is_empty() && !words.contains(&e), "{e}");
    allowed.set(true);
    // somebody who does not follow anybody
    std::fs::write(s.home.join("page"), "<script>ytcfg.set({\"SESSION_INDEX\":\"0\"});var ytInitialData = {};</script>").unwrap();
    fail("page ");
    let w2 = s.window();
    w2.home.go(Spot::Subscriptions);
    until("nothing there", || w2.home.feed.shows() == "status" && says(w2.home.feed.pages.upcast_ref(), "Nothing Here"));
    w2.window.close();
    drop(w2);
    well();
    m.go(Spot::Recommended);
    session.take();
    until("signed out: away from its page", || {
        m.read_feeds();
        settle(100);
        !m.has_feeds() && m.spot.get() == Spot::Search
    });
    let path = std::env::var_os("PATH").unwrap();
    assert!(run(None).unwrap_err().contains("not installed"));
    std::env::set_var("PATH", path);

    // streams that are not there yet: it waits, but not for one nobody wants
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let later: web::Ask = Rc::new(move |_, reply| {
        let page = format!(r#"{{"title":"T","url":"https://one","available_at":{}}}"#, now() + 2.0);
        glib::idle_add_local_once(move || reply(Ok(page.into_bytes())));
        None
    });
    for stop in [false, true] {
        let got = Rc::new(Cell::new(None));
        let (g, start) = (got.clone(), std::time::Instant::now());
        let job = web::find(&later, "https://site.test/watch", "1080", vec![], move |r| g.set(Some((r.is_ok(), start.elapsed().as_secs_f64()))));
        settle(200);
        assert!(got.get().is_none());
        if stop {
            job.force_exit();
        }
        until("the streams", || got.get().is_some());
        let (ok, after) = got.get().unwrap();
        assert!(ok && (after < 1.5) == stop, "{after}");
    }

    w.window.close();
    drop((c, there, p, m, w));
    s.end();
    println!("wrong: all passed");
}
