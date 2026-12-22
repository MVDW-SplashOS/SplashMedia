//! Playlists on this computer: m3u8 files in Music/Playlists, which other
//! players read too. What this does not know in a file stays in it.

use crate::library::{self, natural};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::path::{Path, PathBuf};

const LARGEST: u64 = 8 << 20;
const MOST: usize = 10_000;

/// One thing in a playlist.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub uri: String,
    pub title: String,
    pub artist: String,
    /// seconds; 0 when it is not known
    pub length: f64,
    /// address of a picture (online videos)
    pub picture: String,
    /// YouTube's number for this place in the playlist
    pub set_id: String,
    /// lines of the file above it that are not ours
    pub other: Vec<String>,
}

impl Entry {
    pub fn file(path: &Path) -> Entry {
        Entry { uri: gio::File::for_path(path).uri().into(), title: library::title(path), ..Default::default() }
    }

    pub fn path(&self) -> Option<PathBuf> {
        gio::File::for_uri(&self.uri).path()
    }

    /// The video's id, if this is one of YouTube.
    pub fn youtube(&self) -> Option<&str> {
        let rest = self.uri.strip_prefix("https://")?;
        let id = rest.strip_prefix("youtu.be/").or_else(|| rest.strip_prefix("www.youtube.com/watch?v=")).or_else(|| rest.strip_prefix("youtube.com/watch?v="))?;
        let id = id.split(['&', '?', '#']).next()?;
        (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))).then_some(id)
    }

    /// Where its picture comes from: a file or an address.
    pub fn art(&self) -> String {
        match self.youtube() {
            Some(id) if self.picture.is_empty() => format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"),
            _ => self.picture.clone(),
        }
    }
}

/// Where a playlist is kept.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    File(PathBuf),
    YouTube(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playlist {
    pub place: Place,
    pub title: String,
    pub entries: Vec<Entry>,
    /// how many there are, also when `entries` were not read
    pub count: usize,
    /// of the first one, or YouTube's
    pub picture: String,
    pub editable: bool,
}

/// What a playlist may have in it: files, and streams of the network. Not
/// the other protocols of mpv.
pub fn allowed(uri: &str) -> bool {
    uri.split_once("://").is_some_and(|(s, _)| ["file", "https", "http", "rtsp", "rtsps", "rtmp", "rtmps", "srt", "udp", "rtp"].contains(&s.to_ascii_lowercase().as_str()))
}

fn line(s: &str) -> String {
    s.replace(['\n', '\r'], " ").trim().to_string()
}

fn parse(text: &str, dir: &Path) -> (Option<String>, Vec<Entry>) {
    let (mut name, mut all, mut e) = (None, Vec::new(), Entry::default());
    for l in text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(t) = l.strip_prefix("#PLAYLIST:") {
            name = Some(t.trim().to_string()).filter(|t| !t.is_empty());
        } else if let Some(i) = l.strip_prefix("#EXTINF:") {
            // "61 key=value,Title"
            let (time, title) = i.split_once(',').unwrap_or((i, ""));
            e.length = time.split_whitespace().next().and_then(|t| t.parse::<f64>().ok()).filter(|t| t.is_finite()).unwrap_or(0.0).max(0.0);
            e.title = title.trim().into();
        } else if let Some(a) = l.strip_prefix("#EXTART:") {
            e.artist = a.trim().into();
        } else if let Some(p) = l.strip_prefix("#EXTIMG:") {
            e.picture = p.trim().into();
        } else if l.starts_with("#EXTM3U") {
        } else if l.starts_with('#') {
            e.other.push(l.into());
        } else {
            e.uri = if l.contains("://") { l.into() } else { gio::File::for_path(dir.join(l)).uri().into() };
            let done = std::mem::take(&mut e);
            if allowed(&done.uri) && all.len() < MOST {
                all.push(done);
            }
        }
    }
    (name, all)
}

fn text(title: &str, entries: &[Entry]) -> String {
    let mut t = format!("#EXTM3U\n#PLAYLIST:{}\n", line(title));
    for e in entries {
        e.other.iter().for_each(|o| t.push_str(&format!("{o}\n")));
        let length = if e.length > 0.0 { e.length.round() as i64 } else { -1 };
        t.push_str(&format!("#EXTINF:{length},{}\n", line(&e.title)));
        if !e.artist.is_empty() {
            t.push_str(&format!("#EXTART:{}\n", line(&e.artist)));
        }
        if !e.picture.is_empty() {
            t.push_str(&format!("#EXTIMG:{}\n", line(&e.picture)));
        }
        // paths, which every player reads; a strange one as an address
        let path = e.path().and_then(|p| p.to_str().map(String::from)).filter(|p| !p.contains(['\n', '\r', '#']) && !p.contains("://") && p.trim() == p);
        t.push_str(&format!("{}\n", path.unwrap_or_else(|| line(&e.uri))));
    }
    t
}

/// The folder with the playlists.
#[derive(Clone, Debug)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn all(&self) -> Vec<Playlist> {
        let files = std::fs::read_dir(&self.0).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u")));
        let mut all: Vec<Playlist> = files.filter_map(|p| self.read(&p).ok()).collect();
        all.sort_by(|a, b| natural(&a.title, &b.title));
        all
    }

    pub fn read(&self, path: &Path) -> Result<Playlist, String> {
        if path.metadata().map_err(|e| e.to_string())?.len() > LARGEST {
            return Err("The playlist is too large.".into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let (name, entries) = parse(&String::from_utf8_lossy(&bytes), path.parent().unwrap_or(Path::new("/")));
        Ok(Playlist {
            title: name.unwrap_or_else(|| library::title(path)),
            count: entries.len(),
            picture: entries.first().map(Entry::art).unwrap_or_default(),
            entries,
            place: Place::File(path.into()),
            editable: true,
        })
    }

    pub fn write(&self, path: &Path, title: &str, entries: &[Entry]) -> Result<(), String> {
        std::fs::create_dir_all(&self.0).map_err(|e| e.to_string())?;
        glib::file_set_contents(path, text(title, entries).as_bytes()).map_err(|e| e.message().to_string())
    }

    /// A free file name that looks like the title.
    fn free(&self, title: &str) -> PathBuf {
        let name: String = title.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).take(60).collect();
        let name = name.trim().trim_start_matches('.').to_string();
        let name = if name.is_empty() { "Playlist".into() } else { name };
        (1..).map(|n| self.0.join(if n == 1 { format!("{name}.m3u8") } else { format!("{name} {n}.m3u8") })).find(|p| !p.exists()).unwrap_or_default()
    }

    pub fn create(&self, title: &str, entries: &[Entry]) -> Result<PathBuf, String> {
        let p = self.free(title);
        self.write(&p, title, entries).map(|_| p)
    }

    /// Adds what is not in it yet; how many that were.
    pub fn add(&self, path: &Path, new: &[Entry]) -> Result<usize, String> {
        let mut p = self.read(path)?;
        let before = p.entries.len();
        for e in new {
            if p.entries.iter().all(|o| o.uri != e.uri) {
                p.entries.push(e.clone());
            }
        }
        let n = p.entries.len() - before;
        if n > 0 {
            self.write(path, &p.title, &p.entries)?;
        }
        Ok(n)
    }

    /// The file follows its title.
    pub fn rename(&self, path: &Path, title: &str) -> Result<PathBuf, String> {
        let p = self.read(path)?;
        let to = self.free(title);
        self.write(path, title, &p.entries)?;
        std::fs::rename(path, &to).map_err(|e| e.to_string())?;
        Ok(to)
    }

    pub fn delete(&self, path: &Path) -> Result<(), String> {
        gio::File::for_path(path).trash(gio::Cancellable::NONE).map_err(|e| e.message().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("splash-media-lists-{}", std::process::id()));
        let s = Store(dir.join("Playlists"));
        assert!(s.all().is_empty());
        let song = Entry { title: "A\nsong".into(), artist: "S".into(), length: 61.4, ..Entry::file(Path::new("/m/a b.flac")) };
        let video = Entry { uri: "https://www.youtube.com/watch?v=abcdefghi-1".into(), title: "V, one".into(), picture: "https://i/1".into(), ..Default::default() };
        let p = s.create("../Road: trip", &[song.clone()]).unwrap();
        assert_eq!(p, s.0.join("-Road: trip.m3u8"));
        assert_eq!((s.add(&p, &[video.clone(), song.clone()]), s.add(&p, &[video.clone()])), (Ok(1), Ok(0)));
        let r = s.read(&p).unwrap();
        assert_eq!((r.title.as_str(), r.count), ("../Road: trip", 2));
        assert_eq!(r.entries, [Entry { title: "A song".into(), length: 61.0, ..song }, video]);
        assert!(std::fs::read_to_string(&p).unwrap().contains("\n/m/a b.flac\n"));
        let q = s.rename(&p, "New").unwrap();
        assert_eq!((s.all().len(), s.all()[0].title.as_str(), q.file_name().unwrap().to_str()), (1, "New", Some("New.m3u8")));
        assert_eq!(s.create("New", &[]).unwrap().file_name().unwrap(), "New 2.m3u8");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn of_others() {
        let (name, e) = parse("\u{feff}#EXTM3U\r\n#EXTVLCOPT:x=1\r\n#EXTINF:12 a=\"b\",T\r\nsub/x.mp3\r\n/abs#1.mp3\nav://lavfi:x\nhttps://r.example/live\n#end", Path::new("/m"));
        assert_eq!(name, None);
        assert_eq!(e.iter().map(|e| e.uri.as_str()).collect::<Vec<_>>(), ["file:///m/sub/x.mp3", "file:///abs%231.mp3", "https://r.example/live"]);
        assert_eq!((e[0].length, e[0].other.len()), (12.0, 1));
        let again = parse(&text("T", &e), Path::new("/"));
        assert_eq!((again.0.as_deref(), again.1.len(), &again.1[0]), (Some("T"), 3, &e[0]));
        assert_eq!(again.1[1].uri, e[1].uri);
    }

    #[test]
    fn videos() {
        let y = |u: &str| Entry { uri: u.into(), ..Default::default() }.youtube().map(String::from);
        assert_eq!(y("https://youtu.be/abcdefghi_1?t=3").as_deref(), Some("abcdefghi_1"));
        assert_eq!((y("https://www.youtube.com/watch?v=short"), y("file:///a"), y("https://evil.example/watch?v=abcdefghi_1")), (None, None, None));
    }

    #[test]
    fn too_large() {
        let p = std::env::temp_dir().join(format!("splash-media-large-{}.m3u8", std::process::id()));
        std::fs::File::create(&p).unwrap().set_len(1 << 30).unwrap();
        assert_eq!(Store(std::env::temp_dir()).read(&p).err().unwrap(), "The playlist is too large.");
        std::fs::remove_file(p).unwrap();
    }
}
