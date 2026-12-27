//! What Settings › Apps › Media has: `data/settings/` declares it,
//! Settings writes the changed values to a file, read here.

use crate::{sponsor, APP_ID};
use gtk::prelude::*;
use gtk::{gio, glib};
use serde_json::Value;
use std::path::{Path, PathBuf};

const DECLARED: &str = include_str!("../data/settings/com.splashos.Media.json");

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub gpu: bool,
    pub resume: bool,
    pub quality: String,
    /// the default browser's, when YouTube wants a sign-in
    pub cookies: bool,
    pub audio_language: String,
    pub subtitle_language: String,
    pub subtitle_size: i64,
    /// what SponsorBlock knows of a video, and is not played
    pub skip: Vec<&'static sponsor::Kind>,
    /// seconds a picture stays in a slideshow
    pub slideshow: i64,
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join(format!("splashos/settings/{APP_ID}.json"))
}

pub fn read(path: &Path) -> Prefs {
    let json = |s: &str| serde_json::from_str::<Value>(s).unwrap_or_default();
    let set = json(&std::fs::read_to_string(path).unwrap_or_default());
    let declared = json(DECLARED);
    let get = |key: &str| {
        let d = declared["groups"].as_array().into_iter().flatten().flat_map(|g| g["settings"].as_array().into_iter().flatten()).find(|s| s["key"] == key).map(|s| s["default"].clone()).unwrap_or_default();
        // of another type than declared: a damaged file
        let v = set[key].clone();
        if std::mem::discriminant(&v) == std::mem::discriminant(&d) || (d.is_null() && v.is_string()) { v } else { d }
    };
    let text = |k: &str| get(k).as_str().unwrap_or("").trim().to_string();
    Prefs {
        gpu: get("gpu").as_bool().unwrap_or(true),
        resume: get("resume").as_bool().unwrap_or(true),
        quality: text("quality"),
        cookies: get("browser-cookies").as_bool().unwrap_or(true),
        skip: sponsor::KINDS.iter().filter(|k| get(k.key).as_bool().unwrap_or(false)).collect(),
        audio_language: text("audio-language"),
        subtitle_language: text("subtitle-language"),
        subtitle_size: get("subtitle-size").as_i64().unwrap_or(100).clamp(50, 300),
        slideshow: get("slideshow").as_i64().unwrap_or(5).clamp(1, 60),
    }
}

/// Calls `f` when Settings changes something, for as long as the monitor lives.
pub fn watch(f: impl Fn(Prefs) + 'static) -> Option<gio::FileMonitor> {
    let path = path();
    let m = gio::File::for_path(&path).monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok()?;
    m.connect_changed(move |_, _, _, _| f(read(&path)));
    Some(m)
}

impl Prefs {
    /// As mpv options.
    pub fn options(&self) -> Vec<(&'static str, String)> {
        vec![
            ("hwdec", if self.gpu { "auto-safe" } else { "no" }.into()),
            ("alang", self.audio_language.clone()),
            ("slang", self.subtitle_language.clone()),
            ("sub-scale", format!("{}", self.subtitle_size as f64 / 100.0)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        let p = std::env::temp_dir().join(format!("splash-media-prefs-{}.json", std::process::id()));
        let d = read(&p);
        assert_eq!((d.gpu, d.resume, d.quality.as_str(), d.subtitle_size), (true, true, "1080", 100));
        let skips = |p: &Prefs| p.skip.iter().map(|k| k.category).collect::<Vec<_>>();
        assert_eq!(skips(&d), ["sponsor"]);
        // all of them can be chosen
        assert!(sponsor::KINDS.iter().all(|k| DECLARED.contains(&format!("\"{}\"", k.key))));
        std::fs::write(&p, r#"{"gpu": false, "resume": "yes", "subtitle-size": 9000, "subtitle-language": " nl ", "skip-sponsors": false, "skip-intros": true, "skip-filler": 1}"#).unwrap();
        let s = read(&p);
        assert_eq!(skips(&s), ["intro"]);
        assert_eq!((s.gpu, s.resume, s.subtitle_size, s.subtitle_language.as_str()), (false, true, 300, "nl"));
        assert!(s.options().contains(&("sub-scale", "3".into())));
        let _ = std::fs::remove_file(p);
    }
}
