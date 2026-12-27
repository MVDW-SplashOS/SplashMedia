//! The picture viewer: files let go on it, keys, pointer, full screen, the Trash.

mod common;
use common::*;
use gtk::subclass::prelude::ObjectSubclassIsExt;

const NONE: gdk::ModifierType = gdk::ModifierType::empty();
const CTRL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;

fn key_escape(page: &impl IsA<gtk::Widget>) {
    assert!(press(page, gdk::Key::Escape, NONE));
}

fn main() {
    // GTK asks the file manager itself, not the portal
    std::env::set_var("GDK_DEBUG", "no-portals");
    let s = stage();
    // a reader of text that always says the same, slowly, and a browser that
    // writes down what it is asked
    let bin = s.home.join("reader");
    std::fs::create_dir_all(&bin).unwrap();
    let script = |name: &str, text: &str| {
        let f = bin.join(name);
        std::fs::write(&f, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        f
    };
    let line = |t: &str, y: u32| {
        let n = t.chars().count() as f64;
        let at: Vec<f64> = (0..n as u32).map(|i| (i as f64 + 0.5) / n).collect();
        format!(r#"{{"quad": [[400, {y}], [1200, {y}], [1200, {}], [400, {}]], "text": "{t}", "at": {at:?}, "sure": 1}}"#, y + 100, y + 100)
    };
    let says_this = s.home.join("says.json");
    std::fs::write(&says_this, format!(r#"{{"width": 1600, "height": 1000, "lines": [{}, {}]}}"#, line("two words", 200), line("and more", 320))).unwrap();
    std::env::set_var("SPLASH_OCR", script("ocr", &format!("head -c 200 | head -5 > {0}/asked; cat > /dev/null; sleep 0.3; cat {0}/says.json", s.home.display())));
    let many = (0..40).map(|i| format!("tag {i}")).collect::<Vec<_>>().join("\n");
    std::env::set_var("SPLASH_SEARCH", script("search", &format!("printf '%s' \"$*\" > {}/tags-asked; printf 'park bench\n{}\n'", s.home.display(), many)));
    let surf = script("surf", &format!("printf '%s' \"$1\" > {0}/surf.part; mv {0}/surf.part {0}/surf-asked", s.home.display()));
    let apps = s.home.join(".data/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("com.splashos.Surf.desktop"), format!("[Desktop Entry]\nType=Application\nName=Surf\nExec={} %U\nMimeType=x-scheme-handler/https;\n", surf.display())).unwrap();
    std::fs::create_dir_all(s.home.join(".config")).unwrap();
    std::fs::write(s.home.join(".config/mimeapps.list"), "[Default Applications]\nx-scheme-handler/https=com.splashos.Surf.desktop\n").unwrap();
    let kwin = s.manager();
    let w = s.window();
    let (p, m, v) = (w.player.clone(), w.home.clone(), w.viewer.clone());
    let page = || w.pages.visible_child_name().unwrap().to_string();
    let act = |name: &str| gtk::prelude::WidgetExt::activate_action(&w.window, name, None).unwrap();
    let dialog = || w.window.visible_dialog();
    let says_it = |t: &str| says(w.window.upcast_ref(), t);
    let gone = || until("the dialog goes", || dialog().is_none());
    until("the files are found", || m.videos.n_items() == 2 && m.images.n_items() == 5 && m.music.n_items() == 1);

    let full = || w.window.is_fullscreen();

    // let go above the window
    let files = |all: &[&Path]| gdk::FileList::from_array(&all.iter().map(gio::File::for_path).collect::<Vec<_>>());
    let trip = s.shots.join("Trip");
    let drop_it = |l: gdk::FileList| touch::<gtk::DropTarget>(&w.window, "drop", &[&glib::BoxedValue(l.to_value()), &1f64, &1f64]);
    drop_it(files(&[&trip.join("a 2.png"), &trip.join("a 3.gif")]));
    until("two pictures", || page() == "viewer" && v.files.borrow().len() == 2);
    // a folder of pictures; a file whose name does not say what it is
    w.open_files(&[gio::File::for_path(&trip)]);
    until("the folder", || v.files.borrow().len() == 5);
    std::fs::copy(trip.join("a 2.png"), s.home.join("nameless")).unwrap();
    w.open_files(&[gio::File::for_path(s.home.join("nameless"))]);
    until("a picture all the same", || v.files.borrow().len() == 1 && v.canvas.size() == (1600.0, 1000.0));

    // one that is not in the gallery, from the history
    w.open_card(&Card { what: What::Picture, uris: vec![gio::File::for_path(s.music.join("Band/Record/cover.jpg")).uri().into()], ..Default::default() });
    until("with its folder", || v.current().is_some_and(|p| p.ends_with("cover.jpg")) && v.canvas.size() == (300.0, 300.0));
    // held as in a mirror
    let mut jpeg = std::fs::read(trip.join("a 1.jpg")).unwrap();
    let at = jpeg.windows(9).position(|b| b == b"\x12\x01\x03\0\x01\0\0\0\x06").unwrap();
    jpeg[at + 8] = 2;
    std::fs::write(s.home.join("mirror.jpg"), jpeg).unwrap();
    w.view(vec![s.home.join("mirror.jpg")], 0);
    until("the mirrored one", || v.canvas.size() == (600.0, 400.0));
    settle(200);

    // -- the viewer
    let key = |k| assert!(press(&v.page, k, NONE), "{k:?}");
    let named = |n: &str| v.current().is_some_and(|p| p.ends_with(n));
    w.open_files(&[gio::File::for_path(trip.join("a 2.png"))]);
    until("the picture", || v.canvas.size() == (1600.0, 1000.0) && named("a 2.png"));
    key(gdk::Key::End);
    until("the last", || named("b.jpg"));
    key(gdk::Key::Home);
    until("the first", || named("a 1.jpg"));
    v.next.emit_clicked();
    until("the second", || named("a 2.png") && v.canvas.size() == (1600.0, 1000.0));
    v.previous.emit_clicked();
    until("the first again", || named("a 1.jpg"));
    key(gdk::Key::Right);
    key(gdk::Key::Left);
    key(gdk::Key::Right);
    until("the second again", || named("a 2.png") && v.canvas.size() == (1600.0, 1000.0));
    let fits = v.canvas.percent();
    key(gdk::Key::plus);
    let near = v.canvas.percent();
    assert!(near > fits);
    key(gdk::Key::minus);
    assert!(v.canvas.percent() < near);
    v.percent.emit_clicked();
    assert_eq!(v.canvas.percent(), 100);
    v.percent.emit_clicked();
    assert!(v.canvas.fits());
    touch::<gtk::GestureClick>(&v.canvas, "released", &[&2i32, &50f64, &50f64]);
    assert_eq!(v.canvas.percent(), 100);
    touch::<gtk::GestureDrag>(&v.canvas, "drag-begin", &[&50f64, &50f64]);
    touch::<gtk::GestureDrag>(&v.canvas, "drag-update", &[&30f64, &20f64]);
    touch::<gtk::GestureDrag>(&v.canvas, "drag-end", &[&30f64, &20f64]);
    touch::<gtk::EventControllerScroll>(&v.canvas, "scroll", &[&0f64, &-1f64]);
    assert_eq!(v.canvas.percent(), 115);
    let bar = every::<gtk::Button>(&v.page);
    for (icon, more) in [("zoom-out", false), ("zoom-in", true), ("rotate", false)] {
        let (b, was) = (bar.iter().find(|b| b.icon_name().is_some_and(|i| i.contains(icon))).unwrap_or_else(|| panic!("{icon}")), (v.canvas.percent(), v.canvas.size()));
        b.emit_clicked();
        assert!(if icon == "rotate" { v.canvas.size() != was.1 } else { (v.canvas.percent() > was.0) == more });
    }
    let over = every::<gtk::Overlay>(&v.page);
    over.iter().for_each(|o| { touch::<gtk::EventControllerMotion>(o, "motion", &[&9f64, &9f64]); });
    key(gdk::Key::F5);
    assert!(v.slides.is_active());
    key(gdk::Key::F5);
    assert!(!press(&v.page, gdk::Key::x, NONE) && !press(&v.page, gdk::Key::o, CTRL));

    // -- the text in it
    // (as it was when it came: by now it is turned)
    key(gdk::Key::Right);
    key(gdk::Key::Left);
    assert_eq!(v.canvas.size(), (1600.0, 1000.0));
    let bar = |label: &str| every::<gtk::Button>(&v.text_bar).into_iter().find(|b| b.label().is_some_and(|l| l == label)).unwrap_or_else(|| panic!("{label}"));
    let clip = || {
        let got: Rc<RefCell<Option<String>>> = Rc::default();
        let g = got.clone();
        v.page.clipboard().read_text_async(gio::Cancellable::NONE, move |t| {
            g.replace(Some(t.ok().flatten().unwrap_or_default().into()));
        });
        until("the clipboard", || got.borrow().is_some());
        let t = got.take();
        t.unwrap()
    };
    let there = |x: f64, y: f64| v.canvas.on_screen([x, y]);
    let drag = |a: (f64, f64), b: (f64, f64)| {
        let g = v.canvas.observe_controllers();
        let g = (0..g.n_items()).find_map(|i| g.item(i).and_downcast::<gtk::GestureDrag>()).unwrap();
        g.emit_by_name::<()>("drag-begin", &[&a.0, &a.1]);
        v.canvas.drag_to(a, b);
        v.select(v.canvas.selected());
    };
    // by itself: nothing to press, and nothing to see of it
    let known = || v.canvas.imp().text.borrow().is_some();
    assert!(!known());
    until("it is read", known);
    assert!(std::fs::read_to_string(s.home.join("asked")).unwrap().starts_with("P7\nWIDTH 1600\nHEIGHT 1000\nDEPTH 4\n"));
    assert!(!v.text_bar.is_visible() && v.canvas.selected().is_none());
    // from the second word to the next line, and only as much of it
    let (from, to) = (there(400.0 + 800.0 / 9.0 * 4.1, 250.0), there(690.0, 370.0));
    drag(from, to);
    settle(300);
    shot(&w.window, "text-selected");
    bar("Copy").emit_clicked();
    assert_eq!(clip(), "words\nand");
    // as it was held, turned and closer
    for _ in 0..3 {
        key(gdk::Key::r);
        key(gdk::Key::plus);
        drag(there(400.0 + 800.0 / 9.0 * 4.1, 250.0), there(690.0, 370.0));
        assert!(press(&v.page, gdk::Key::c, CTRL));
        assert_eq!(clip(), "words\nand");
    }
    key(gdk::Key::r);
    key(gdk::Key::_0);
    // twice a word, three times the line
    let at = there(450.0, 250.0);
    touch::<gtk::GestureClick>(&v.canvas, "released", &[&2i32, &at.0, &at.1]);
    assert!(v.canvas.fits());
    bar("Search").emit_clicked();
    let asked = || std::fs::read_to_string(s.home.join("surf-asked")).unwrap_or_default();
    until("the search", || asked() == "--search=two");
    touch::<gtk::GestureClick>(&v.canvas, "released", &[&3i32, &at.0, &at.1]);
    bar("Copy").emit_clicked();
    assert_eq!(clip(), "two words");
    // beside the text it moves the picture, and nothing is selected
    drag((3.0, 3.0), (30.0, 30.0));
    assert!(v.canvas.selected().is_none());
    assert!(press(&v.page, gdk::Key::a, CTRL));
    bar("Copy").emit_clicked();
    assert_eq!(clip(), "two words\nand more");
    bar("Translate").emit_clicked();
    // it is English: Media says so, and no browser opens
    until("why not", || says(w.window.upcast_ref(), "This is English already"));
    assert_eq!(asked(), "--search=two");
    // Escape: the selection, and only then the picture
    key_escape(&v.page);
    assert!(v.canvas.selected().is_none() && !v.text_bar.is_visible() && page() == "viewer");
    // it is kept with the file: there at once the next time, and for a search
    let film_words = splash_ocr_client::words(&v.current().unwrap());
    assert!(film_words.is_none_or(|w| w == [(None, "two words\nand more".to_string())]));
    std::fs::remove_file(s.home.join("asked")).unwrap();
    key(gdk::Key::Right);
    key(gdk::Key::Left);
    until("it is known", known);
    settle(500);
    assert!(!s.home.join("asked").exists());
    let forget = || std::fs::remove_dir_all(s.home.join(".cache/splash-ocr")).unwrap();
    forget();
    // gone on before it was read, and a drag that is over before it is
    key(gdk::Key::Right);
    key(gdk::Key::Left);
    until("back again", || v.canvas.size() == (1600.0, 1000.0));
    assert!(!known());
    drag(there(400.0 + 800.0 / 9.0 * 4.1, 250.0), there(690.0, 370.0));
    assert!(v.canvas.selected().is_none() && !known());
    until("what the drag was over", || v.text_bar.is_visible());
    bar("Copy").emit_clicked();
    assert_eq!(clip(), "words\nand");
    // nothing there, and a reader that fails: nobody hears of it
    for says in [r#"{"width": 1, "height": 1, "lines": []}"#, "no"] {
        std::fs::write(&says_this, says).unwrap();
        std::fs::remove_file(s.home.join("asked")).unwrap();
        forget();
        key(gdk::Key::Right);
        key(gdk::Key::Left);
        until("it is asked", || s.home.join("asked").exists());
        settle(700);
        drag(there(500.0, 250.0), there(690.0, 370.0));
        assert!(!known() && !v.text_bar.is_visible() && !says_it("No Text") && !says_it("splash-ocr"));
    }

    // a mirrored picture, and one that moves
    key(gdk::Key::Right);
    until("the one that moves", || v.canvas.size() == (320.0, 240.0));
    settle(500);
    // what is told about it
    v.page.activate_action("viewer.details", None).unwrap();
    until("the details", || dialog().is_some_and(|d| says(d.upcast_ref(), "320 × 240") && says(d.upcast_ref(), "a 3.gif")));
    settle(200);
    shot(&w.window, "details");
    // the words it is found by: those that are seen in it, and one's own
    until("what is seen", || dialog().is_some_and(|d| says(d.upcast_ref(), "What can be seen in it") && says(d.upcast_ref(), "park bench")));
    assert!(std::fs::read_to_string(s.home.join("tags-asked")).unwrap().ends_with("a 3.gif"));
    let tags = || every::<gtk::Box>(&dialog().unwrap()).into_iter().filter(|b| b.has_css_class("own")).count();
    let seen = || every::<gtk::Label>(&dialog().unwrap()).into_iter().filter(|b| b.has_css_class("tag")).count();
    assert_eq!((tags(), seen()), (0, 24));
    assert!(click(dialog().unwrap().upcast_ref(), "Show All 41"));
    assert_eq!(seen(), 41);
    let entry = every::<adw::EntryRow>(&dialog().unwrap()).remove(0);
    let three = trip.join("a 3.gif");
    let was = std::fs::read(&three).unwrap();
    for (typed, now) in [("Oma's garden", 1), ("holiday, 2026", 3), ("HOLIDAY", 3)] {
        entry.set_text(typed);
        every::<gtk::Button>(&entry).into_iter().find(|b| b.tooltip_text().as_deref() == Some("Add")).unwrap().emit_clicked();
        assert_eq!((tags(), entry.text().as_str()), (now, ""), "{typed}");
    }
    settle(200);
    // each in its place: none over another, none outside
    let bounds: Vec<_> = every::<gtk::Label>(&dialog().unwrap()).into_iter().filter(|b| b.has_css_class("tag")).map(|l| l.compute_bounds(&l.parent().unwrap()).unwrap()).collect();
    for (i, a) in bounds.iter().enumerate() {
        assert!(a.x() >= 0.0 && bounds[..i].iter().all(|b| a.intersection(b).is_none()), "{i}: {a:?}");
    }
    let scroll = every::<gtk::ScrolledWindow>(&dialog().unwrap()).remove(0).vadjustment();
    scroll.set_value(scroll.upper());
    shot(&w.window, "details-tags");
    assert_eq!(splash_tags::search::own_tags(&three), ["Oma's garden", "holiday", "2026"]);
    let away = every::<gtk::Button>(&dialog().unwrap()).into_iter().find(|b| b.tooltip_text().as_deref() == Some("Remove")).unwrap();
    away.emit_clicked();
    assert_eq!((tags(), splash_tags::search::own_tags(&three).len()), (2, 2));
    assert_eq!(std::fs::read(&three).unwrap(), was);
    dialog().unwrap().force_close();
    gone();
    // the file manager, made up
    let shown: Rc<RefCell<String>> = Rc::default();
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.freedesktop.FileManager1"><method name="ShowItems"><arg type="as" direction="in"/><arg type="s" direction="in"/></method></interface></node>"#).unwrap();
    let to = shown.clone();
    bus.register_object("/org/freedesktop/FileManager1", &node.lookup_interface("org.freedesktop.FileManager1").unwrap())
        .method_call(move |_, _, _, _, _, args, call| {
            to.replace(args.print(false).into());
            call.return_value(None);
        })
        .build()
        .unwrap();
    gio::bus_own_name_on_connection(&bus, "org.freedesktop.FileManager1", gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});
    settle(200);
    v.page.activate_action("viewer.show", None).unwrap();
    until("the file manager", || shown.borrow().contains("a%203.gif"));
    assert!(press(&v.page, gdk::Key::c, CTRL));
    until("copied", || says_it("Copied"));
    let formats = v.page.clipboard().formats();
    assert!(formats.contains_type(gdk::FileList::static_type()) && formats.contains_type(gdk::Texture::static_type()));
    if kwin.is_some() {
        key(gdk::Key::f);
        until("full screen", full);
        until("nothing in the way", || !v.controls.reveals_child());
        key(gdk::Key::Escape);
        until("a window", || !full());
    }
    key(gdk::Key::Delete);
    until("in the Trash", || !trip.join("a 3.gif").exists());
    std::fs::remove_file(s.home.join("nameless")).unwrap();
    key(gdk::Key::Escape);
    until("home", || page() == "home");
    // a file that is gone cannot go to the Trash; the last one goes, and so does the page
    let one = s.home.join("one.png");
    std::fs::copy(trip.join("a 2.png"), &one).unwrap();
    w.view(vec![one.clone()], 0);
    std::fs::rename(&one, s.home.join("two.png")).unwrap();
    v.trash();
    assert!(page() == "viewer" && v.files.borrow().len() == 1);
    std::fs::rename(s.home.join("two.png"), &one).unwrap();
    v.trash();
    until("the last one", || page() == "home");

    // -- the end, in the middle of a slideshow
    w.view(vec![trip.join("a 1.jpg"), trip.join("a 2.png")], 0);
    v.slides.set_active(true);
    act("win.close");
    settle(300);
    assert!(!w.window.is_visible());
    if let Some(mut k) = kwin {
        let _ = k.kill();
        let _ = k.wait();
    }
    drop((p, m, v, w));
    s.end();
    println!("eyes: all passed");
}

