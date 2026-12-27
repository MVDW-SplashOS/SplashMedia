//! SponsorBlock: the parts of a YouTube video that other viewers marked as
//! advertising, and the like. It is asked with the first four characters of
//! the SHA-256 of the video, and answers for all videos that begin so: it does
//! not hear which one is played.

use gtk::glib;
use serde_json::Value;
use std::process::{Command, Stdio};

const SITE: &str = "https://sponsor.ajay.app";

/// What can be skipped.
#[derive(Debug, PartialEq)]
pub struct Kind {
    /// in Media's settings
    pub key: &'static str,
    /// what SponsorBlock calls it
    pub category: &'static str,
    pub name: &'static str,
    /// in the seek bar, as SponsorBlock's own extension has them
    pub colour: (f64, f64, f64),
}

const fn kind(key: &'static str, category: &'static str, name: &'static str, c: u32) -> Kind {
    Kind { key, category, name, colour: ((c >> 16) as f64 / 255.0, (c >> 8 & 255) as f64 / 255.0, (c & 255) as f64 / 255.0) }
}

pub static KINDS: [Kind; 8] = [
    kind("skip-sponsors", "sponsor", "Sponsor", 0x00d400),
    kind("skip-self-promotion", "selfpromo", "Self-Promotion", 0xffff00),
    kind("skip-reminders", "interaction", "Reminder to Subscribe", 0xcc00ff),
    kind("skip-intros", "intro", "Intro", 0x00ffff),
    kind("skip-endings", "outro", "Ending", 0x0202ed),
    kind("skip-previews", "preview", "Preview or Recap", 0x008fd6),
    kind("skip-non-music", "music_offtopic", "Part Without Music", 0xff9900),
    kind("skip-filler", "filler", "Filler", 0x7300ff),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub from: f64,
    pub to: f64,
    pub kind: &'static Kind,
}

/// The video of a YouTube address.
pub fn video(url: &str) -> Option<&str> {
    let (host, path) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?.split_once('/')?;
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).or_else(|| host.strip_prefix("music.")).unwrap_or(host);
    let (path, query) = path.split('#').next()?.split_once('?').unwrap_or((path, ""));
    let id = match (host, path.split_once('/')) {
        ("youtu.be", _) => path,
        ("youtube.com", None) if path == "watch" => query.split('&').find_map(|q| q.strip_prefix("v="))?,
        ("youtube.com" | "youtube-nocookie.com", Some(("shorts" | "live" | "embed", id))) => id.trim_end_matches('/'),
        _ => return None,
    };
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(id)
}

/// Asks SponsorBlock; on a thread. Nothing, also when it does not answer: a
/// video plays without it.
pub fn find(id: &str, kinds: &[&'static Kind]) -> Vec<Part> {
    let Some(hash) = glib::compute_checksum_for_string(glib::ChecksumType::Sha256, id).filter(|_| !kinds.is_empty()) else { return Vec::new() };
    let wanted: Vec<String> = kinds.iter().map(|k| format!("category={}", k.category)).collect();
    let answer = Command::new("curl")
        .args(["--silent", "--fail", "--compressed", "--proto", "=https", "--max-time", "15", "--max-filesize", "5000000", "--user-agent", "SplashMedia", "--"])
        .arg(format!("{SITE}/api/skipSegments/{}?actionType=skip&{}", &hash[..4], wanted.join("&")))
        .stdin(Stdio::null()).stderr(Stdio::null()).output();
    answer.map(|o| parts(&o.stdout, id, kinds)).unwrap_or_default()
}

fn parts(json: &[u8], id: &str, kinds: &[&'static Kind]) -> Vec<Part> {
    let v: Value = serde_json::from_slice(json).unwrap_or_default();
    let own = v.as_array().into_iter().flatten().filter(|v| v["videoID"] == id).flat_map(|v| v["segments"].as_array().into_iter().flatten());
    let mut all: Vec<Part> = own.filter_map(|s| {
        let kind = kinds.iter().find(|k| s["category"] == k.category)?;
        let (from, to) = (s["segment"][0].as_f64()?, s["segment"][1].as_f64()?);
        (s["actionType"] == "skip" && from >= 0.0 && to - from >= 0.5).then_some(Part { from, to, kind })
    }).collect();
    all.sort_by(|a, b| a.from.total_cmp(&b.from));
    all
}

/// Where to go on from `at`, when that is in one of these: past it, and past
/// those that follow at once. With which they are.
pub fn past(parts: &[Part], skip: impl Fn(usize) -> bool, at: f64) -> Option<(f64, Vec<usize>)> {
    let (mut to, mut over) = (at, Vec::new());
    for (i, p) in parts.iter().enumerate().filter(|(i, _)| skip(*i)) {
        // (they are in order)
        let near = if over.is_empty() { at } else { to + 0.5 };
        // (a seek may end just before it)
        if p.from <= near && p.to > to + 0.3 {
            to = p.to;
            over.push(i);
        }
    }
    (!over.is_empty()).then_some((to, over))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for u in ["https://www.youtube.com/watch?v=abcdefghi_9", "https://m.youtube.com/watch?list=PL&v=abcdefghi_9&t=3", "https://youtu.be/abcdefghi_9?t=3", "https://www.youtube.com/shorts/abcdefghi_9", "https://music.youtube.com/watch?v=abcdefghi_9#x"] {
            assert_eq!(video(u), Some("abcdefghi_9"), "{u}");
        }
        for u in ["https://www.youtube.com/watch?v=1", "https://www.youtube.com/@abcdefghi_9", "https://notyoutube.com/watch?v=abcdefghi_9", "https://www.youtube.com/watch?v=abcdefghi%9", "file:///watch?v=abcdefghi_9", ""] {
            assert_eq!(video(u), None, "{u}");
        }
    }

    #[test]
    fn answers() {
        let json = br#"[{"videoID":"other","segments":[{"category":"sponsor","actionType":"skip","segment":[1,9]}]},
            {"videoID":"mine","segments":[{"category":"intro","actionType":"skip","segment":[40,50]},{"category":"sponsor","actionType":"skip","segment":[20.5,30]},
            {"category":"sponsor","actionType":"mute","segment":[60,70]},{"category":"sponsor","actionType":"skip","segment":[9,3]},{"category":"sponsor","actionType":"skip","segment":["a"]}]}]"#;
        let of = |k: &[&'static Kind]| parts(json, "mine", k).iter().map(|p| (p.from, p.to, p.kind.name)).collect::<Vec<_>>();
        assert_eq!(of(&[&KINDS[0]]), [(20.5, 30.0, "Sponsor")]);
        assert_eq!(of(&[&KINDS[0], &KINDS[3]]), [(20.5, 30.0, "Sponsor"), (40.0, 50.0, "Intro")]);
        assert!(parts(b"Not Found", "mine", &[&KINDS[0]]).is_empty());
    }

    #[test]
    fn skipping() {
        let p = |from, to| Part { from, to, kind: &KINDS[0] };
        let all = [p(10.0, 20.0), p(12.0, 15.0), p(20.2, 30.0), p(50.0, 60.0)];
        assert_eq!(past(&all, |_| true, 9.9), None);
        assert_eq!(past(&all, |_| true, 10.1), Some((30.0, vec![0, 2])));
        assert_eq!(past(&all, |i| i != 0, 13.0), Some((15.0, vec![1])));
        assert_eq!(past(&all, |_| true, 30.0), None);
        assert_eq!(past(&all, |_| true, 29.9), None);
        assert_eq!(past(&all, |_| true, 55.0), Some((60.0, vec![3])));
        assert_eq!(past(&all, |i| i != 3, 55.0), None);
    }
}
