//! The real window under Xvfb, playing small files ffmpeg makes.

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use splash_media::{gui, history::{History, Kind}, lists, playlists::{self, Entry}, library, mpris, prefs, ui, web};
use std::cell::RefCell;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn settle(ms: u64) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn until(why: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "never: {why}");
        settle(20);
    }
}

/// Whether a label in `w` says this.
fn says(w: &gtk::Widget, text: &str) -> bool {
    let mut c = w.first_child();
    while let Some(x) = c {
        if x.is_visible() && (x.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == text) || says(&x, text)) {
            return true;
        }
        c = x.next_sibling();
    }
    false
}

fn album_says(m: &splash_media::home::Home) -> String {
    m.cards(&m.music, 1)[0].says()
}

/// Presses the button with this label.
fn click(w: &gtk::Widget, text: &str) -> bool {
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(b) = x.downcast_ref::<gtk::Button>().filter(|b| b.label().is_some_and(|l| l.replace('_', "") == text) || says(&x, text)) {
            b.emit_clicked();
            return true;
        }
        if click(&x, text) {
            return true;
        }
        c = x.next_sibling();
    }
    false
}

fn shot(w: &impl IsA<gtk::Widget>, name: &str) {
    if let Some(dir) = std::env::var_os("SPLASH_SHOTS") {
        settle(400);
        until("a picture of the window", || ui::screenshot(w, &Path::new(&dir).join(format!("{name}.png"))));
    }
}

/// Warnings and criticals from GTK fail the test.
fn strict() {
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Critical | glib::LogLevel::Warning) {
            let msg = fields.iter().find(|f| f.key() == "MESSAGE").and_then(|f| f.value_str()).unwrap_or("").to_string();
            if !["portal", "Vulkan", "EGL", "a11y", "accessib", "dconf", "AdwClamp"].iter().any(|s| msg.contains(s)) {
                eprintln!("GTK complained: {msg}");
                std::process::abort();
            }
        }
        glib::LogWriterOutput::Handled
    });
}

fn ffmpeg(args: &str, out: &Path) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let ok = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y"]).args(args.split_whitespace()).arg(out).status().unwrap().success();
    assert!(ok, "ffmpeg {args}");
}

/// Serves one file for as long as the test runs.
fn serve(file: &Path) -> u16 {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let body = std::fs::read(file).unwrap();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut b = [0; 4096];
            let _ = s.read(&mut b);
            let _ = write!(s, "HTTP/1.0 200 OK\r\nContent-Type: video/x-matroska\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
    });
    port
}

const ACCOUNTS: &str = r#"<node><interface name="com.splashos.Accounts1"><method name="ListAccounts"><arg type="as" direction="out"/></method><method name="GetSession"><arg type="s" direction="in"/><arg type="s" direction="out"/></method><method name="RenewSession"><arg type="s" direction="in"/><arg type="s" direction="in"/></method></interface></node>"#;

/// YouTube, signed in: renews the session with every page, and writes down
/// what it is asked to change.
const CURL: &str = r##"#!/bin/sh
for a; do
  case $last in
    --cookie) jar=$a ;; --cookie-jar) new=$a ;; --data-binary) body=${a#@} ;;
    --header) case $a in @*) head=${a#@} ;; esac ;;
  esac
  last=$a
done
listed() { echo '{"playlistVideoRenderer":{"videoId":"abcdefghi_'$1'","setVideoId":"S'$1'","title":{"simpleText":"Video '$1'"},"shortBylineText":{"simpleText":"Somebody"},"lengthText":{"simpleText":"1:0'$1'"}}}'; }
found() { echo '{"videoRenderer":{"videoId":"abcdef'$1'","title":{"simpleText":"Found '$1'"},"ownerText":{"runs":[{"text":"Chan","navigationEndpoint":{"browseEndpoint":{"browseId":"UCchan"}}}]},"lengthText":{"simpleText":"2:0'${1#????}'"},"shortViewCountText":{"simpleText":"2.5M views"},"publishedTimeText":{"simpleText":"1 year ago"},"channelThumbnailSupportedRenderers":{"thumbnails":[{"url":"https://yt3.test/a.jpg"}]}}}'; }
more() { echo '{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"'$1'"}}}}'; }
many() { for i in $(seq $1 $2); do printf '%s,' "$(found $i)"; done; }
# without an account
case "$jar$last" in https://www.youtube.com/youtubei/v1/*)
  b=$(cat); echo "public $b" >> "$HOME/calls"
  case $b in
    *--exec*) exit 22 ;;
    *'"continuation":"P2"'*) echo '{"onResponseReceivedCommands":[{"continuationItems":['"$(many 10025 10048) $(more P3)"']}]}' ;;
    *'"continuation":"P3"'*) echo '{"onResponseReceivedCommands":[{"continuationItems":['"$(found 10049)"']}]}' ;;
    *EgIQAg*) echo '{"contents":[{"channelRenderer":{"channelId":"UCchan","title":{"simpleText":"Chan"},"videoCountText":{"simpleText":"1.2M subscribers"}}}]}' ;;
    *UCchan*) echo '{"metadata":{"channelMetadataRenderer":{"title":"The Channel"}},"header":{"metadataRows":[{"text":{"content":"1.2M subscribers"}}]},"contents":[{"tabRenderer":{"title":"Videos","selected":true,"content":['"$(found 10001)"']}},{"tabRenderer":{"title":"Playlists"}}'"$(case $b in *'"query":"in it"'*) echo ",$(found 10007)" ;; esac)"']}' ;;
    *VLPLpublic*) echo '{"header":{"pageTitle":"Public"},"contents":{"playlistVideoListRenderer":['"$(listed 1)"']}}' ;;
    *'"query"'*) echo '{"contents":['"$(many 10001 10024) $(more P2)"']}' ;;
  esac
  exit 0 ;;
esac
grep -q SAPISID "$jar" || exit 22
cp "$jar" "$new"; echo "# renewed" >> "$new"
page() { echo '<script>ytcfg.set({"SESSION_INDEX":"0","INNERTUBE_CLIENT_VERSION":"2.1"});var ytInitialData = '"$1"';</script>'; }
video() { echo '{"lockupViewModel":{"contentId":"abcdefghijk","metadata":{"lockupMetadataViewModel":{"title":{"content":"'"$1"'"}}}}}'; }
case $last in
  https://www.youtube.com/) page '{"contents":['"$(video "For You")"']}' ;;
  */feed/subscriptions) page '{"contents":['"$(video "From a Friend")"']}' ;;
  */feed/playlists) page '{"contents":[{"lockupViewModel":{"contentId":"PLone","contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST","metadata":{"lockupMetadataViewModel":{"title":{"content":"My Mix"}}}}}]}' ;;
  */playlist\?list=PLone) page '{"contents":{"playlistVideoListRenderer":{"contents":['"$(listed 1),$(listed 2)"',{"continuationItemRenderer":{"continuationCommand":{"token":"MORE"}}}]}}}' ;;
  */youtubei/v1/*)
    grep -q '^Authorization: SAPISIDHASH [0-9]*_[0-9a-f]*$' "$head" || exit 22
    method=${last#*/v1/}; method=${method%\?*}
    echo "$method $(cat "$body")" >> "$HOME/calls"
    case $method in
      browse) echo '{"x":{"continuationItems":['"$(listed 3)"']}}' ;;
      playlist/get_add_to_playlist) echo '{"contents":[{"playlistAddToOptionRenderer":{"playlistId":"PLone","title":{"simpleText":"My Mix"}}}]}' ;;
      playlist/create) echo '{"playlistId":"PLnew"}' ;;
      *) echo '{"status":"STATUS_SUCCEEDED"}' ;;
    esac ;;
  *) exit 6 ;;
esac
"##;

fn main() {
    strict();
    // a failure ends the test at once: mpv's threads would keep it alive
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        hook(i);
        std::process::exit(101);
    }));
    let home = std::env::temp_dir().join(format!("splash-media-home-{}", std::process::id()));
    // YouTube's thumbnails: WebP, called something else
    let thumb = home.join("thumb.jpg");
    ffmpeg("-f lavfi -i testsrc2=s=360x202:d=1 -frames:v 1 -c:v libwebp -f webp", &thumb);
    assert!(std::fs::read(&thumb).unwrap().starts_with(b"RIFF"));
    assert_eq!(library::readable(&thumb).as_ref(), Some(&thumb));
    assert_eq!(gdk::Texture::from_filename(&thumb).unwrap().width(), 360);
    std::fs::write(&thumb, "<html>").unwrap();
    assert!(library::readable(&thumb).is_none() && !thumb.exists());
    let (videos, music) = (home.join("Videos"), home.join("Music"));
    std::fs::create_dir_all(&videos).unwrap();
    std::fs::write(home.join("s.srt"), "1\n00:00:00,000 --> 00:01:30,000\nHello from the subtitles\n").unwrap();
    std::fs::write(home.join("c.txt"), ";FFMETADATA1\ntitle=The Test Film\n[CHAPTER]\nTIMEBASE=1/1\nSTART=0\nEND=30\ntitle=Begin_ning\n[CHAPTER]\nTIMEBASE=1/1\nSTART=30\nEND=90\ntitle=Middle\n").unwrap();
    let h = home.display().to_string();
    let film = videos.join("film_one.mkv");
    ffmpeg(&format!("-f lavfi -i testsrc2=s=640x360:r=25:d=90 -f lavfi -i sine=440:d=90 -f lavfi -i sine=880:d=90 -i {h}/s.srt -i {h}/c.txt -map 0 -map 1 -map 2 -map 3 -map_metadata 4 -map_chapters 4 -c:v mpeg4 -q:v 8 -c:a flac -c:s srt -disposition:s:0 0 -metadata:s:a:0 language=eng -metadata:s:a:1 language=nld -metadata:s:s:0 language=eng"), &film);
    ffmpeg("-f lavfi -i mandelbrot=s=640x360:r=25 -t 5 -c:v mpeg4", &videos.join("Trip/day 2.mkv"));
    ffmpeg("-f lavfi -i sine=300:d=70 -metadata title=Song -metadata artist=Singer", &music.join("Band/Record/01 song.flac"));
    ffmpeg("-f lavfi -i sine=500:d=70 -metadata title=Other -metadata artist=Singer", &music.join("Band/Record/02 other.flac"));
    ffmpeg("-f lavfi -i gradients=s=300x300:d=1 -frames:v 1 -update 1", &music.join("Band/Record/cover.jpg"));
    // pictures: one that is held upright by EXIF, one GTK does not know, one that moves, one that is none
    let shots = home.join("Pictures");
    ffmpeg("-f lavfi -i testsrc2=s=600x400:d=1 -frames:v 1 -update 1", &shots.join("Trip/a 1.jpg"));
    let mut jpeg = std::fs::read(shots.join("Trip/a 1.jpg")).unwrap();
    jpeg.splice(2..2, *b"\xff\xe1\x00\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
    std::fs::write(shots.join("Trip/a 1.jpg"), jpeg).unwrap();
    ffmpeg("-f lavfi -i mandelbrot=s=1600x1000 -frames:v 1 -update 1", &shots.join("Trip/a 2.png"));
    ffmpeg("-f lavfi -i testsrc=s=320x240:r=10:d=1", &shots.join("Trip/a 3.gif"));
    ffmpeg("-f lavfi -i gradients=s=1200x800:d=1 -frames:v 1 -c:v libwebp", &shots.join("Trip/a 10.webp"));
    std::fs::write(shots.join("Trip/b.jpg"), "no picture").unwrap();
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::write(home.join(".config/user-dirs.dirs"), "XDG_VIDEOS_DIR=\"$HOME/Videos\"\nXDG_MUSIC_DIR=\"$HOME/Music\"\nXDG_PICTURES_DIR=\"$HOME/Pictures\"\n").unwrap();
    // the default browser
    std::fs::create_dir_all(home.join(".data/applications")).unwrap();
    std::fs::write(home.join(".data/applications/firefox-test.desktop"), "[Desktop Entry]\nType=Application\nName=Firefox\nExec=true %u\nMimeType=x-scheme-handler/https;\n").unwrap();
    std::fs::write(home.join(".config/mimeapps.list"), "[Default Applications]\nx-scheme-handler/https=firefox-test.desktop\n").unwrap();
    for (k, v) in [("HOME", ""), ("XDG_CONFIG_HOME", ".config"), ("XDG_CACHE_HOME", ".cache"), ("XDG_DATA_HOME", ".data")] {
        std::env::set_var(k, home.join(v));
    }
    adw::init().expect("a display");
    let app = adw::Application::builder().application_id("com.splashos.Media.Test").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_startup(gui::startup);
    app.register(gio::Cancellable::NONE).unwrap();

    // a yt-dlp that knows one video
    let port = serve(&film);
    std::fs::write(home.join("s.vtt"), "WEBVTT\n\n00:00:00.000 --> 00:01:30.000\nFrom the page\n").unwrap();
    let subtitles = serve(&home.join("s.vtt"));
    let asked: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let a = asked.clone();
    let ask: web::Ask = Rc::new(move |args, reply| {
        a.borrow_mut().push(args.iter().map(|s| s.to_string()).collect());
        let last = args.last().unwrap().to_string();
        // YouTube wants to know who it is
        if last.ends_with("v=3") && args[0] != "--cookies-from-browser" {
            glib::timeout_add_local_once(Duration::from_millis(100), move || reply(Err("Sign in to confirm you’re not a bot. Use --cookies-from-browser".into())));
            return None;
        }
        let answer = if last.starts_with("ytsearch24:") {
            Ok(r#"{"entries":[{"url":"https://www.youtube.com/watch?v=1","title":"Online & Video","channel":"Somebody","duration":90},{"url":"https://www.youtube.com/watch?v=2","title":"Gone","channel":"Nobody","duration":61}]}"#.to_string())
        } else if last.ends_with("v=1") || last.ends_with("v=3") {
            Ok(format!(r#"{{"title":"Online & Video","url":"http://127.0.0.1:{port}/x.mkv","channel":"Somebody","channel_id":"UCchan","chapters":[{{"start_time":0,"title":"One"}},{{"start_time":20,"title":"Two"}},{{"start_time":60,"title":"Three"}}],"subtitles":{{"de":[{{"ext":"vtt","url":"http://127.0.0.1:{subtitles}/s.vtt","name":"German"}}]}},"automatic_captions":{{"en-orig":[{{"ext":"vtt","url":"http://127.0.0.1:{subtitles}/s.vtt","name":"English"}}],"af":[{{"ext":"vtt","url":"http://127.0.0.1:{subtitles}/s.vtt"}}]}}}}"#))
        } else {
            Err("Video unavailable".to_string())
        };
        glib::timeout_add_local_once(Duration::from_millis(100), move || reply(answer.map(String::into_bytes)));
        None
    });
    let history = home.join(".data/splash-media/history.json");
    let make = || {
        let w = gui::Window::new(&app, prefs::read(&prefs::path()), History::open(history.clone()), ask.clone(), &[("ao", "null")]).unwrap();
        w.window.present();
        w
    };
    let w = make();
    let (p, m) = (w.player.clone(), w.home.clone());
    let page = || w.pages.visible_child_name().unwrap().to_string();
    let has_class = |c: &str| w.player.controls.child().and_then(|c| c.first_child()).is_some_and(|b| b.has_css_class(c));

    // the media centre
    until("the files are found", || m.videos.n_items() == 2 && m.music.n_items() == 1 && m.images.n_items() == 5);
    assert_eq!(page(), "home");
    let titles = |s: &gio::ListStore| m.cards(s, 99).iter().map(|c| c.title.clone()).collect::<Vec<_>>();
    assert!(titles(&m.videos).contains(&"film one".to_string()) && titles(&m.music) == ["Record"]);
    assert!(library::picture(&film, false).is_some_and(|p| p.exists()));
    settle(1200);
    shot(&w.window, "home");
    m.stack.set_visible_child_name("gallery");
    settle(600);
    shot(&w.window, "videos");

    // pictures
    m.gallery_buttons[2].set_active(true);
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
    m.stack.set_visible_child_name("home");
    until("continue watching", || says(m.start.upcast_ref(), "Continue Watching") && says(m.start.upcast_ref(), "Recently Viewed"));
    settle(700);
    shot(&w.window, "continue");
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
    until("its cover", || p.cover.paintable().is_some() && p.now.borrow().picture.ends_with("cover.jpg"));
    assert!(p.music.is_visible());
    shot(&w.window, "music");
    p.page.set_show_sidebar(false);

    // an album
    w.show_home();
    m.stack.set_visible_child_name("gallery");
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
    m.gallery_buttons[3].set_active(true);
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

    // signed in, in Settings: YouTube's recommendations
    w.show_home();
    assert!(!m.feeds.is_visible());
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("curl"), CURL).unwrap();
    std::fs::set_permissions(bin.join("curl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
    // the accounts service: None is signed out
    let session: Rc<RefCell<Option<String>>> = Rc::default();
    let allowed = Rc::new(std::cell::Cell::new(false));
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(ACCOUNTS).unwrap();
    let (s, ok) = (session.clone(), allowed.clone());
    bus.register_object("/com/splashos/Accounts", &node.lookup_interface("com.splashos.Accounts1").unwrap())
        .method_call(move |_, _, _, _, method, args, call| match method {
            "ListAccounts" => call.return_value(Some(&(s.borrow().iter().map(|_| "youtube").collect::<Vec<_>>(),).to_variant())),
            _ if !ok.get() => call.return_dbus_error("com.splashos.Accounts.Error.Denied", "no"),
            "GetSession" => call.return_value(Some(&(s.borrow().clone().unwrap(),).to_variant())),
            _ => {
                s.replace(args.child_value(1).get());
                call.return_value(None)
            }
        })
        .build()
        .unwrap();
    let _name = gio::bus_own_name_on_connection(&bus, "com.splashos.Accounts", gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});
    session.replace(Some(".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n".into()));
    m.stack.set_visible_child_name("online");
    // the user does not let it
    m.read_feeds();
    let status = || m.web_pages.visible_child_name().unwrap().to_string();
    until("refused", || m.feeds.is_visible() && status() == "status");
    assert_eq!(m.found.n_items(), 0);
    // then does, and presses the button again
    allowed.set(true);
    m.feed_buttons[0].emit_clicked();
    until("recommendations", || titles(&m.found) == ["For You"]);
    until("the session is renewed", || session.borrow().as_ref().is_some_and(|s| s.matches("# renewed").count() == 3));
    let runtime = glib::user_runtime_dir();
    until("no cookies are left", || !std::fs::read_dir(&runtime).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with(&format!("splash-media-{}-", std::process::id()))));
    settle(300);
    shot(&w.window, "recommended");
    m.feed_buttons[1].emit_clicked();
    assert_eq!(titles(&m.found), ["From a Friend"]);
    // their playlists there
    m.feed_buttons[2].emit_clicked();
    assert_eq!(titles(&m.found), ["My Mix"]);
    settle(300);
    shot(&w.window, "online-playlists");
    w.open_card(&m.cards(&m.found, 9)[0]);
    until("all of it, in two parts", || names() == ["Video 1", "Video 2", "Video 3"]);
    let calls = |what: &str| std::fs::read_to_string(home.join("calls")).unwrap_or_default().lines().any(|l| what.split('|').all(|w| l.contains(w)));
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
    m.stack.set_visible_child_name("home");
    settle(300);
    shot(&w.window, "signed-in");

    // YouTube
    m.stack.set_visible_child_name("online");
    m.look_for("--exec x");
    until("results", || m.found.n_items() == 2);
    assert_eq!(asked.borrow().last().unwrap()[2..], ["--".to_string(), "ytsearch24:--exec x".to_string()]);
    shot(&w.window, "youtube");
    let found = m.cards(&m.found, 9);
    assert!(m.feed_buttons.iter().all(|b| !b.is_active()));
    // YouTube itself answers: with more when the end is in sight
    m.look_for("cats");
    until("the first part", || m.found.n_items() == 24);
    let c = m.cards(&m.found, 1).remove(0);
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
    let list = scroller(&m.web_pages.visible_child().unwrap()).unwrap().vadjustment();
    for n in [48, 49] {
        until("the next part", || {
            list.set_value(list.upper());
            m.found.n_items() == n
        });
    }
    settle(300);
    shot(&w.window, "more-results");
    m.filters.kinds[2].set_active(true);
    until("channels only", || titles(&m.found) == ["Chan"]);
    settle(300);
    shot(&w.window, "channels");
    m.filters.kinds[1].set_active(true);
    m.filters.rows[0].set_selected(2);
    m.filters.rows[2].set_selected(2);
    until("the filters", || calls("public|\"params\":\"CAMSBAgDEAE=\""));
    until("filtered", || m.found.n_items() == 24);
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
        !m.feeds.is_visible() && m.found.n_items() == 0
    });
    w.open_card(&splash_media::home::Card::list(&public));
    until("a playlist without an account", || names() == ["Video 1"]);
    w.nav.pop_to_tag("home");
    w.play(&found[0]);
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
    p.poke();
    shot(&w.window, "chapters");
    assert!(w.window.lookup_action("channel").unwrap().is_enabled());
    gtk::prelude::WidgetExt::activate_action(&w.window, "win.channel", None).unwrap();
    until("its channel", || page() == "home" && w.nav.visible_page().is_some_and(|p| p.title() == "The Channel"));
    w.nav.pop_to_tag("home");
    // with the cookies of the default browser, and only after it was asked for
    let last = |n: usize| asked.borrow().iter().rev().nth(n).unwrap().clone();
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
            m.feeds.is_visible() && !m.feed_buttons[0].is_active() && says(m.start.upcast_ref(), "For You") || { m.show_feed(0); titles(&m.found) == ["For You"] }
        });
        println!("gui: the browser's session ok");
    }
    // one that is gone: said, and back
    w.play(&found[1]);
    until("back at home", || page() == "home" && !p.playing_something());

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

    // narrow
    w.window.set_default_size(360, 600);
    settle(600);
    shot(&w.window, "narrow");
    w.home.stack.set_visible_child_name("online");
    w.home.look_for("cats");
    until("results in a narrow window", || w.home.found.n_items() >= 24);
    settle(400);
    assert!(w.window.width() <= 360, "{} wide", w.window.width());
    shot(&w.window, "narrow-online");
    w.window.close();
    drop(w);
    settle(300);
    let _ = std::fs::remove_dir_all(home);
    println!("gui: all passed");
}
