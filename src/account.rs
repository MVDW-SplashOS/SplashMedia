//! What YouTube recommends the user, their subscriptions and their playlists. Settings →
//! Accounts signs in (Surf shows Google's page); its service
//! `com.splashos.Accounts` (SplashSettings' src/accounts.rs) hands out the
//! session. With it this reads the pages of youtube.com, as a browser does:
//! Google's API gives no recommendations.
//!
//! Changing a playlist is what YouTube's own website sends for it.
//!
//! The session is only used for this. Searching and playing do
//! without it (yt-dlp does not get it; see web.rs).

use crate::playlists::{Entry, Place, Playlist};
use crate::web::Video;
use gtk::prelude::*;
use gtk::{gio, glib};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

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

const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";
const SITE: &str = "https://www.youtube.com";
const SIGNED_OUT: &str = "YouTube signed you out. Sign out and in again in Settings, under Accounts.";
const CHANGED: &str = "YouTube's page could not be read. Media may need an update.";

const NOT_ALLOWED: &str = "Media may not use your account. You can allow it in Settings, under Accounts.";

/// Asks the accounts service. It may have to ask the user: `patient`.
fn ask(method: &str, args: Option<glib::Variant>, patient: bool) -> Result<glib::Variant, glib::Error> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    bus.call_sync(Some("com.splashos.Accounts"), "/com/splashos/Accounts", "com.splashos.Accounts1", method, args.as_ref(), None, gio::DBusCallFlags::NONE, if patient { i32::MAX } else { 5000 }, gio::Cancellable::NONE)
}

/// Whether there is a YouTube account; on a thread, as it can take a moment.
pub fn signed_in() -> bool {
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
    let session = ask("GetSession", Some(("youtube",).to_variant()), true).map_err(|e| match gio::DBusError::remote_error(&e) {
        Some(name) if name.ends_with(".Denied") => NOT_ALLOWED.to_string(),
        _ => "The account in Settings did not answer.".into(),
    })?;
    let first = session.child_value(0).get::<String>().unwrap_or_default();
    let files = Jar::new("cookies", &first).and_then(|old| Ok((old, Jar::new("renewed", "")?)));
    let (cookies, renewed) = files.map_err(|e| e.to_string())?;
    let s = Session { cookies, renewed, first };
    let r = f(&s)?;
    let now = s.text();
    if now != s.first {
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
                Some(5..=7) => "There is no internet connection.",
                Some(28) => "YouTube took too long to answer.",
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
pub fn read(feed: Feed) -> Result<Vec<Video>, String> {
    with(|s| Ok(videos(&s.page(feed.url())?.1)))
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

/// An id goes into an address: nothing else may.
fn known(id: &str) -> Result<&str, String> {
    let ok = (2..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    if ok { Ok(id) } else { Err("That is no playlist of YouTube.".into()) }
}

/// Calls `f` with everything called `name`.
fn find(v: &Value, name: &str, f: &mut impl FnMut(&Value)) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| find(v, name, f)),
        Value::Object(o) => o.iter().for_each(|(k, v)| if k == name { f(v) } else { find(v, name, f) }),
        _ => {}
    }
}

fn first(v: &Value, name: &str) -> Option<Value> {
    let mut r = None;
    find(v, name, &mut |v| {
        r.get_or_insert_with(|| v.clone());
    });
    r
}

/// Where the rest of the list is.
fn continuation(v: &Value) -> Option<String> {
    let mut last = None;
    for name in ["continuationItemRenderer", "continuationItemViewModel"] {
        // the page has others too: of the comments, of what it recommends
        let within = first(v, "playlistVideoListRenderer").or_else(|| first(v, "continuationItems")).or_else(|| first(v, "itemSectionRenderer")).unwrap_or_default();
        find(&within, name, &mut |c| last = first(c, "continuationCommand").and_then(|c| c["token"].as_str().map(String::from)).or(last.take()));
    }
    last
}

fn contents(id: &str, data: &Value) -> Playlist {
    let mut all = Vec::new();
    entries(&data["contents"], &mut all);
    let title = first(&data["metadata"], "playlistMetadataRenderer").and_then(|m| m["title"].as_str().map(String::from)).or_else(|| first(&data["header"], "pageTitle").and_then(|t| t.as_str().map(String::from))).unwrap_or_default();
    // an empty one of the user has the button that deletes it
    let editable = id != "LL" && (all.iter().any(|e| !e.set_id.is_empty()) || ["isEditable", "editableDetails"].iter().any(|k| first(data, k).is_some_and(|v| v != false)) || first(data, "deletePlaylistEndpoint").or_else(|| first(data, "deletePlaylistServiceEndpoint")).is_some());
    Playlist { place: Place::YouTube(id.into()), title, count: all.len(), picture: all.first().map(Entry::art).unwrap_or_default(), entries: all, editable }
}

/// The videos of a playlist's page, in order. The same one can be in it twice.
fn entries(v: &Value, all: &mut Vec<Entry>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| entries(v, all)),
        Value::Object(o) => {
            for (k, v) in o {
                let video = match k.as_str() {
                    "lockupViewModel" => lockup(v),
                    // what YouTube recommends below it
                    "playlistVideoRenderer" if v["style"] == "PLAYLIST_VIDEO_RENDERER_STYLE_RECOMMENDED_VIDEO" => None,
                    "playlistVideoRenderer" => renderer(v),
                    _ => {
                        entries(v, all);
                        continue;
                    }
                };
                if let Some(e) = video {
                    let set_id = first(v, "setVideoId").and_then(|s| s.as_str().map(String::from)).unwrap_or_default();
                    all.push(Entry { set_id, ..Entry::from(&e) });
                }
            }
        }
        _ => {}
    }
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

impl From<&Video> for Entry {
    fn from(v: &Video) -> Entry {
        Entry { uri: v.url.clone(), title: v.title.clone(), artist: v.channel.clone(), length: v.duration, picture: v.picture.clone(), ..Default::default() }
    }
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

fn videos(data: &Value) -> Vec<Video> {
    let mut found = Vec::new();
    collect(&data["contents"], &mut found);
    found
}

fn collect(v: &Value, found: &mut Vec<Video>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| collect(v, found)),
        Value::Object(o) => {
            for (k, v) in o {
                let video = match k.as_str() {
                    "adSlotRenderer" => continue,
                    "lockupViewModel" => lockup(v),
                    "videoRenderer" | "gridVideoRenderer" => renderer(v),
                    _ => {
                        collect(v, found);
                        continue;
                    }
                };
                if let Some(video) = video.filter(|v| found.iter().all(|f| f.url != v.url)) {
                    found.push(video);
                }
            }
        }
        _ => {}
    }
}

/// The address of a video, if `id` is one.
fn address(id: &Value) -> Option<String> {
    let id = id.as_str()?;
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| format!("https://www.youtube.com/watch?v={id}"))
}

/// A picture large enough for a card, or the largest.
fn picture(all: &Value) -> String {
    let all: Vec<&Value> = all.as_array().into_iter().flatten().collect();
    let width = |p: &&&Value| p["width"].as_i64().unwrap_or(0);
    let p = all.iter().filter(|p| width(p) >= 320).min_by_key(width).or(all.iter().max_by_key(width));
    p.and_then(|p| p["url"].as_str()).unwrap_or("").to_string()
}

/// "1:02:03" in seconds; 0 for "LIVE".
fn seconds(s: &str) -> f64 {
    s.trim().split(':').try_fold(0u32, |t, p| p.parse::<u32>().ok().and_then(|p| t.checked_mul(60)?.checked_add(p))).unwrap_or(0).into()
}

fn lockup(v: &Value) -> Option<Video> {
    if v["contentType"].as_str().is_some_and(|t| t != "LOCKUP_CONTENT_TYPE_VIDEO") {
        return None;
    }
    let thumbnail = &v["contentImage"]["thumbnailViewModel"];
    let about = &v["metadata"]["lockupMetadataViewModel"];
    let first = &about["metadata"]["contentMetadataViewModel"]["metadataRows"][0]["metadataParts"][0]["text"]["content"];
    let mut length = 0.0;
    texts(&thumbnail["overlays"], &mut |t| length = f64::max(length, seconds(t)));
    Some(Video { url: address(&v["contentId"])?, title: about["title"]["content"].as_str()?.into(), channel: first.as_str().unwrap_or("").into(), duration: length, picture: picture(&thumbnail["image"]["sources"]) })
}

/// Every "text" in it.
fn texts(v: &Value, f: &mut impl FnMut(&str)) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| texts(v, f)),
        Value::Object(o) => o.iter().for_each(|(k, v)| match v.as_str() {
            Some(s) if k == "text" => f(s),
            _ => texts(v, f),
        }),
        _ => {}
    }
}

fn words(v: &Value) -> String {
    match v["simpleText"].as_str() {
        Some(s) => s.to_string(),
        None => v["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect(),
    }
}

/// The older shape of a card.
fn renderer(v: &Value) -> Option<Video> {
    let text = words;
    let channel = ["ownerText", "shortBylineText", "longBylineText"].iter().map(|k| text(&v[k])).find(|t| !t.is_empty()).unwrap_or_default();
    Some(Video { url: address(&v["videoId"])?, title: text(&v["title"]), channel, duration: seconds(&text(&v["lengthText"])), picture: picture(&v["thumbnail"]["thumbnails"]) })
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
            Video { url: "https://www.youtube.com/watch?v=abcdefghi_1".into(), title: "One".into(), channel: "Channel".into(), duration: 3723.0, picture: "https://i/m".into() },
            Video { url: "https://www.youtube.com/watch?v=abcdefghi-2".into(), title: "Two".into(), channel: "C".into(), duration: 245.0, picture: "https://i/2".into() },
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
