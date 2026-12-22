//! What was watched, heard and looked at, and where it stopped: `~/.local/share/splash-media/
//! history.json`, newest first.

use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

/// As many as are kept.
const MOST: usize = 200;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Entry {
    /// what mpv plays: a file:// or https:// address
    pub uri: String,
    pub title: String,
    pub position: f64,
    pub duration: f64,
    /// address of a picture (online videos)
    pub picture: String,
    pub subtitle: String,
    /// id of the channel (online videos)
    pub channel: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Kind {
    #[default]
    Video,
    /// a folder of music
    Album,
    /// a file, or a playlist's address
    Playlist,
    Picture,
}

const KINDS: [(Kind, &str); 4] = [(Kind::Video, "video"), (Kind::Album, "album"), (Kind::Playlist, "playlist"), (Kind::Picture, "picture")];

impl Entry {
    /// Started and not finished: worth going on with.
    pub fn unfinished(&self) -> bool {
        self.duration > 60.0 && self.position > 10.0 && self.position < self.duration * 0.95
    }
}

pub struct History {
    path: PathBuf,
    entries: RefCell<Vec<Entry>>,
    pub enabled: Cell<bool>,
}

impl History {
    pub fn open(path: PathBuf) -> History {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let entries = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        let n = |v: &Value| v.as_f64().unwrap_or(0.0);
        let entries = entries.iter().map(|e| Entry { uri: s(&e["uri"]), title: s(&e["title"]), position: n(&e["position"]), duration: n(&e["duration"]), picture: s(&e["picture"]), subtitle: s(&e["subtitle"]), channel: s(&e["channel"]), kind: KINDS.iter().find(|k| e["kind"] == k.1).map_or(Kind::Video, |k| k.0) }).filter(|e| !e.uri.is_empty()).collect();
        History { path, entries: RefCell::new(entries), enabled: Cell::new(true) }
    }

    pub fn put(&self, e: Entry) {
        if !self.enabled.get() || e.uri.is_empty() {
            return;
        }
        let mut all = self.entries.borrow_mut();
        all.retain(|o| o.uri != e.uri);
        all.insert(0, e);
        all.truncate(MOST);
        drop(all);
        self.save();
    }

    /// Gives what was there, and at which place, for `put_back`.
    pub fn forget(&self, uri: &str) -> Option<(usize, Entry)> {
        let at = self.entries.borrow().iter().position(|e| e.uri == uri)?;
        let e = self.entries.borrow_mut().remove(at);
        self.save();
        Some((at, e))
    }

    pub fn put_back(&self, (at, e): (usize, Entry)) {
        {
            let mut all = self.entries.borrow_mut();
            // seen again in the meantime
            if all.iter().any(|o| o.uri == e.uri) {
                return;
            }
            let at = at.min(all.len());
            all.insert(at, e);
        }
        self.save();
    }

    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
        self.save();
    }

    /// Where to go on with `uri`.
    pub fn position(&self, uri: &str) -> Option<f64> {
        if !self.enabled.get() {
            return None;
        }
        self.entries.borrow().iter().find(|e| e.uri == uri && e.unfinished()).map(|e| e.position)
    }

    pub fn unfinished(&self) -> Vec<Entry> {
        self.entries.borrow().iter().filter(|e| e.unfinished()).cloned().collect()
    }

    /// Everything else, the last one first.
    pub fn seen(&self) -> Vec<Entry> {
        self.entries.borrow().iter().filter(|e| !e.unfinished()).cloned().collect()
    }

    fn save(&self) {
        let all: Vec<Value> = self.entries.borrow().iter().map(|e| json!({ "uri": e.uri, "title": e.title, "position": e.position, "duration": e.duration, "picture": e.picture, "subtitle": e.subtitle, "channel": e.channel, "kind": KINDS.iter().find(|k| k.0 == e.kind).map_or("video", |k| k.1) })).collect();
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        // only the user's business
        if let Err(e) = glib::file_set_contents_full(&self.path, Value::from(all).to_string().as_bytes(), glib::FileSetContentsFlags::CONSISTENT, 0o600) {
            eprintln!("splash-media: {}: {e}", self.path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers() {
        let path = std::env::temp_dir().join(format!("splash-media-history-{}/h.json", std::process::id()));
        let e = |uri: &str, position| Entry { uri: uri.into(), title: "T".into(), position, duration: 1000.0, ..Default::default() };
        let h = History::open(path.clone());
        h.put(e("a", 100.0));
        h.put(e("b", 990.0));
        h.put(e("c", 3.0));
        h.put(e("a", 200.0));
        let h = History::open(path.clone());
        assert_eq!((h.position("a"), h.position("b"), h.position("c"), h.position("d")), (Some(200.0), None, None, None));
        assert_eq!(h.unfinished(), [e("a", 200.0)]);
        assert_eq!(h.seen().iter().map(|e| e.uri.as_str()).collect::<Vec<_>>(), ["c", "b"]);
        h.put(Entry { kind: Kind::Album, ..e("d", 0.0) });
        assert_eq!(History::open(path.clone()).seen()[0].kind, Kind::Album);
        h.forget("a");
        assert!(h.unfinished().is_empty());
        h.enabled.set(false);
        h.put(e("a", 100.0));
        h.enabled.set(true);
        assert_eq!(h.position("a"), None);
        std::fs::write(&path, "[{]").unwrap();
        assert!(History::open(path.clone()).unfinished().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn put_back_and_switched_off() {
        let dir = std::env::temp_dir().join(format!("splash-media-back-{}", std::process::id()));
        let h = History::open(dir.join("h.json"));
        h.put(Entry { uri: "file:///a".into(), position: 60.0, duration: 600.0, ..Default::default() });
        assert_eq!(h.position("file:///a"), Some(60.0));
        let gone = h.forget("file:///a").unwrap();
        h.put_back(gone.clone());
        h.put_back(gone);
        assert_eq!(h.unfinished().len(), 1);
        h.enabled.set(false);
        assert_eq!(h.position("file:///a"), None);
        // nowhere to write: it is told, and goes on
        std::fs::write(dir.join("file"), "").unwrap();
        let h = History::open(dir.join("file/h.json"));
        h.put(Entry { uri: "file:///b".into(), ..Default::default() });
        assert_eq!(h.seen().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
