//! The picture viewer: files let go on it, keys, pointer, full screen, the Trash.

mod common;
use common::*;

const NONE: gdk::ModifierType = gdk::ModifierType::empty();
const CTRL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;

fn main() {
    // GTK asks the file manager itself, not the portal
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
    // a mirrored picture, and one that moves
    key(gdk::Key::Right);
    until("the one that moves", || v.canvas.size() == (320.0, 240.0));
    settle(500);
    // what is told about it
    v.page.activate_action("viewer.details", None).unwrap();
    until("the details", || dialog().is_some_and(|d| says(d.upcast_ref(), "320 × 240") && says(d.upcast_ref(), "a 3.gif")));
    settle(200);
    shot(&w.window, "details");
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

