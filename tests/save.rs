//! Ctrl+S: the online video that plays goes to SplashOS Downloads, here one
//! that is made up.

mod common;
use common::*;
use splash_media::save;

const XML: &str = r#"<node><interface name="com.splashos.Downloads1">
<method name="Detect"><arg type="s" direction="in"/><arg type="a(sss)" direction="out"/></method>
<method name="Plan"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="out"/><arg type="b" direction="out"/></method>
<method name="Fetch"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
<method name="Show"/></interface></node>"#;

fn main() {
    let s = stage();
    let w = s.window();
    let p = w.player.clone();
    let folder = s.home.join("Videos/Saved");
    let ctrl_s = || {
        // the keys are the action's, and it can be used
        assert_eq!(s.app.accels_for_action("win.save"), ["<Control>s"]);
        gtk::prelude::WidgetExt::activate_action(&w.window, "win.save", None).unwrap();
    };
    let enabled = || w.window.lookup_action("save").unwrap().is_enabled();

    // a file of this computer is there already
    p.open(&[gio::File::for_path(&s.film).uri().to_string()]);
    w.show_player();
    until("the film plays", || p.position.get() > 0.5);
    assert!(!enabled());

    let url = "https://www.youtube.com/watch?v=1";
    p.open(&[url.into()]);
    until("the online video", || p.position.get() > 0.5 && p.now.borrow().uri == url);
    assert!(enabled());
    // no Downloads
    ctrl_s();
    until("it says so", || says(w.window.upcast_ref(), "SplashOS Downloads does not answer."));

    let calls: Rc<RefCell<Vec<(String, Vec<String>)>>> = Rc::default();
    let kinds: Rc<RefCell<Vec<&str>>> = Rc::new(RefCell::new(vec!["video", "audio", "page"]));
    let refuses = Rc::new(Cell::new(false));
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(XML).unwrap();
    let (c, k, no, to) = (calls.clone(), kinds.clone(), refuses.clone(), folder.clone());
    bus.register_object(save::PATH, &node.lookup_interface(save::IFACE).unwrap())
        .method_call(move |_, _, _, _, method, args, call| {
            c.borrow_mut().push((method.into(), args.iter().filter_map(|a| a.get::<String>()).collect()));
            match method {
                "Detect" => {
                    let all: Vec<(String, String, String)> = k.borrow().iter().map(|k| (k.to_string(), k.to_string(), if *k == "audio" { "m4a" } else { "mp4" }.to_string())).collect();
                    // (as yt-dlp: not at once)
                    glib::timeout_add_local_once(Duration::from_millis(300), move || call.return_value(Some(&(all,).to_variant())));
                }
                "Plan" => call.return_value(Some(&(to.to_str().unwrap(), false).to_variant())),
                "Fetch" if no.get() => call.return_dbus_error("com.splashos.Downloads1.Error.Failed", "The disk is full"),
                "Fetch" => call.return_value(Some(&("7",).to_variant())),
                _ => call.return_value(None),
            }
        })
        .build()
        .unwrap();
    let there = Rc::new(Cell::new(false));
    let t = there.clone();
    gio::bus_own_name_on_connection(&bus, save::NAME, gio::BusNameOwnerFlags::NONE, move |_, _| t.set(true), |_, _| {});
    until("Downloads is there", || there.get());
    let count = |m: &str| calls.borrow().iter().filter(|c| c.0 == m).count();
    let last = |m: &str| calls.borrow().iter().rev().find(|c| c.0 == m).unwrap().1.clone();
    let path = |name: &str| folder.join(name).display().to_string();

    // pressed twice: one download
    ctrl_s();
    ctrl_s();
    until("it is handed over", || says(w.window.upcast_ref(), "Downloading “Online &amp; Video.mp4”"));
    settle(500);
    assert_eq!((count("Detect"), count("Fetch")), (1, 1));
    assert_eq!(last("Plan"), [url, url, "Online & Video.mp4", ""]);
    assert_eq!(last("Fetch"), [url, "video", &path("Online & Video.mp4")]);
    shot(&w.window, "saving");
    assert!(click(w.window.upcast_ref(), "Show"));
    until("Downloads is shown", || count("Show") == 1);

    // the name is taken; and it says no
    std::fs::write(folder.join("Online & Video.mp4"), "").unwrap();
    refuses.set(true);
    ctrl_s();
    until("why not", || says(w.window.upcast_ref(), "The disk is full"));
    assert_eq!(last("Fetch")[2], path("Online & Video (2).mp4"));

    // only the page around it can be saved: nothing is
    kinds.replace(vec!["page"]);
    ctrl_s();
    until("it says so", || says(w.window.upcast_ref(), "This cannot be saved."));
    assert_eq!(count("Fetch"), 2);

    println!("save: ok");
    w.window.close();
    s.end();
}
