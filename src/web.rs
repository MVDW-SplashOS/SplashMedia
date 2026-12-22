//! Online videos, through yt-dlp: searching YouTube, and finding the streams
//! behind the address of a page. Nothing is asked before the user does.

use gtk::{gio, glib};
use serde_json::Value;
use std::ffi::OsStr;
use std::rc::Rc;

pub type Reply = Box<dyn FnOnce(Result<Vec<u8>, String>)>;
/// Runs yt-dlp with these arguments. The tests bring their own.
pub type Ask = Rc<dyn Fn(&[&str], Reply) -> Option<gio::Subprocess>>;

/// SplashOS Downloads keeps a newer copy here when the user updates it.
fn program() -> std::path::PathBuf {
    let own = glib::user_data_dir().join("splash-downloads/yt-dlp");
    if own.is_file() { own } else { "yt-dlp".into() }
}

pub fn yt_dlp() -> Ask {
    Rc::new(|args, reply| {
        let program = program();
        let mut argv: Vec<&OsStr> = vec![program.as_os_str()];
        argv.extend(["--ignore-config", "--no-warnings", "--no-progress", "--socket-timeout", "15"].map(OsStr::new));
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
    let line = stderr.lines().rev().find(|l| l.starts_with("ERROR:")).unwrap_or("").trim_start_matches("ERROR:").trim();
    if line.contains("Failed to resolve") || line.contains("Name or service not known") || line.contains("Network is unreachable") {
        return "There is no internet connection.".into();
    }
    // "[youtube] dQw4: Video unavailable"
    let line = if line.starts_with('[') { line.split_once(": ").map_or(line, |(_, l)| l) } else { line };
    let line = line.split("; please report").next().unwrap_or(line);
    if line.is_empty() { "The video could not be opened.".into() } else { line.to_string() }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Video {
    pub url: String,
    pub title: String,
    pub channel: String,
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
            url, title: s(&e["title"]), channel: s(if e["channel"].is_string() { &e["channel"] } else { &e["uploader"] }), duration: e["duration"].as_f64().unwrap_or(0.0), picture: picture.map(|p| s(&p["url"])).unwrap_or_default(),
        })
    }).collect()
}

/// Searches YouTube.
pub fn search(ask: &Ask, words: &str, done: impl FnOnce(Result<Vec<Video>, String>) + 'static) -> Option<gio::Subprocess> {
    let what = format!("ytsearch24:{words}");
    ask(&["--flat-playlist", "--dump-single-json", "--", &what], Box::new(move |r| done(r.map(|j| list(&j)))))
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
}

/// mpv's way to play a picture stream and a sound stream together.
fn edl(urls: &[String]) -> String {
    match urls {
        [one] => one.clone(),
        _ => format!("edl://{}", urls.iter().map(|u| format!("!new_stream;!no_clip;!no_chapters;%{}%{u};", u.len())).collect::<String>()),
    }
}

fn streams(json: &[u8]) -> Result<Streams, String> {
    let v: Value = serde_json::from_slice(json).map_err(|_| "The video could not be opened.".to_string())?;
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let formats = v["requested_formats"].as_array().cloned().unwrap_or_else(|| vec![v.clone()]);
    let urls: Vec<String> = formats.iter().map(|f| s(&f["url"])).collect();
    // from a site: no local files, no other protocols of mpv
    if urls.is_empty() || !urls.iter().all(|u| u.starts_with("https://") || u.starts_with("http://")) {
        return Err("There is no video on this page.".into());
    }
    let h = &formats[0]["http_headers"];
    Ok(Streams { source: edl(&urls), title: s(&v["title"]), picture: s(&v["thumbnail"]), agent: s(&h["User-Agent"]), referrer: s(&h["Referer"]) })
}

pub fn find(ask: &Ask, url: &str, quality: &str, done: impl FnOnce(Result<Streams, String>) + 'static) -> Option<gio::Subprocess> {
    let format = match quality.parse::<u32>() {
        Ok(h) => format!("bv*[height<=?{h}]+ba/b[height<=?{h}]/bv*+ba/b"),
        Err(_) => "bv*+ba/b".into(),
    };
    ask(&["--no-playlist", "--dump-single-json", "--format", &format, "--", url], Box::new(move |r| done(r.and_then(|j| streams(&j)))))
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
        assert_eq!(v, [Video { url: "https://www.youtube.com/watch?v=1".into(), title: "One".into(), channel: "C".into(), duration: 61.0, picture: "https://i/m".into() }]);
        assert!(list(b"nonsense").is_empty());

        let s = streams(br#"{"title":"T","thumbnail":"https://t","requested_formats":[{"url":"https://v","http_headers":{"User-Agent":"UA"}},{"url":"https://a/b"}]}"#).unwrap();
        assert_eq!((s.source.as_str(), s.agent.as_str()), ("edl://!new_stream;!no_clip;!no_chapters;%9%https://v;!new_stream;!no_clip;!no_chapters;%11%https://a/b;", "UA"));
        assert_eq!(streams(br#"{"title":"T","url":"https://one"}"#).unwrap().source, "https://one");
        assert!(streams(br#"{"url":"file:///etc/passwd"}"#).is_err());
        assert!(streams(b"{}").is_err());
    }

    #[test]
    fn errors() {
        assert_eq!(explain("WARNING: x\nERROR: [youtube] abc: Video unavailable\n"), "Video unavailable");
        assert_eq!(explain("ERROR: [x] a: Unable to download: Failed to resolve 'x'"), "There is no internet connection.");
        assert_eq!(explain(""), "The video could not be opened.");
    }
}
