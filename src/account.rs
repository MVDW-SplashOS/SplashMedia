//! What YouTube recommends the user, and their subscriptions. Settings →
//! Accounts signs in (Surf shows Google's page); its service
//! `com.splashos.Accounts` (SplashSettings' src/accounts.rs) hands out the
//! session. With it this reads the pages of youtube.com, as a browser does:
//! Google's API gives no recommendations.
//!
//! The session is only used for these pages. Searching and playing stay
//! anonymous (yt-dlp does not get it).

use crate::web::Video;
use gtk::prelude::*;
use gtk::{gio, glib};
use serde_json::Value;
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
const SIGNED_OUT: &str = "YouTube signed you out. Sign out and in again in Settings, under Accounts.";
const CHANGED: &str = "YouTube's page could not be read. Media Player may need an update.";

const NOT_ALLOWED: &str = "Media Player may not use your account. You can allow it in Settings, under Accounts.";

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
        let jar = Jar(glib::user_runtime_dir().join(format!("splash-player-{}-{name}", std::process::id())));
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

/// Reads a feed; on a thread, it takes a while.
pub fn read(feed: Feed) -> Result<Vec<Video>, String> {
    // YouTube renews cookies in its answers: one at a time
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let session = ask("GetSession", Some(("youtube",).to_variant()), true).map_err(|e| match gio::DBusError::remote_error(&e) {
        Some(name) if name.ends_with(".Denied") => NOT_ALLOWED.to_string(),
        _ => "The account in Settings did not answer.".into(),
    })?;
    let cookies = session.child_value(0).get::<String>().unwrap_or_default();
    let files = Jar::new("cookies", &cookies).and_then(|old| Ok((old, Jar::new("renewed", "")?)));
    let (old, new) = files.map_err(|e| e.to_string())?;
    let videos = page(feed, &old.0, &new.0)?;
    let renewed = std::fs::read_to_string(&new.0).unwrap_or_default();
    if !renewed.is_empty() && renewed != cookies {
        // (it says no when the user signed out in the meantime)
        if let Err(e) = ask("RenewSession", Some(("youtube", renewed).to_variant()), false) {
            eprintln!("splash-player: the YouTube session was not renewed: {e}");
        }
    }
    Ok(videos)
}

fn page(feed: Feed, jar: &Path, new: &Path) -> Result<Vec<Video>, String> {
    let answer = Command::new("curl")
        .args(["--silent", "--show-error", "--fail", "--location", "--compressed", "--proto", "=https", "--max-time", "25", "--max-filesize", "20000000", "--user-agent", AGENT, "--header", "Accept-Language: en", "--cookie"])
        .arg(jar).arg("--cookie-jar").arg(new).args(["--", feed.url()]).output();
    match answer {
        Err(_) => Err("YouTube needs curl, which is not installed.".into()),
        Ok(o) if !o.status.success() => Err(match o.status.code() {
            Some(5..=7) => "There is no internet connection.".into(),
            Some(28) => "YouTube took too long to answer.".into(),
            _ => "YouTube did not answer.".into(),
        }),
        Ok(o) => videos(&String::from_utf8_lossy(&o.stdout)),
    }
}

/// The videos in a page of YouTube.
fn videos(html: &str) -> Result<Vec<Video>, String> {
    let data = ["var ytInitialData = ", "window[\"ytInitialData\"] = "].iter().find_map(|m| html.split_once(m)).ok_or_else(|| if html.contains("accounts.google.com") { SIGNED_OUT } else { CHANGED })?.1;
    // the script goes on after it
    let data: Value = serde_json::Deserializer::from_str(data).into_iter().next().and_then(Result::ok).ok_or(CHANGED)?;
    if data["responseContext"]["mainAppWebResponseContext"]["loggedOut"] == true || html.contains("\"LOGGED_IN\":false") {
        return Err(SIGNED_OUT.into());
    }
    let mut found = Vec::new();
    collect(&data["contents"], &mut found);
    Ok(found)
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

/// The older shape of a card.
fn renderer(v: &Value) -> Option<Video> {
    let text = |v: &Value| match v["simpleText"].as_str() {
        Some(s) => s.to_string(),
        None => v["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect(),
    };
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
        let v = videos(html).unwrap();
        assert_eq!(v, [
            Video { url: "https://www.youtube.com/watch?v=abcdefghi_1".into(), title: "One".into(), channel: "Channel".into(), duration: 3723.0, picture: "https://i/m".into() },
            Video { url: "https://www.youtube.com/watch?v=abcdefghi-2".into(), title: "Two".into(), channel: "C".into(), duration: 245.0, picture: "https://i/2".into() },
        ]);
    }

    #[test]
    fn signed_out_or_changed() {
        let out = r#"<script>var ytInitialData = {"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}};"#;
        assert_eq!(videos(out), Err(SIGNED_OUT.into()));
        assert_eq!(videos(r#"<a href="https://accounts.google.com/ServiceLogin">"#), Err(SIGNED_OUT.into()));
        assert_eq!(videos("<html>"), Err(CHANGED.into()));
        assert_eq!(videos("var ytInitialData = {broken"), Err(CHANGED.into()));
    }

    #[test]
    fn lengths() {
        assert_eq!([seconds("59"), seconds("1:00"), seconds("LIVE"), seconds(""), seconds("99999999999:1")], [59.0, 60.0, 0.0, 0.0, 0.0]);
    }
}
