//! What YouTube recommends the user, their subscriptions and their playlists. Settings →
//! Accounts signs in (Surf shows Google's page); its service
//! `com.splashos.Accounts` (SplashSettings' src/accounts.rs) hands out the
//! session. Without that, the session of the default browser does. With it this reads the pages of youtube.com, as a browser does:
//! Google's API gives no recommendations.
//!
//! Changing a playlist is what YouTube's own website sends for it.
//!
//! The session is only used for this. Searching and playing do
//! without it (yt-dlp does not get it; see web.rs).

use crate::playlists::{Entry, Place, Playlist};
use crate::web::{self, Video};
use crate::youtube::*;
use gtk::prelude::*;
use gtk::{gio, glib};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A page of YouTube.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feed {
    Recommended,
    Subscriptions,
}

impl Feed {
    pub const ALL: [Feed; 2] = [Feed::Recommended, Feed::Subscriptions];

    pub fn title(self) -> &'static str {
        match self {
            Feed::Recommended => "Recommended",
            Feed::Subscriptions => "Subscriptions",
        }
    }

    fn url(self) -> &'static str {
        match self {
            Feed::Recommended => "https://www.youtube.com/",
            Feed::Subscriptions => "https://www.youtube.com/feed/subscriptions",
        }
    }
}

pub const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";
pub const SITE: &str = "https://www.youtube.com";
const SIGNED_OUT: &str = "YouTube signed you out. Sign in again in Settings, under Accounts, or in your browser.";
pub const CHANGED: &str = "YouTube's page could not be read. Media may need an update.";

const NOT_ALLOWED: &str = "Media may not use your account. You can allow it in Settings, under Accounts.";

/// Asks the accounts service. It may have to ask the user: `patient`.
fn ask(method: &str, args: Option<glib::Variant>, patient: bool) -> Result<glib::Variant, glib::Error> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    bus.call_sync(Some("com.splashos.Accounts"), "/com/splashos/Accounts", "com.splashos.Accounts1", method, args.as_ref(), None, gio::DBusCallFlags::NONE, if patient { i32::MAX } else { 5000 }, gio::Cancellable::NONE)
}

/// Whether there is a YouTube account; on a thread, as it can take a moment.
pub fn signed_in() -> bool {
    in_settings() || of_browser().is_some()
}

/// Reads the cookies of one site from a browser with yt-dlp's own code, and
/// prints nothing else: the others never leave this program.
const READER: &str = r#"
import sys
sys.path.insert(0, sys.argv[1])
from yt_dlp.cookies import extract_cookies_from_browser
name, _, profile = sys.argv[2].partition(":")
class Quiet:
    def __getattr__(self, _):
        return lambda *a, **k: self
    __enter__ = lambda s: s
    __exit__ = lambda *a: None
class Log:
    def debug(self, *a, **k): pass
    info = warning = error = debug
    def progress_bar(self): return None
for c in extract_cookies_from_browser(name, profile or None, Log()):
    if c.domain.lstrip(".") in ("youtube.com", "www.youtube.com") and c.value is not None:
        print(c.domain, "TRUE" if c.domain.startswith(".") else "FALSE", c.path, "TRUE" if c.secure else "FALSE", int(c.expires or 0), c.name, c.value, sep="\t")
"#;

/// The YouTube session of the default browser, when somebody is signed in
/// there and Settings lets it.
fn of_browser() -> Option<String> {
    static LAST: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let browser = web::default_browser().filter(|_| web::may_use_cookies())?.1?;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    // somebody may be signing in right now: looked at again sooner
    if let Some((at, found)) = &*last {
        if at.elapsed() < Duration::from_secs(if found.is_some() { 300 } else { 15 }) {
            return found.clone();
        }
    }
    let program = web::program();
    let program = if program.is_absolute() { Some(program) } else { glib::find_program_in_path(program) };
    let out = Command::new("timeout").args(["20", "python3", "-I", "-c", READER]).arg(program?).arg(browser).stdin(std::process::Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // as yt-dlp tells whether somebody is signed in
    let has = |n: &str| text.lines().any(|l| l.split('\t').nth(5) == Some(n));
    let found = Some(format!("# Netscape HTTP Cookie File\n{text}")).filter(|_| has("LOGIN_INFO") && (has("SAPISID") || has("__Secure-3PAPISID")));
    last.replace((Instant::now(), found.clone()));
    found
}

/// Signed in through Settings → Accounts.
fn in_settings() -> bool {
    // (no such service: another distribution)
    ask("ListAccounts", None, false).is_ok_and(|r| r.child_value(0).get::<Vec<String>>().is_some_and(|l| l.iter().any(|s| s == "youtube")))
}

/// A file only the user can read, gone when this is.
struct Jar(PathBuf);

impl Jar {
    fn new(name: &str, text: &str) -> std::io::Result<Jar> {
        use std::os::unix::fs::OpenOptionsExt;
        let jar = Jar(glib::user_runtime_dir().join(format!("splash-media-{}-{name}", std::process::id())));
        let _ = std::fs::remove_file(&jar.0);
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&jar.0)?.write_all(text.as_bytes())?;
        Ok(jar)
    }
}

impl Drop for Jar {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The session, for as long as something is asked. One at a time: YouTube
/// renews cookies in its answers.
struct Session {
    cookies: Jar,
    renewed: Jar,
    first: String,
}

/// Does something with the session; on a thread, it takes a while.
fn with<T>(f: impl FnOnce(&Session) -> Result<T, String>) -> Result<T, String> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let own = in_settings();
    let first = if own {
        let session = ask("GetSession", Some(("youtube",).to_variant()), true).map_err(|e| match gio::DBusError::remote_error(&e) {
            Some(name) if name.ends_with(".Denied") => NOT_ALLOWED.to_string(),
            _ => "The account in Settings did not answer.".into(),
        })?;
        session.child_value(0).get::<String>().unwrap_or_default()
    } else {
        of_browser().ok_or(SIGNED_OUT)?
    };
    let files = Jar::new("cookies", &first).and_then(|old| Ok((old, Jar::new("renewed", "")?)));
    let (cookies, renewed) = files.map_err(|e| e.to_string())?;
    let s = Session { cookies, renewed, first };
    let r = f(&s)?;
    let now = s.text();
    // a browser looks after its own
    if own && now != s.first {
        // (it says no when the user signed out in the meantime)
        if let Err(e) = ask("RenewSession", Some(("youtube", now).to_variant()), false) {
            eprintln!("splash-media: the YouTube session was not renewed: {e}");
        }
    }
    Ok(r)
}

impl Session {
    fn text(&self) -> String {
        std::fs::read_to_string(&self.cookies.0).unwrap_or_default()
    }

    fn cookie(&self, name: &str) -> Option<String> {
        self.text().lines().filter_map(|l| l.split('\t').collect::<Vec<_>>().try_into().ok()).find(|c: &[&str; 7]| c[5] == name).map(|c| c[6].to_string())
    }

    fn curl(&self, url: &str, more: &[&std::ffi::OsStr]) -> Result<String, String> {
        let answer = Command::new("curl")
            .args(["--silent", "--show-error", "--fail", "--location", "--compressed", "--proto", "=https", "--max-time", "25", "--max-filesize", "20000000", "--user-agent", AGENT, "--header", "Accept-Language: en"])
            .args(more).arg("--cookie").arg(&self.cookies.0).arg("--cookie-jar").arg(&self.renewed.0).args(["--", url]).output();
        let o = answer.map_err(|_| "YouTube needs curl, which is not installed.")?;
        if !o.status.success() {
            let said = String::from_utf8_lossy(&o.stderr).into_owned();
            return Err(match o.status.code() {
                Some(5..=7) => OFFLINE,
                Some(28) => SLOW,
                Some(22) if said.contains("401") => SIGNED_OUT,
                Some(22) if !more.is_empty() => "YouTube did not accept the change.",
                _ => "YouTube did not answer.",
            }.into());
        }
        let renewed = std::fs::read_to_string(&self.renewed.0).unwrap_or_default();
        if !renewed.is_empty() {
            std::fs::write(&self.cookies.0, renewed).map_err(|e| e.to_string())?;
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    /// A page, and what the scripts in it need to ask for more.
    fn page(&self, url: &str) -> Result<(String, Value), String> {
        let html = self.curl(url, &[])?;
        let data = data(&html)?;
        Ok((html, data))
    }

    /// Asks what the scripts of `page` ask. The session and the question go
    /// through files: arguments are there for everybody to see.
    fn call(&self, page: &str, method: &str, mut body: Value) -> Result<Value, String> {
        let text = |k: &str| config(page, k).and_then(|v| v.as_str().map(String::from)).filter(|s| !s.is_empty() && !s.contains(['\n', '\r']));
        let version = text("INNERTUBE_CLIENT_VERSION").ok_or(CHANGED)?;
        body["context"] = json!({ "client": { "clientName": "WEB", "clientVersion": version, "hl": "en" } });
        // "channel||user" for a second channel, else "user||"
        let ids = text("DATASYNC_ID").unwrap_or_default();
        let (channel, user) = match ids.split_once("||") {
            Some((c, u)) if !u.is_empty() => (Some(c.to_string()), Some(u.to_string())),
            Some((u, _)) => (None, Some(u.to_string())),
            None => (None, None),
        };
        let (channel, user) = (text("DELEGATED_SESSION_ID").or(channel), text("USER_SESSION_ID").or(user));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let main = self.cookie("SAPISID").or_else(|| self.cookie("__Secure-3PAPISID")).ok_or(SIGNED_OUT)?;
        let sids = [("SAPISIDHASH", Some(main)), ("SAPISID1PHASH", self.cookie("__Secure-1PAPISID")), ("SAPISID3PHASH", self.cookie("__Secure-3PAPISID"))];
        let auth: Vec<String> = sids.iter().filter_map(|(n, s)| Some(format!("{n} {}", proof(s.as_ref()?, now, user.as_deref())))).collect();
        let mut head = format!("Authorization: {}\nContent-Type: application/json\nOrigin: {SITE}\nX-Origin: {SITE}\nX-Goog-AuthUser: {}\nX-Youtube-Client-Name: 1\nX-Youtube-Client-Version: {version}\n", auth.join(" "), config(page, "SESSION_INDEX").map_or("0".into(), |v| v.as_str().map_or_else(|| v.to_string(), String::from)).chars().filter(char::is_ascii_digit).collect::<String>());
        if let Some(c) = channel {
            head.push_str(&format!("X-Goog-PageId: {c}\n"));
        }
        let files = Jar::new("head", &head).and_then(|h| Ok((h, Jar::new("body", &body.to_string())?)));
        let (head, body) = files.map_err(|e| e.to_string())?;
        let at = |p: &Path| std::ffi::OsString::from(format!("@{}", p.display()));
        let answer = self.curl(&format!("{SITE}/youtubei/v1/{method}?prettyPrint=false"), &["--header".as_ref(), &at(&head.0), "--data-binary".as_ref(), &at(&body.0)])?;
        let v: Value = serde_json::from_str(&answer).map_err(|_| CHANGED)?;
        if v["status"].as_str().is_some_and(|s| s != "STATUS_SUCCEEDED") {
            return Err("YouTube did not accept the change.".into());
        }
        Ok(v)
    }
}

/// How YouTube's scripts show that they can read the session.
fn proof(sid: &str, now: u64, user: Option<&str>) -> String {
    let what = format!("{}{now} {sid} {SITE}", user.map(|u| format!("{u} ")).unwrap_or_default());
    let sum = glib::compute_checksum_for_string(glib::ChecksumType::Sha1, &what).unwrap_or_default();
    format!("{now}_{sum}{}", if user.is_some() { "_u" } else { "" })
}

/// A value of the page's `ytcfg.set({…})`.
fn config(html: &str, key: &str) -> Option<Value> {
    html.split(&format!("\"{key}\":")).skip(1).find_map(|rest| serde_json::Deserializer::from_str(rest).into_iter().next()?.ok())
}

/// Reads a feed.
pub fn read(feed: Feed) -> Result<(Vec<Video>, Option<Next>), String> {
    with(|s| {
        let (html, data) = s.page(feed.url())?;
        Ok((videos(&data), page(&data, "browse").more.map(|n| Next { page: Some(asking(&html).into()), ..n })))
    })
}

/// The channels the user is subscribed to.
pub fn channels() -> Result<(Vec<Found>, Option<Next>), String> {
    with(|s| {
        let (html, data) = s.page(&format!("{SITE}/feed/channels"))?;
        let p = page(&data, "browse");
        Ok((subscribed(p.items), p.more.map(|n| Next { page: Some(asking(&html).into()), ..n })))
    })
}

fn subscribed(all: Vec<Found>) -> Vec<Found> {
    all.into_iter().filter(|f| matches!(f, Found::Channel(_))).collect()
}

/// The next part of a feed, or of the channels.
pub fn more(asking: &std::sync::Arc<str>, next: &Next) -> Result<Page, String> {
    with(|s| {
        let answer = s.call(asking, next.method, json!({ "continuation": next.token }))?;
        let mut found = Vec::new();
        // (Shorts are left out, as on the first part)
        collect(&answer["onResponseReceivedActions"], &mut found);
        let p = page(&answer, "browse");
        Ok(Page { items: found.into_iter().map(Found::Video).chain(subscribed(p.items)).collect(), more: p.more.map(|n| Next { page: Some(asking.clone()), ..n }) })
    })
}

/// Of a page only what `Session::call` looks at.
fn asking(html: &str) -> String {
    ["INNERTUBE_CLIENT_VERSION", "DATASYNC_ID", "DELEGATED_SESSION_ID", "USER_SESSION_ID", "SESSION_INDEX"].iter().filter_map(|k| Some(format!("\"{k}\":{},", config(html, k)?))).collect()
}

/// The user's playlists, and those they keep of others.
pub fn playlists() -> Result<Vec<Playlist>, String> {
    with(|s| Ok(lists(&s.page(&format!("{SITE}/feed/playlists"))?.1)))
}

/// What is in a playlist.
pub fn playlist(id: &str) -> Result<Playlist, String> {
    let id = known(id)?;
    with(|s| {
        let (html, data) = s.page(&format!("{SITE}/playlist?list={id}"))?;
        let mut p = contents(id, &data);
        let mut more = continuation(&data["contents"]);
        // a hundred at a time
        for _ in 0..49 {
            let Some(token) = more.take() else { break };
            let answer = s.call(&html, "browse", json!({ "continuation": token }))?;
            let before = p.entries.len();
            entries(&answer, &mut p.entries);
            more = continuation(&answer).filter(|_| p.entries.len() > before);
        }
        p.count = p.entries.len();
        Ok(p)
    })
}

/// The playlists of the user that these videos can go into.
pub fn targets(videos: &[String]) -> Result<Vec<Playlist>, String> {
    with(|s| {
        let (html, _) = s.page(&format!("{SITE}/feed/playlists"))?;
        let answer = s.call(&html, "playlist/get_add_to_playlist", json!({ "videoIds": videos, "excludeWatchLater": false }))?;
        let mut all = Vec::new();
        find(&answer, "playlistAddToOptionRenderer", &mut |o| {
            if let Some(id) = o["playlistId"].as_str() {
                all.push(Playlist { place: Place::YouTube(id.into()), title: words(&o["title"]), entries: vec![], count: 0, picture: String::new(), editable: true });
            }
        });
        Ok(all)
    })
}

/// A new playlist, private until the user changes that on YouTube. Its id.
pub fn create(title: &str, videos: &[String]) -> Result<String, String> {
    with(|s| {
        let (html, _) = s.page(&format!("{SITE}/feed/playlists"))?;
        let answer = s.call(&html, "playlist/create", json!({ "title": title, "videoIds": videos, "privacyStatus": "PRIVATE" }))?;
        answer["playlistId"].as_str().map(String::from).ok_or(CHANGED.into())
    })
}

pub fn delete(id: &str) -> Result<(), String> {
    let id = known(id)?;
    with(|s| {
        let (html, _) = s.page(&format!("{SITE}/feed/playlists"))?;
        s.call(&html, "playlist/delete", json!({ "playlistId": id })).map(|_| ())
    })
}

/// Something to change in a playlist.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Add(Vec<String>),
    Remove(Entry),
    /// after the second one, or to the start
    Move(Entry, Option<Entry>, Entry),
    Rename(String),
}

pub fn change(id: &str, c: &Change) -> Result<(), String> {
    let id = known(id)?;
    let actions = actions(c)?;
    with(|s| {
        let (html, _) = s.page(&format!("{SITE}/playlist?list={id}"))?;
        s.call(&html, "browse/edit_playlist", json!({ "playlistId": id, "actions": actions })).map(|_| ())
    })
}

fn actions(c: &Change) -> Result<Value, String> {
    Ok(match c {
        Change::Add(ids) => ids.iter().map(|i| json!({ "action": "ACTION_ADD_VIDEO", "addedVideoId": i })).collect(),
        Change::Remove(e) if !e.set_id.is_empty() => json!([{ "action": "ACTION_REMOVE_VIDEO", "setVideoId": e.set_id }]),
        Change::Remove(e) => json!([{ "action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID", "removedVideoId": e.youtube().ok_or(CHANGED)? }]),
        Change::Move(e, after, first) => {
            if e.set_id.is_empty() || first.set_id.is_empty() || after.as_ref().is_some_and(|a| a.set_id.is_empty()) {
                return Err("YouTube does not say how to move this one.".into());
            }
            match after {
                Some(a) => json!([{ "action": "ACTION_MOVE_VIDEO_AFTER", "setVideoId": e.set_id, "movedSetVideoIdPredecessor": a.set_id }]),
                None => json!([{ "action": "ACTION_MOVE_VIDEO_BEFORE", "setVideoId": e.set_id, "movedSetVideoIdSuccessor": first.set_id }]),
            }
        }
        Change::Rename(t) => json!([{ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": t }]),
    })
}

fn lists(data: &Value) -> Vec<Playlist> {
    let mut all: Vec<Playlist> = Vec::new();
    let mut put = |id: Option<&str>, title: String, about: &Value, count: usize| {
        if let Some(id) = id.filter(|i| known(i).is_ok() && !title.is_empty()) {
            let picture = first(about, "sources").or_else(|| first(about, "thumbnails")).map(|s| picture(&s)).unwrap_or_default();
            if all.iter().all(|p| p.place != Place::YouTube(id.into())) {
                all.push(Playlist { place: Place::YouTube(id.into()), title, entries: vec![], count, picture, editable: false });
            }
        }
    };
    let number = |t: &str| t.split_whitespace().next().and_then(|n| n.replace(['.', ','], "").parse().ok());
    find(&data["contents"], "lockupViewModel", &mut |v| {
        if v["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST" {
            let mut count = None;
            texts(&v["contentImage"], &mut |t| count = count.or(number(t)));
            put(v["contentId"].as_str(), v["metadata"]["lockupMetadataViewModel"]["title"]["content"].as_str().unwrap_or("").into(), &v["contentImage"], count.unwrap_or(0));
        }
    });
    find(&data["contents"], "gridPlaylistRenderer", &mut |v| put(v["playlistId"].as_str(), words(&v["title"]), v, number(&words(&v["videoCountShortText"])).unwrap_or(0)));
    all
}

/// What the page shows.
fn data(html: &str) -> Result<Value, String> {
    let data = ["var ytInitialData = ", "window[\"ytInitialData\"] = "].iter().find_map(|m| html.split_once(m)).ok_or_else(|| if html.contains("accounts.google.com") { SIGNED_OUT } else { CHANGED })?.1;
    // the script goes on after it
    let data: Value = serde_json::Deserializer::from_str(data).into_iter().next().and_then(Result::ok).ok_or(CHANGED)?;
    if data["responseContext"]["mainAppWebResponseContext"]["loggedOut"] == true || html.contains("\"LOGGED_IN\":false") {
        return Err(SIGNED_OUT.into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page() {
        let html = r#"<script>var ytInitialData = {"responseContext":{"mainAppWebResponseContext":{"loggedOut":false}},"contents":{"grid":[
            {"richItemRenderer":{"content":{"lockupViewModel":{"contentId":"abcdefghi_1","contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentImage":{"thumbnailViewModel":{"image":{"sources":[{"url":"https://i/s","width":168},{"url":"https://i/m","width":336},{"url":"https://i/l","width":720}]},"overlays":[{"thumbnailOverlayBadgeViewModel":{"thumbnailBadges":[{"thumbnailBadgeViewModel":{"text":"1:02:03"}}]}}]}},"metadata":{"lockupMetadataViewModel":{"title":{"content":"One"},"metadata":{"contentMetadataViewModel":{"metadataRows":[{"metadataParts":[{"text":{"content":"Channel"}}]},{"metadataParts":[{"text":{"content":"1M views"}}]}]}}}}}}}},
            {"richItemRenderer":{"content":{"adSlotRenderer":{"x":{"videoRenderer":{"videoId":"adadadadada","title":{"simpleText":"Ad"}}}}}}},
            {"lockupViewModel":{"contentId":"PLabcdefghi","contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST"}},
            {"videoRenderer":{"videoId":"abcdefghi-2","title":{"runs":[{"text":"Tw"},{"text":"o"}]},"ownerText":{"runs":[{"text":"C"}]},"lengthText":{"simpleText":"4:05"},"thumbnail":{"thumbnails":[{"url":"https://i/2","width":120}]}}},
            {"videoRenderer":{"videoId":"abcdefghi-2","title":{"simpleText":"again"}}},
            {"videoRenderer":{"videoId":"../../../ab","title":{"simpleText":"no id"}}}]}};</script><script>more()</script>"#;
        let v = videos(&data(html).unwrap());
        assert_eq!(v, [
            Video { url: "https://www.youtube.com/watch?v=abcdefghi_1".into(), title: "One".into(), channel: "Channel".into(), about: "1M views".into(), duration: 3723.0, picture: "https://i/m".into(), ..Default::default() },
            Video { url: "https://www.youtube.com/watch?v=abcdefghi-2".into(), title: "Two".into(), channel: "C".into(), duration: 245.0, picture: "https://i/2".into(), ..Default::default() },
        ]);
    }

    #[test]
    fn signed_out_or_changed() {
        let out = r#"<script>var ytInitialData = {"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}};"#;
        assert_eq!(data(out), Err(SIGNED_OUT.into()));
        assert_eq!(data(r#"<a href="https://accounts.google.com/ServiceLogin">"#), Err(SIGNED_OUT.into()));
        assert_eq!(data("<html>"), Err(CHANGED.into()));
        assert_eq!(data("var ytInitialData = {broken"), Err(CHANGED.into()));
    }

    #[test]
    fn a_playlist() {
        let page = json!({"metadata":{"playlistMetadataRenderer":{"title":"Mix"}},"contents":{"playlistVideoListRenderer":{"contents":[
            {"playlistVideoRenderer":{"videoId":"abcdefghi_1","setVideoId":"S1","title":{"runs":[{"text":"One"}]},"shortBylineText":{"runs":[{"text":"C"}]},"lengthText":{"simpleText":"1:01"}}},
            {"playlistVideoRenderer":{"videoId":"abcdefghi_1","setVideoId":"S2","title":{"runs":[{"text":"One"}]}}},
            {"playlistVideoRenderer":{"videoId":"abcdefghi_2","style":"PLAYLIST_VIDEO_RENDERER_STYLE_RECOMMENDED_VIDEO","title":{"simpleText":"no"}}},
            {"continuationItemRenderer":{"continuationEndpoint":{"commandExecutorCommand":{"commands":[{"x":1},{"continuationCommand":{"token":"MORE"}}]}}}}]},
            "sectionListRenderer":{"continuationItemRenderer":{"continuationCommand":{"token":"OTHER"}}}}});
        let p = contents("PL1", &page);
        assert_eq!((p.title.as_str(), p.count, p.editable), ("Mix", 2, true));
        assert_eq!((p.entries[0].artist.as_str(), p.entries[0].length, p.entries[1].set_id.as_str()), ("C", 61.0, "S2"));
        assert_eq!(p.picture, "https://i.ytimg.com/vi/abcdefghi_1/mqdefault.jpg");
        assert_eq!(continuation(&page["contents"]).as_deref(), Some("MORE"));
        let next = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[{"playlistVideoRenderer":{"videoId":"abcdefghi_3"}}]}}]});
        assert_eq!(continuation(&next), None);
        // of somebody else
        assert!(!contents("PL1", &json!({"contents":{"playlistVideoRenderer":{"videoId":"abcdefghi_1"}}})).editable);
        assert!(contents("PL1", &json!({"contents":{},"header":{"x":{"deletePlaylistEndpoint":{}}}})).editable);
    }

    #[test]
    fn their_playlists() {
        let l = lists(&json!({"contents":[
            {"lockupViewModel":{"contentId":"PLab-1","contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST","contentImage":{"collectionThumbnailViewModel":{"primaryThumbnail":{"thumbnailViewModel":{"image":{"sources":[{"url":"https://i/1","width":480}]},"overlays":[{"text":"1,234 videos"}]}}}},"metadata":{"lockupMetadataViewModel":{"title":{"content":"Mine"}}}}},
            {"lockupViewModel":{"contentId":"abcdefghi_1","contentType":"LOCKUP_CONTENT_TYPE_VIDEO"}},
            {"lockupViewModel":{"contentId":"PL&x=1","contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST","metadata":{"lockupMetadataViewModel":{"title":{"content":"bad"}}}}},
            {"gridPlaylistRenderer":{"playlistId":"LL","title":{"simpleText":"Liked"},"videoCountShortText":{"simpleText":"7"}}}]}));
        assert_eq!(l.iter().map(|p| (p.title.as_str(), p.count, p.picture.as_str())).collect::<Vec<_>>(), [("Mine", 1234, "https://i/1"), ("Liked", 7, "")]);
    }

    #[test]
    fn changes() {
        let e = |s: &str| Entry { uri: "https://youtu.be/abcdefghi_1".into(), set_id: s.into(), ..Default::default() };
        assert_eq!(actions(&Change::Remove(e("S"))).unwrap()[0]["setVideoId"], "S");
        assert_eq!(actions(&Change::Remove(e(""))).unwrap()[0]["removedVideoId"], "abcdefghi_1");
        assert_eq!(actions(&Change::Move(e("A"), Some(e("B")), e("C"))).unwrap()[0]["movedSetVideoIdPredecessor"], "B");
        assert_eq!(actions(&Change::Move(e("A"), None, e("C"))).unwrap()[0]["movedSetVideoIdSuccessor"], "C");
        assert!(actions(&Change::Move(e(""), None, e("C"))).is_err());
        // sha1 of "1 sid https://www.youtube.com"
        assert_eq!(proof("sid", 1, None).split_once('_').unwrap().1.len(), 40);
        assert!(proof("sid", 1, Some("U")).ends_with("_u"));
        let html = r#"ytcfg.set({"SESSION_INDEX":"0","INNERTUBE_CLIENT_VERSION":"2.1"})"#;
        assert_eq!(config(html, "INNERTUBE_CLIENT_VERSION"), Some("2.1".into()));
    }

    #[test]
    fn lengths() {
        assert_eq!([seconds("59"), seconds("1:00"), seconds("LIVE"), seconds(""), seconds("99999999999:1")], [59.0, 60.0, 0.0, 0.0, 0.0]);
    }
}
