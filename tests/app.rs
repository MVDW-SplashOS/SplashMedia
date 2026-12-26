//! The program itself, as the desktop starts it: a second process, asked
//! over D-Bus. Its videos have no sound.

mod common;
use common::*;

const BUS: &str = "org.freedesktop.DBus.Properties";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const ROOT: &str = "org.mpris.MediaPlayer2";

fn find(all: &glib::Variant, key: &str) -> Option<glib::Variant> {
    all.get::<std::collections::HashMap<String, glib::Variant>>()?.remove(key)
}

fn of(all: &glib::Variant, key: &str) -> glib::Variant {
    find(all, key).unwrap()
}

fn main() {
    let s = stage();
    let run = s.home.join("run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    // a yt-dlp of its own, which SplashOS Downloads keeps
    let dlp = s.home.join(".data/splash-downloads/yt-dlp");
    std::fs::create_dir_all(dlp.parent().unwrap()).unwrap();
    std::fs::write(&dlp, "#!/bin/sh\ncase \"$*\" in *slow*) exec sleep 20 ;; esac\necho 'ERROR: [youtube] x: Video unavailable' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&dlp, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let trip = s.home.join("Videos/Trip/day 2.mkv");
    ffmpeg("-f lavfi -i testsrc2=s=320x180:r=10:d=80 -c:v mpeg4", &s.home.join("Videos/Trip/day 3.mkv"));
    let (one, two) = (gio::File::for_path(&trip).uri().to_string(), gio::File::for_path(s.home.join("Videos/Trip/day 3.mkv")).uri().to_string());

    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    // Settings, which is asked to open a page
    let asked: Rc<RefCell<Vec<String>>> = Rc::default();
    let node = gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.freedesktop.Application"><method name="ActivateAction"><arg type="s" direction="in"/><arg type="av" direction="in"/><arg type="a{sv}" direction="in"/></method></interface></node>"#).unwrap();
    let a = asked.clone();
    bus.register_object("/com/splashos/Settings", &node.lookup_interface("org.freedesktop.Application").unwrap())
        .method_call(move |_, _, _, _, _, args, call| {
            a.borrow_mut().push(args.print(false).to_string());
            call.return_value(None);
        })
        .build()
        .unwrap();
    let settings = gio::bus_own_name_on_connection(&bus, "com.splashos.Settings", gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});

    let start = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_splash-media")).args(args).env("XDG_RUNTIME_DIR", &run).env("ALSA_CONFIG_PATH", "/dev/null").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::fs::File::create(s.home.join("said")).unwrap()).spawn().unwrap();
    let ask = |name: &str, path: &str, iface: &str, method: &str, args: Option<glib::Variant>| {
        let got: Rc<RefCell<Option<Result<glib::Variant, glib::Error>>>> = Rc::default();
        let g = got.clone();
        bus.call(Some(name), path, iface, method, args.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 5000, gio::Cancellable::NONE, move |r| {
            g.replace(Some(r));
        });
        until("an answer", || got.borrow().is_some());
        got.take().unwrap()
    };
    let media = |iface: &str, method: &str, args: Option<glib::Variant>| ask("org.mpris.MediaPlayer2.splashmedia", "/org/mpris/MediaPlayer2", iface, method, args);
    let get = |iface: &str, name: &str| media(BUS, "Get", Some((iface, name).to_variant())).unwrap().child_value(0).as_variant().unwrap();
    let set = |name: &str, v: f64| media(BUS, "Set", Some((PLAYER, name, v.to_variant()).to_variant()));
    let status = || get(PLAYER, "PlaybackStatus").get::<String>().unwrap();
    let there = || media(BUS, "Get", Some((ROOT, "Identity").to_variant())).is_ok();
    let at = || get(PLAYER, "Position").get::<i64>().unwrap() as f64 / 1e6;
    let title = || find(&get(PLAYER, "Metadata"), "xesam:title").and_then(|t| t.get::<String>()).unwrap_or_default();
    let act = |path: &str, name: &str| ask("com.splashos.Media", path, "org.gtk.Actions", "Activate", Some((name, Vec::<glib::Variant>::new(), std::collections::HashMap::<String, glib::Variant>::new()).to_variant())).unwrap();
    let window = "/com/splashos/Media/window/1";

    // without anything: the media centre
    let mut app = start(&[]);
    until("it is on the bus", there);
    // what it says it can do
    let all = |iface: &str| media(BUS, "GetAll", Some((iface,).to_variant())).unwrap().child_value(0);
    let root = all(ROOT);
    assert_eq!(of(&root, "DesktopEntry").str(), Some("com.splashos.Media"));
    assert!(of(&root, "CanQuit").get() == Some(true) && of(&root, "HasTrackList").get() == Some(false));
    assert!(of(&root, "SupportedUriSchemes").get::<Vec<String>>().unwrap().contains(&"https".to_string()));
    let p = all(PLAYER);
    assert_eq!((of(&p, "MinimumRate").get::<f64>(), of(&p, "MaximumRate").get::<f64>()), (Some(0.25), Some(4.0)));
    assert_eq!(status(), "Stopped");
    // a page of Settings
    act(window, "settings");
    until("Settings", || asked.borrow().last().is_some_and(|a| a.contains("app/com.splashos.Media")));
    act(window, "accounts");
    until("its accounts", || asked.borrow().last().is_some_and(|a| a.contains("accounts")));
    // which are not always there
    gio::bus_unown_name(settings);
    settle(200);
    act(window, "accounts");
    act("/com/splashos/Media", "about");
    media(ROOT, "Raise", None).unwrap();

    // two files, from the first process and one more
    let two_files = start(&["file:///nowhere.mkv"]).wait().unwrap();
    assert!(two_files.success());
    until("no such file", || status() == "Stopped");
    assert!(start(&[&one, &two]).wait().unwrap().success());
    until("it plays", || status() == "Playing" && at() > 0.2);
    let playing = title();
    media(PLAYER, "Next", None).unwrap();
    until("the next", || title() != playing);
    media(PLAYER, "Previous", None).unwrap();
    until("the one before", || title() == playing);
    media(PLAYER, "OpenUri", Some((&two,).to_variant())).unwrap();
    until("another", || title() == "day 3" && at() > 0.2);
    // a still of it, for the media card of the shell
    until("its picture", || find(&get(PLAYER, "Metadata"), "mpris:artUrl").and_then(|u| u.get::<String>()).and_then(|u| gio::File::for_uri(&u).path()).is_some_and(|f| std::fs::read(f).is_ok_and(|b| b.starts_with(&[0xff, 0xd8]))));
    media(PLAYER, "OpenUri", Some(("av://lavfi:testsrc",).to_variant())).unwrap();
    media(PLAYER, "PlayPause", None).unwrap();
    until("it waits", || status() == "Paused");
    let track = glib::variant::ObjectPath::try_from("/org/mpris/MediaPlayer2/Track".to_string()).unwrap();
    media(PLAYER, "SetPosition", Some((track.clone(), 20_000_000i64).to_variant())).unwrap();
    until("sought", || (19.0..22.0).contains(&at()));
    media(PLAYER, "SetPosition", Some((track, 9_000_000_000i64).to_variant())).unwrap();
    media(PLAYER, "Play", None).unwrap();
    until("it goes on", || status() == "Playing" && title() == "day 3" && at() < 70.0);
    media(PLAYER, "Pause", None).unwrap();
    set("Volume", 0.5).unwrap();
    until("half", || (get(PLAYER, "Volume").get::<f64>().unwrap() - 0.5).abs() < 0.01);
    set("Rate", 9.0).unwrap();
    until("no faster than it can", || get(PLAYER, "Rate").get::<f64>() == Some(4.0));
    assert!(set("Rate", 0.0).is_err());

    // Settings writes: it listens
    std::fs::create_dir_all(prefs::path().parent().unwrap()).unwrap();
    std::fs::write(prefs::path(), "{\"resume\": false, \"speed\": 1}").unwrap();
    settle(1500);

    // a page that is gone: said, and nothing plays
    media(PLAYER, "OpenUri", Some(("https://www.youtube.com/watch?v=abcdefghi_1",).to_variant())).unwrap();
    until("the page is gone", || status() == "Stopped");
    media(PLAYER, "OpenUri", Some((&two,).to_variant())).unwrap();
    until("again", || status() == "Playing");
    media(PLAYER, "Stop", None).unwrap();
    until("it stops", || status() == "Stopped");
    // somebody does not wait for a slow page
    media(PLAYER, "OpenUri", Some(("https://www.youtube.com/watch?v=slow_video1",).to_variant())).unwrap();
    until("it looks", || status() == "Playing");
    media(PLAYER, "Stop", None).unwrap();
    until("not any longer", || status() == "Stopped");
    // quit from the media card
    let _ = media(ROOT, "Quit", None);
    let ended = |app: &mut std::process::Child| {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(s) = app.try_wait().unwrap() {
                return s;
            }
            assert!(Instant::now() < end, "it does not end");
            settle(50);
        }
    };
    assert!(ended(&mut app).success());

    std::fs::write(prefs::path(), "{}").unwrap();
    // the session ends: it remembers where the video was
    let mut app = start(&[&two]);
    until("it plays", || there() && status() == "Playing" && at() > 1.0);
    media(PLAYER, "SetPosition", Some((glib::variant::ObjectPath::try_from("/a".to_string()).unwrap(), 25_000_000i64).to_variant())).unwrap();
    until("sought", || at() > 24.0);
    // SAFETY: a signal to our own child
    unsafe { libc::kill(app.id() as i32, 15) };
    assert!(ended(&mut app).success());
    assert!(History::open(s.history.clone()).unfinished().iter().any(|e| e.uri == two && e.position > 20.0), "{:?}", History::open(s.history.clone()).unfinished());
    // a search opens a film at a moment, wherever it was left: the first
    // process, and one more
    let two_path = s.home.join("Videos/Trip/day 3.mkv").display().to_string();
    let mut app = start(&["--at=50", &two_path]);
    until("from there", || there() && status() == "Playing" && (50.0..60.0).contains(&at()));
    assert!(start(&["--at=10.5", &two_path]).wait().unwrap().success());
    until("from another moment", || status() == "Playing" && (10.5..20.0).contains(&at()));
    let _ = media(ROOT, "Quit", None);
    assert!(ended(&mut app).success());
    s.end();
    println!("app: all passed");
}
