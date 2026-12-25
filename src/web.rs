//! Online videos, through yt-dlp: searching YouTube, and finding the streams
//! behind the address of a page. Nothing is asked before the user does.
//!
//! It asks without an account. When YouTube wants to see that somebody is
//! signed in ("confirm you're not a bot"), yt-dlp gets the cookies of the
//! default browser, from then until Media ends.

use gtk::{gio, glib};
use gtk::prelude::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub type Reply = Box<dyn FnOnce(Result<Vec<u8>, String>)>;
/// Runs yt-dlp with these arguments. The tests bring their own.
pub type Ask = Rc<dyn Fn(&[&str], Reply) -> Option<gio::Subprocess>>;

/// SplashOS Downloads keeps a newer copy here when the user updates it.
pub fn program() -> std::path::PathBuf {
    let own = glib::user_data_dir().join("splash-downloads/yt-dlp");
    if own.is_file() { own } else { "yt-dlp".into() }
}

pub fn yt_dlp() -> Ask {
    Rc::new(|args, reply| {
        let program = program();
        let mut argv: Vec<&OsStr> = vec![program.as_os_str()];
        argv.extend(["--ignore-config", "--no-warnings", "--no-progress", "--socket-timeout", "15"].map(OsStr::new));
        // YouTube's challenges; without --ignore-config /etc/yt-dlp.conf would
        // say so. (Not everywhere: a yt-dlp from before 2025.11 does not know it.)
        if glib::find_program_in_path("qjs").is_some() {
            argv.extend(["--js-runtimes", "quickjs"].map(OsStr::new));
        }
        argv.extend(args.iter().map(OsStr::new));
        match gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE) {
            Err(_) => {
                glib::idle_add_local_once(move || reply(Err("Online videos need yt-dlp, which is not installed.".into())));
                None
            }
            Ok(p) => {
                let done = p.clone();
                p.communicate_async(None, gio::Cancellable::NONE, move |r| {
                    reply(match r {
                        Ok((Some(out), _)) if done.is_successful() => Ok(out.to_vec()),
                        Ok((_, e)) => Err(explain(&e.map(|e| String::from_utf8_lossy(&e).into_owned()).unwrap_or_default())),
                        Err(e) => Err(e.to_string()),
                    })
                });
                Some(p)
            }
        }
    })
}

/// yt-dlp's last error, without its prefixes.
fn explain(stderr: &str) -> String {
    if stderr.contains("no such option") {
        return "This yt-dlp is too old. Update it: in SplashOS Downloads, “Update Video Support”.".into();
    }
    let line = stderr.lines().rev().find(|l| l.starts_with("ERROR:")).unwrap_or("").trim_start_matches("ERROR:").trim();
    if line.contains("Failed to resolve") || line.contains("Name or service not known") || line.contains("Network is unreachable") {
        return "There is no internet connection.".into();
    }
    // "[youtube] dQw4: Video unavailable"
    let line = if line.starts_with('[') { line.split_once(": ").map_or(line, |(_, l)| l) } else { line };
    let line = line.split("; please report").next().unwrap_or(line);
    if line.is_empty() { "The video could not be opened.".into() } else { line.to_string() }
}

/// The user lets it (Settings).
static ALLOWED: AtomicBool = AtomicBool::new(true);
/// YouTube asked for it.
static NEEDED: AtomicBool = AtomicBool::new(false);

pub fn allow_cookies(yes: bool) {
    ALLOWED.store(yes, Relaxed);
}

pub fn may_use_cookies() -> bool {
    ALLOWED.load(Relaxed)
}

/// The default browser: its name, and what it is for yt-dlp. (Looked up each
/// time: the user may choose another one.)
pub fn default_browser() -> Option<(String, Option<String>)> {
    let app = gio::AppInfo::default_for_uri_scheme("https")?;
    Some((app.name().into(), app.id().and_then(|id| browser(&id, &glib::home_dir(), &glib::user_data_dir()))))
}

/// What to call a browser for yt-dlp, by the name of its desktop file.
pub fn browser(id: &str, home: &Path, data: &Path) -> Option<String> {
    let id = id.trim_end_matches(".desktop");
    let low = id.to_ascii_lowercase();
    if low.starts_with("com.splashos.surf") {
        return Some(format!("chromium:{}", data.join("surf-browser/profile").display()));
    }
    let flatpak = home.join(".var/app").join(id);
    // made from Firefox: yt-dlp does not know where they are
    for (name, dir) in [("librewolf", ".librewolf"), ("zen", ".zen"), ("waterfox", ".waterfox"), ("floorp", ".floorp")] {
        if low.contains(name) {
            let dir = [flatpak.join(dir), home.join(dir)].into_iter().find(|d| d.is_dir())?;
            return Some(format!("firefox:{}", dir.display()));
        }
    }
    // it finds Firefox as a Flatpak too
    if low.contains("firefox") {
        return Some("firefox".into());
    }
    let (_, name, dir) = [("chromium", "chromium", "chromium"), ("chrome", "chrome", "google-chrome"), ("brave", "brave", "BraveSoftware/Brave-Browser"), ("edge", "edge", "microsoft-edge"), ("vivaldi", "vivaldi", "vivaldi"), ("opera", "opera", "opera")].into_iter().find(|b| low.contains(b.0))?;
    let inside = flatpak.join("config").join(dir);
    Some(if inside.is_dir() { format!("{name}:{}", inside.display()) } else { name.into() })
}

/// Something yt-dlp is asked, which can take two turns.
#[derive(Clone, Default)]
pub struct Job(Rc<(RefCell<Option<gio::Subprocess>>, Cell<bool>)>);

impl Job {
    pub fn force_exit(&self) {
        self.0 .1.set(true);
        if let Some(p) = self.0 .0.take() {
            p.force_exit();
        }
    }

    fn is_stopped(&self) -> bool {
        self.0 .1.get()
    }
}

/// Asks YouTube, or another site; as the user when YouTube insists.
fn ask_site(ask: &Ask, args: Vec<String>, youtube: bool, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) -> Job {
    let job = Job::default();
    let run = |ask: &Ask, args: &[String], cookies: Option<&str>, reply: Reply| {
        let mut all: Vec<&str> = cookies.map_or(vec![], |c| vec!["--cookies-from-browser", c]);
        all.extend(args.iter().map(String::as_str));
        ask(&all, reply)
    };
    let (name, from) = default_browser().filter(|_| youtube && may_use_cookies()).map_or((None, None), |(n, b)| (Some(n), b));
    if let Some(b) = from.as_deref().filter(|_| NEEDED.load(Relaxed)) {
        let p = run(ask, &args, Some(b), Box::new(move |r| done(r.map_err(|e| sign_in(e, name.as_deref(), true)))));
        job.0 .0.replace(p);
        return job;
    }
    let (j, a) = (job.clone(), ask.clone());
    let first = args.clone();
    let p = run(ask, &first, None, Box::new(move |r| {
        let Err(e) = r else { return done(r) };
        if !youtube || !wants_sign_in(&e) || j.0 .1.get() {
            return done(Err(e));
        }
        let Some(b) = from else { return done(Err(sign_in(e, name.as_deref(), false))) };
        let p = run(&a, &args, Some(&b), Box::new(move |r| {
            if r.is_ok() {
                NEEDED.store(true, Relaxed);
            }
            done(r.map_err(|e| sign_in(e, name.as_deref(), true)))
        }));
        j.0 .0.replace(p);
    }));
    job.0 .0.replace(p);
    job
}

fn wants_sign_in(e: &str) -> bool {
    e.contains("Sign in to confirm") || e.contains("LOGIN_REQUIRED")
}

/// What the user can do about it. `known`: its cookies can be read.
fn sign_in(e: String, browser: Option<&str>, known: bool) -> String {
    if !wants_sign_in(&e) && !e.contains("cookies database") {
        return e;
    }
    match browser {
        Some(b) if known => format!("YouTube wants you to sign in. Do that on youtube.com in {b}, your default browser, and try again."),
        Some(b) => format!("YouTube wants you to sign in, and Media cannot read the cookies of {b}. Choose another default browser."),
        None => "YouTube wants you to sign in. Media can use your browser's cookies for that: see its settings.".into(),
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Video {
    pub url: String,
    pub title: String,
    pub channel: String,
    pub channel_id: String,
    /// address of the channel's picture
    pub avatar: String,
    /// "2.5M views · 1 year ago"
    pub about: String,
    pub duration: f64,
    pub picture: String,
}

fn list(json: &[u8]) -> Vec<Video> {
    let v: Value = serde_json::from_slice(json).unwrap_or_default();
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    v["entries"].as_array().into_iter().flatten().filter_map(|e| {
        let url = s(&e["url"]);
        // a small one that is large enough for a card, or the largest
        let pictures = e["thumbnails"].as_array().cloned().unwrap_or_default();
        let width = |p: &Value| p["width"].as_i64().unwrap_or(0);
        let picture = pictures.iter().filter(|p| width(p) >= 320).min_by_key(|p| width(p)).or(pictures.iter().max_by_key(|p| width(p)));
        (url.starts_with("https://") && url.contains("/watch")).then(|| Video {
            url, title: s(&e["title"]), channel: s(if e["channel"].is_string() { &e["channel"] } else { &e["uploader"] }), duration: e["duration"].as_f64().unwrap_or(0.0), picture: picture.map(|p| s(&p["url"])).unwrap_or_default(), channel_id: s(&e["channel_id"]), ..Default::default()
        })
    }).collect()
}

/// Searches YouTube.
pub fn search(ask: &Ask, words: &str, done: impl FnOnce(Result<Vec<Video>, String>) + 'static) -> Job {
    let what = format!("ytsearch24:{words}");
    ask_site(ask, ["--flat-playlist", "--dump-single-json", "--", &what].map(String::from).into(), true, move |r| done(r.map(|j| list(&j))))
}

/// The address of a page, which mpv cannot play by itself.
pub fn is_page(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    let direct = last.rsplit_once('.').is_some_and(|(_, e)| ["m3u8", "m3u", "mpd", "pls"].contains(&e.to_ascii_lowercase().as_str())) || crate::library::kind(std::path::Path::new(last)).is_some();
    !(direct && path.contains('/'))
}

/// What mpv needs to play a page.
#[derive(Debug, PartialEq, Default)]
pub struct Streams {
    pub source: String,
    pub title: String,
    pub picture: String,
    pub agent: String,
    pub referrer: String,
    pub channel: String,
    pub channel_id: String,
    pub extras: Extras,
    /// seconds until the site gives the streams
    pub wait: f64,
}

/// What a video has besides picture and sound.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Extras {
    pub chapters: Vec<(f64, String)>,
    pub subtitles: Vec<Subtitle>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Subtitle {
    pub language: String,
    pub title: String,
    pub url: String,
    pub automatic: bool,
}

impl Subtitle {
    /// For mpv's sub-add: only fetched when somebody chooses it.
    pub fn source(&self) -> String {
        format!("edl://!no_clip;!delay_open,media_type=sub,codec=webvtt;%{}%{}", self.url.len(), self.url)
    }
}

/// `languages`: of the user, the best first.
fn extras(v: &Value, languages: &[String]) -> Extras {
    let chapters = v["chapters"].as_array().into_iter().flatten().filter_map(|c| Some((c["start_time"].as_f64()?, c["title"].as_str().unwrap_or("").to_string()))).collect();
    let vtt = |(lang, all): (&String, &Value), automatic| {
        let s = all.as_array()?.iter().find(|s| s["ext"] == "vtt" && s["url"].as_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://")))?;
        let name = s["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(lang).to_string();
        Some(Subtitle { language: lang.trim_end_matches("-orig").into(), title: if automatic { format!("{name}, automatic") } else { name }, url: s["url"].as_str()?.into(), automatic })
    };
    let mut subtitles: Vec<Subtitle> = v["subtitles"].as_object().into_iter().flatten().filter_map(|s| vtt(s, false)).collect();
    // what was said, and the user's languages: YouTube translates into 150
    let base = |l: &str| l.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    let auto = v["automatic_captions"].as_object();
    let original = auto.into_iter().flatten().find(|(l, _)| l.ends_with("-orig")).map(|(l, _)| l.clone()).or_else(|| v["language"].as_str().map(String::from));
    for lang in original.iter().chain(languages) {
        let found = auto.into_iter().flatten().find(|(l, _)| *l == lang).or_else(|| auto.into_iter().flatten().find(|(l, _)| base(l) == base(lang)));
        if let Some(s) = found.and_then(|f| vtt(f, true)).filter(|s| subtitles.iter().all(|o| base(&o.language) != base(&s.language))) {
            subtitles.push(s);
        }
    }
    Extras { chapters, subtitles }
}

/// mpv's way to play a picture stream and a sound stream together.
fn edl(urls: &[String]) -> String {
    match urls {
        [one] => one.clone(),
        _ => format!("edl://{}", urls.iter().map(|u| format!("!new_stream;!no_clip;!no_chapters;%{}%{u};", u.len())).collect::<String>()),
    }
}

/// YouTube holds some streams back for a few seconds. The same picture, or
/// sound, in small parts (HLS) is there at once.
fn at_once(v: &Value, held: &Value) -> Option<Value> {
    let none = |f: &Value, what: &str| f[what] == "none";
    let sound = none(held, "vcodec");
    // (yt-dlp has the best last)
    v["formats"].as_array()?.iter().rev().find(|f| {
        let parts = f["protocol"].as_str().is_some_and(|p| p.starts_with("m3u8")) && f["available_at"].as_f64() <= v["now"].as_f64();
        let same = if sound { f["language"] == held["language"] || held["language"].is_null() } else { f["height"] == held["height"] && f["fps"].as_f64() == held["fps"].as_f64() && none(f, "acodec") == none(held, "acodec") };
        parts && none(f, "vcodec") == sound && same && f["url"].is_string()
    }).cloned()
}

/// `now`: seconds since 1970.
fn streams(json: &[u8], languages: &[String], now: f64) -> Result<Streams, String> {
    let mut v: Value = serde_json::from_slice(json).map_err(|_| "The video could not be opened.".to_string())?;
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut formats = v["requested_formats"].as_array().cloned().unwrap_or_else(|| vec![v.clone()]);
    if v.is_object() {
        v["now"] = now.into();
    }
    let wait = |f: &Value| (f["available_at"].as_f64().unwrap_or(0.0) - now).clamp(0.0, 30.0);
    for f in formats.iter_mut().filter(|f| wait(f) > 0.0) {
        if let Some(other) = at_once(&v, f) {
            *f = other;
        }
    }
    let wait = formats.iter().map(wait).fold(0.0, f64::max);
    let urls: Vec<String> = formats.iter().map(|f| s(&f["url"])).collect();
    // from a site: no local files, no other protocols of mpv
    if urls.is_empty() || !urls.iter().all(|u| u.starts_with("https://") || u.starts_with("http://")) {
        return Err("There is no video on this page.".into());
    }
    let h = &formats[0]["http_headers"];
    Ok(Streams { source: edl(&urls), title: s(&v["title"]), picture: s(&v["thumbnail"]), agent: s(&h["User-Agent"]), referrer: s(&h["Referer"]), channel: s(if v["channel"].is_string() { &v["channel"] } else { &v["uploader"] }), channel_id: s(&v["channel_id"]), extras: extras(&v, languages), wait })
}

pub fn find(ask: &Ask, url: &str, quality: &str, languages: Vec<String>, done: impl FnOnce(Result<Streams, String>) + 'static) -> Job {
    let format = match quality.parse::<u32>() {
        Ok(h) => format!("bv*[height<=?{h}]+ba/b[height<=?{h}]/bv*+ba/b"),
        Err(_) => "bv*+ba/b".into(),
    };
    // (nobody else gets to see that there is a browser with cookies)
    let host = url.split_once("://").map_or("", |(_, r)| r.split(['/', '?', '#', ':']).next().unwrap_or(""));
    let youtube = ["youtube.com", "youtu.be", "youtube-nocookie.com"].iter().any(|y| host == *y || host.strip_suffix(y).is_some_and(|h| h.ends_with('.')));
    let stopped: Rc<RefCell<Option<Job>>> = Rc::default();
    let job = ask_site(ask, ["--no-playlist", "--dump-single-json", "--format", &format, "--", url].map(String::from).into(), youtube, {
        let stopped = stopped.clone();
        move |r| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |t| t.as_secs_f64());
            let r = r.and_then(|j| streams(&j, &languages, now));
            let wait = r.as_ref().map_or(0.0, |s| s.wait);
            if wait <= 0.0 {
                return done(r);
            }
            // (until then, or until somebody wants something else)
            let (until, mut done) = (std::time::Instant::now() + Duration::from_secs_f64(wait), Some((done, r)));
            glib::timeout_add_local(Duration::from_millis(50), move || {
                let stopped = stopped.borrow().as_ref().is_some_and(Job::is_stopped);
                if !stopped && std::time::Instant::now() < until {
                    return glib::ControlFlow::Continue;
                }
                if let Some((done, r)) = done.take() {
                    done(r);
                }
                glib::ControlFlow::Break
            });
        }
    });
    stopped.replace(Some(job.clone()));
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages() {
        for u in ["https://www.youtube.com/watch?v=x", "https://youtu.be/x", "https://example.com", "https://example.mp4"] {
            assert!(is_page(u), "{u}");
        }
        for u in ["https://example.com/a.mp4?x=1", "http://radio.example/live.m3u8", "file:///a.mp4", "/a.mp4", "rtsp://x/y"] {
            assert!(!is_page(u), "{u}");
        }
    }

    #[test]
    fn answers() {
        let v = list(br#"{"entries":[{"url":"https://www.youtube.com/watch?v=1","title":"One","channel":"C","duration":61,"thumbnails":[{"url":"https://i/s","width":120},{"url":"https://i/m","width":360},{"url":"https://i/l","width":720}]},{"url":"https://www.youtube.com/channel/2","title":"A channel"},{"url":"file:///watch"}]}"#);
        assert_eq!(v, [Video { url: "https://www.youtube.com/watch?v=1".into(), title: "One".into(), channel: "C".into(), duration: 61.0, picture: "https://i/m".into(), ..Default::default() }]);
        assert!(list(b"nonsense").is_empty());

        let s = streams(br#"{"title":"T","thumbnail":"https://t","requested_formats":[{"url":"https://v","http_headers":{"User-Agent":"UA"}},{"url":"https://a/b"}]}"#, &[], 0.0).unwrap();
        assert_eq!((s.source.as_str(), s.agent.as_str()), ("edl://!new_stream;!no_clip;!no_chapters;%9%https://v;!new_stream;!no_clip;!no_chapters;%11%https://a/b;", "UA"));
        assert_eq!(streams(br#"{"title":"T","url":"https://one"}"#, &[], 0.0).unwrap().source, "https://one");
        assert!(streams(br#"{"url":"file:///etc/passwd"}"#, &[], 0.0).is_err());
        assert!(streams(b"{}", &[], 0.0).is_err());
    }

    #[test]
    fn held_back() {
        let page = |formats: &str| format!(r#"{{"formats":[{formats}],"requested_formats":[
            {{"url":"https://v","protocol":"https","vcodec":"av01","acodec":"none","height":1080,"fps":25,"available_at":105}},
            {{"url":"https://a","protocol":"https","vcodec":"none","acodec":"opus","language":"en","available_at":104}}]}}"#);
        let hls = |url: &str, more: &str| format!(r#"{{"url":"https://{url}","protocol":"m3u8_native",{more}}}"#);
        let small = hls("p7", r#""vcodec":"vp09","acodec":"none","height":720,"fps":25,"available_at":98"#);
        let same = hls("p1", r#""vcodec":"vp09","acodec":"none","height":1080,"fps":25.0,"available_at":98"#);
        let (dutch, sound) = (hls("nl", r#""vcodec":"none","language":"nl""#), hls("en", r#""vcodec":"none","language":"en""#));
        let get = |formats: &[&String], now| {
            let s = streams(page(&formats.iter().map(|f| f.as_str()).collect::<Vec<_>>().join(",")).as_bytes(), &[], now).unwrap();
            (s.source.split("%").filter(|p| p.starts_with("https")).map(|p| p.split(';').next().unwrap().to_string()).collect::<Vec<_>>().join(" "), s.wait)
        };
        assert_eq!(get(&[&sound, &dutch, &small, &same], 100.0), ("https://p1 https://en".into(), 0.0));
        // not a smaller picture, nor another language: rather a moment later
        assert_eq!(get(&[&dutch, &small], 100.0), ("https://v https://a".into(), 5.0));
        assert_eq!(get(&[&sound, &small], 100.0), ("https://v https://en".into(), 5.0));
        // when it is there already, what was asked for
        assert_eq!(get(&[&sound, &same], 105.0), ("https://v https://a".into(), 0.0));
        // a clock that is wrong
        assert_eq!(get(&[], 0.0).1, 30.0);
    }

    #[test]
    fn chapters_and_subtitles() {
        let v: Value = serde_json::from_str(r#"{"chapters":[{"start_time":0,"title":"Intro"},{"start_time":15.5,"title":"B"}],"language":"en",
            "subtitles":{"de":[{"ext":"json3","url":"https://j"},{"ext":"vtt","url":"https://de","name":"German"}],"live_chat":[{"ext":"json","url":"https://l"}]},
            "automatic_captions":{"af":[{"ext":"vtt","url":"https://af"}],"de":[{"ext":"vtt","url":"https://dea"}],"en":[{"ext":"vtt","url":"https://en"}],"en-orig":[{"ext":"vtt","url":"https://eno","name":"English (Original)"}],"nl":[{"ext":"vtt","url":"https://nl","name":"Dutch"}]}}"#).unwrap();
        let e = extras(&v, &["nl".into(), "de".into()]);
        assert_eq!(e.chapters, [(0.0, "Intro".to_string()), (15.5, "B".to_string())]);
        assert_eq!(e.subtitles.iter().map(|s| (s.language.as_str(), s.title.as_str())).collect::<Vec<_>>(), [("de", "German"), ("en", "English (Original), automatic"), ("nl", "Dutch, automatic")]);
        assert_eq!(e.subtitles[0].source(), "edl://!no_clip;!delay_open,media_type=sub,codec=webvtt;%10%https://de");
        assert_eq!(extras(&Value::Null, &[]), Extras::default());
    }

    #[test]
    fn browsers() {
        let home = std::env::temp_dir().join(format!("splash-media-browsers-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".var/app/com.google.Chrome/config/google-chrome")).unwrap();
        std::fs::create_dir_all(home.join(".librewolf")).unwrap();
        let b = |id: &str| browser(id, &home, Path::new("/d"));
        for (id, name) in [("firefox-esr.desktop", "firefox"), ("org.mozilla.firefox.desktop", "firefox"), ("google-chrome.desktop", "chrome"), ("org.chromium.Chromium.desktop", "chromium"), ("brave-browser.desktop", "brave"), ("microsoft-edge.desktop", "edge"), ("vivaldi-stable.desktop", "vivaldi"), ("com.splashos.Surf.desktop", "chromium:/d/surf-browser/profile")] {
            assert_eq!(b(id).as_deref(), Some(name));
        }
        assert_eq!(b("com.google.Chrome.desktop"), Some(format!("chrome:{}/.var/app/com.google.Chrome/config/google-chrome", home.display())));
        assert_eq!(b("librewolf.desktop"), Some(format!("firefox:{}/.librewolf", home.display())));
        assert_eq!(b("org.gnome.Epiphany.desktop"), None);
        let _ = std::fs::remove_dir_all(home);
        let bot = "Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies";
        assert!(sign_in(bot.into(), Some("Firefox"), true).contains("youtube.com in Firefox"));
        assert_eq!(sign_in("Video unavailable".into(), Some("Firefox"), true), "Video unavailable");
    }

    #[test]
    fn errors() {
        assert_eq!(explain("WARNING: x\nERROR: [youtube] abc: Video unavailable\n"), "Video unavailable");
        assert_eq!(explain("ERROR: [x] a: Unable to download: Failed to resolve 'x'"), "There is no internet connection.");
        assert!(explain("Usage: yt-dlp\n\nyt-dlp: error: no such option: --js-runtimes\n").contains("too old"));
        assert_eq!(explain(""), "The video could not be opened.");
    }

    #[test]
    fn who_should_sign_in() {
        let e = || "ERROR: Sign in to confirm you’re not a bot".to_string();
        assert!(sign_in(e(), Some("Surf"), true).contains("youtube.com in Surf"));
        assert!(sign_in(e(), Some("Lynx"), false).contains("cannot read the cookies of Lynx"));
        assert!(sign_in(e(), None, false).contains("see its settings"));
        assert_eq!(sign_in("Gone".into(), None, false), "Gone");
    }
}
