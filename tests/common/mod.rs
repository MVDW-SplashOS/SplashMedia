//! What the tests of the window share: a home with small files ffmpeg makes,
//! a yt-dlp and a YouTube that are made up, and looking at widgets.
#![allow(dead_code, unused_imports)]

pub use adw::prelude::*;
pub use gtk::{gdk, gio, glib};
pub use splash_media::{account, channel, gui, history::{self, History, Kind}, home::{self, Card, Source, Spot, What}, image, library, lists, mpris, mpv, player, playlists::{self, Entry, Place, Playlist}, prefs, sponsor, ui, viewer, web, youtube};
pub use std::cell::{Cell, RefCell};
pub use std::path::{Path, PathBuf};
pub use std::process::Command;
pub use std::rc::Rc;
pub use std::time::{Duration, Instant};

pub fn settle(ms: u64) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[track_caller]
pub fn until(why: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "never: {why}");
        settle(20);
    }
}

/// Whether a label in `w` says this.
pub fn says(w: &gtk::Widget, text: &str) -> bool {
    let mut c = w.first_child();
    while let Some(x) = c {
        if x.is_visible() && (x.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == text) || says(&x, text)) {
            return true;
        }
        c = x.next_sibling();
    }
    false
}

/// Left edge and width of the pictures on the cards in sight.
pub fn covers(w: &gtk::Widget, page: &impl IsA<gtk::Widget>) -> Vec<(i32, i32)> {
    fn all(w: &gtk::Widget, page: &gtk::Widget, found: &mut Vec<(i32, i32)>) {
        let mut c = w.first_child();
        while let Some(x) = c {
            if x.is_mapped() && x.has_css_class("cover") && !x.has_css_class("round") {
                let b = x.compute_bounds(page).unwrap();
                found.push((b.x().round() as i32, b.width().round() as i32));
            }
            all(&x, page, found);
            c = x.next_sibling();
        }
    }
    let mut found = Vec::new();
    all(w, page.upcast_ref(), &mut found);
    found
}

pub fn album_says(m: &splash_media::home::Home) -> String {
    m.cards(&m.music, 1)[0].says()
}

/// Presses the button with this label.
pub fn click(w: &gtk::Widget, text: &str) -> bool {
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

/// Runs something slow on a thread while the window goes on.
pub fn aside<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let t = std::thread::spawn(f);
    until("the thread is done", || t.is_finished());
    t.join().unwrap()
}

/// Does what an input device would: tells the controllers of a widget.
pub fn touch<C: IsA<gtk::EventController> + IsA<glib::Object>>(w: &impl IsA<gtk::Widget>, signal: &str, args: &[&dyn ToValue]) -> usize {
    let all = w.observe_controllers();
    let all: Vec<C> = (0..all.n_items()).filter_map(|i| all.item(i).and_downcast::<C>()).collect();
    let args: Vec<glib::Value> = args.iter().map(|a| a.to_value()).collect();
    for c in &all {
        c.emit_by_name_with_values(signal, &args);
    }
    all.len()
}

pub fn press(w: &impl IsA<gtk::Widget>, key: gdk::Key, mods: gdk::ModifierType) -> bool {
    let all = w.observe_controllers();
    (0..all.n_items()).filter_map(|i| all.item(i).and_downcast::<gtk::EventControllerKey>()).any(|c| c.emit_by_name::<bool>("key-pressed", &[&glib::translate::IntoGlib::into_glib(key), &0u32, &mods]))
}

/// Everything of a type below a widget.
pub fn every<T: IsA<gtk::Widget> + IsA<glib::Object>>(w: &impl IsA<gtk::Widget>) -> Vec<T> {
    let mut found = Vec::new();
    let mut c = w.as_ref().first_child();
    while let Some(x) = c {
        found.extend(x.downcast_ref::<T>().cloned());
        found.extend(every::<T>(&x));
        c = x.next_sibling();
    }
    found
}

/// The accounts service of Settings: None is signed out, and it may say no.
pub fn accounts(session: &Rc<RefCell<Option<String>>>, allowed: &Rc<Cell<bool>>) {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(ACCOUNTS).unwrap();
    let (own, ok) = (session.clone(), allowed.clone());
    bus.register_object("/com/splashos/Accounts", &node.lookup_interface("com.splashos.Accounts1").unwrap())
        .method_call(move |_, _, _, _, method, args, call| match method {
            "ListAccounts" => call.return_value(Some(&(own.borrow().iter().map(|_| "youtube").collect::<Vec<_>>(),).to_variant())),
            _ if !ok.get() => call.return_dbus_error("com.splashos.Accounts.Error.Denied", "no"),
            "GetSession" if own.borrow().as_ref().is_some_and(|s| s == "broken") => call.return_dbus_error("com.splashos.Accounts.Error.Failed", "no"),
            "RenewSession" if own.borrow().as_ref().is_some_and(|s| s.contains("kept")) => call.return_dbus_error("com.splashos.Accounts.Error.Failed", "no"),
            "GetSession" => call.return_value(Some(&(own.borrow().clone().unwrap(),).to_variant())),
            _ => {
                own.replace(args.child_value(1).get());
                call.return_value(None)
            }
        })
        .build()
        .unwrap();
    gio::bus_own_name_on_connection(&bus, "com.splashos.Accounts", gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});
}

pub fn shot(w: &impl IsA<gtk::Widget>, name: &str) {
    if let Some(dir) = std::env::var_os("SPLASH_SHOTS") {
        settle(400);
        until("a picture of the window", || ui::screenshot(w, &Path::new(&dir).join(format!("{name}.png"))));
    }
}

/// Warnings and criticals from GTK fail the test.
pub fn strict() {
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Critical | glib::LogLevel::Warning) {
            let msg = fields.iter().find(|f| f.key() == "MESSAGE").and_then(|f| f.value_str()).unwrap_or("").to_string();
            if !["portal", "Vulkan", "EGL", "a11y", "accessib", "dconf", "AdwClamp", "gdk_frame_timings_submitted", "Unable to register the application"].iter().any(|s| msg.contains(s)) {
                eprintln!("GTK complained: {msg}");
                std::process::abort();
            }
        }
        glib::LogWriterOutput::Handled
    });
}

pub fn ffmpeg(args: &str, out: &Path) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let ok = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y"]).args(args.split_whitespace()).arg(out).status().unwrap().success();
    assert!(ok, "ffmpeg {args}");
}

/// Serves one file for as long as the test runs.
pub fn serve(file: &Path) -> u16 {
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

pub const ACCOUNTS: &str = r#"<node><interface name="com.splashos.Accounts1"><method name="ListAccounts"><arg type="as" direction="out"/></method><method name="GetSession"><arg type="s" direction="in"/><arg type="s" direction="out"/></method><method name="RenewSession"><arg type="s" direction="in"/><arg type="s" direction="in"/></method></interface></node>"#;

/// YouTube, signed in: renews the session with every page, and writes down
/// what it is asked to change.
pub const CURL: &str = r##"#!/bin/sh
for a; do
  case $last in
    --output) out=$a ;;
    --cookie) jar=$a ;; --cookie-jar) new=$a ;; --data-binary) body=${a#@} ;;
    --header) case $a in @*) head=${a#@} ;; esac ;;
  esac
  last=$a
done
listed() { echo '{"playlistVideoRenderer":{"videoId":"abcdefghi_'$1'","setVideoId":"S'$1'","title":{"simpleText":"Video '$1'"},"shortBylineText":{"simpleText":"Somebody"},"lengthText":{"simpleText":"1:0'$1'"}}}'; }
found() { echo '{"videoRenderer":{"videoId":"abcdef'$1'","title":{"simpleText":"Found '$1'"},"thumbnail":{"thumbnails":[{"url":"https://yt3.test/t.jpg"}]},"ownerText":{"runs":[{"text":"Chan","navigationEndpoint":{"browseEndpoint":{"browseId":"UCchan"}}}]},"lengthText":{"simpleText":"2:0'${1#????}'"},"shortViewCountText":{"simpleText":"2.5M views"},"publishedTimeText":{"simpleText":"1 year ago"},"channelThumbnailSupportedRenderers":{"thumbnails":[{"url":"https://yt3.test/a.jpg"}]}}}'; }
chan() { echo '{"channelRenderer":{"channelId":"'$1'","title":{"simpleText":"'"$2"'"},"videoCountText":{"simpleText":"1.2M subscribers"}}}'; }
more() { echo '{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"'$1'"}}}}'; }
many() { for i in $(seq $1 $2); do printf '%s,' "$(found $i)"; done; }
# something is wrong: with everything, or with what has this in it
if [ -f "$HOME/fail" ]; then
  read -r code what < "$HOME/fail"
  case "$last $([ -z "$body" ] || cat "$body")" in *"$what"*)
    case $code in
      said:*) echo "${code#said:}" >&2; exit 22 ;;
      page) cat "$HOME/page"; exit 0 ;;
      gives:*) echo "${code#gives:}"; exit 0 ;;
      *) exit "$code" ;;
    esac ;;
  esac
fi
# pictures
case $last in https://yt3.test/*) cp "$HOME/Pictures/Trip/a 2.png" "$out"; exit ;; esac
# SponsorBlock: 20 to 30, an intro at once after it, and of another video
case $last in https://sponsor.ajay.app/api/skipSegments/*)
  echo "$last" >> "$HOME/calls"
  case $last in */fcf5\?*) echo '[{"videoID":"another","segments":[{"category":"sponsor","actionType":"skip","segment":[0,80]}]},{"videoID":"abcdefghi_9","segments":[{"category":"sponsor","actionType":"skip","segment":[22,30]},{"category":"intro","actionType":"skip","segment":[30.2,33]}]}]'; exit ;; esac
  exit 22 ;;
esac
# without an account
case "$jar$last" in https://www.youtube.com/youtubei/v1/*)
  b=$(cat); echo "public $b" >> "$HOME/calls"
  case $b in
    *--exec*) exit 22 ;;
    *'"continuation":"PP"'*) echo '{"onResponseReceivedActions":[{"continuationItems":[{"lockupViewModel":{"contentId":"abcdefghi_7","metadata":{"lockupMetadataViewModel":{"title":{"content":"Video 7"}}}}}]}]}' ;;
    *VLPLgone*) echo '{}' ;;
    *'"continuation":"P2"'*) echo '{"onResponseReceivedCommands":[{"continuationItems":['"$(many 10025 10048) $(more P3)"']}]}' ;;
    *'"continuation":"P3"'*) echo '{"onResponseReceivedCommands":[{"continuationItems":['"$(found 10049)"']}]}' ;;
    *EgIQAg*) echo '{"contents":[{"channelRenderer":{"channelId":"UCchan","title":{"simpleText":"Chan"},"videoCountText":{"simpleText":"1.2M subscribers"}}}]}' ;;
    *UCchan*) echo '{"metadata":{"channelMetadataRenderer":{"title":"The Channel"}},"header":{"metadataRows":[{"text":{"content":"1.2M subscribers"}}]},"contents":[{"tabRenderer":{"title":"Videos","selected":true,"content":['"$(found 10001)"']}},{"tabRenderer":{"title":"Playlists"}}'"$(case $b in *'"query":"in it"'*) echo ",$(found 10007)" ;; esac)"']}' ;;
    *VLPLpublic*) echo '{"header":{"pageTitle":"Public"},"contents":{"playlistVideoListRenderer":['"$(listed 1),$(more PP)"']}}' ;;
    *'"query"'*) echo '{"contents":['"$(many 10001 10024) $(more P2)"']}' ;;
  esac
  exit 0 ;;
esac
grep -q SAPISID "$jar" || exit 22
cp "$jar" "$new"; echo "# renewed" >> "$new"
page() { echo '<script>ytcfg.set({"SESSION_INDEX":"0","INNERTUBE_CLIENT_VERSION":"2.1","DATASYNC_ID":"'"$(cat "$HOME/ids" 2>/dev/null)"'"});var ytInitialData = '"$1"';</script>'; }
video() { echo '{"lockupViewModel":{"contentId":"abcdefghijk","metadata":{"lockupMetadataViewModel":{"title":{"content":"'"$1"'"}}}}}'; }
case $last in
  https://www.youtube.com/) page '{"contents":['"$(video "For You"),$(more FEED2)"']}' ;;
  */feed/subscriptions) page '{"contents":['"$(video "From a Friend")"']}' ;;
  */feed/channels) page '{"contents":['"$(chan UCchan Chan),$(more FEED3)"']}' ;;
  */feed/playlists) page '{"contents":[{"lockupViewModel":{"contentId":"PLone","contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST","metadata":{"lockupMetadataViewModel":{"title":{"content":"My Mix"}}}}}]}' ;;
  */playlist\?list=PLone) page '{"contents":{"playlistVideoListRenderer":{"contents":['"$(listed 1),$(listed 2)"',{"continuationItemRenderer":{"continuationCommand":{"token":"MORE"}}}]}}}' ;;
  */youtubei/v1/*)
    grep -q '^Authorization: SAPISIDHASH [0-9]*_[0-9a-f]*\(_u\)*$' "$head" || exit 22
    method=${last#*/v1/}; method=${method%\?*}
    echo "$method $(cat "$body")" >> "$HOME/calls"
    case $method in
      browse) part=$(listed 3); q=$(cat "$body")
        case $q in *FEED2*) part=$(video "Even More" | sed s/hijk/hijl/) ;; *FEED3*) part=$(chan UCtwo "Chan Two") ;; esac
        echo '{"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":['"$part"']}}]}' ;;
      playlist/get_add_to_playlist) echo '{"contents":[{"playlistAddToOptionRenderer":{"playlistId":"PLone","title":{"simpleText":"My Mix"}}}]}' ;;
      playlist/create) echo '{"playlistId":"PLnew"}' ;;
      *) echo '{"status":"STATUS_SUCCEEDED"}' ;;
    esac ;;
  *) exit 6 ;;
esac
"##;

pub struct Stage {
    pub app: adw::Application,
    pub home: PathBuf,
    pub music: PathBuf,
    pub shots: PathBuf,
    pub film: PathBuf,
    pub history: PathBuf,
    pub ask: web::Ask,
    /// what yt-dlp was asked
    pub asked: Rc<RefCell<Vec<Vec<String>>>>,
}

pub fn stage() -> Stage {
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
    glib::set_prgname(Some("splash-media"));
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
        } else if last.ends_with("v=1") || last.ends_with("v=3") || last.ends_with("abcdefghi_9") {
            Ok(format!(r#"{{"title":"Online & Video","url":"http://127.0.0.1:{port}/x.mkv","channel":"Somebody","channel_id":"UCchan","thumbnail":"https://yt3.test/v.jpg","http_headers":{{"User-Agent":"Agent","Referer":"https://site.test/"}},"chapters":[{{"start_time":0,"title":"One"}},{{"start_time":20,"title":"Two"}},{{"start_time":60,"title":"Three"}}],"subtitles":{{"de":[{{"ext":"vtt","url":"http://127.0.0.1:{subtitles}/s.vtt","name":"German"}}]}},"automatic_captions":{{"en-orig":[{{"ext":"vtt","url":"http://127.0.0.1:{subtitles}/s.vtt","name":"English"}}],"af":[{{"ext":"vtt","url":"http://127.0.0.1:{subtitles}/s.vtt"}}]}}}}"#))
        } else {
            Err("Video unavailable".to_string())
        };
        glib::timeout_add_local_once(Duration::from_millis(500), move || reply(answer.map(String::into_bytes)));
        None
    });
    Stage { history: home.join(".data/splash-media/history.json"), app, home, music, shots, film, ask, asked }
}

impl Stage {
    pub fn window(&self) -> Rc<gui::Window> {
        let w = gui::Window::new(&self.app, prefs::read(&prefs::path()), History::open(self.history.clone()), self.ask.clone(), &[("ao", "null")]).unwrap();
        w.window.present();
        w
    }

    /// Full screen takes a window manager; None: there is no kwin_x11.
    pub fn manager(&self) -> Option<std::process::Child> {
        let quiet = std::process::Stdio::null;
        let run = self.home.join("run");
        std::fs::create_dir_all(&run).unwrap();
        let k = Command::new(glib::find_program_in_path("kwin_x11")?).env("XDG_RUNTIME_DIR", run).env("KWIN_COMPOSE", "N").stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn().ok();
        settle(2500);
        k
    }

    /// Puts the made-up curl before the real one.
    pub fn youtube(&self) {
        let bin = self.home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("curl"), CURL).unwrap();
        std::fs::set_permissions(bin.join("curl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
    }

    /// Whether YouTube was asked something with all of these (a|b) in it.
    pub fn called(&self, what: &str) -> bool {
        std::fs::read_to_string(self.home.join("calls")).unwrap_or_default().lines().any(|l| what.split('|').all(|w| l.contains(w)))
    }

    pub fn end(self) {
        settle(300);
        let _ = std::fs::remove_dir_all(self.home);
    }
}

pub fn titles(s: &gio::ListStore) -> Vec<String> {
    s.iter::<glib::BoxedAnyObject>().flatten().map(|b| b.borrow::<Card>().title.clone()).collect()
}
