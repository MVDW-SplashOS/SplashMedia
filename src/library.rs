//! The videos and music of this computer: finding them in the Videos and
//! Music folders, and their pictures (ffmpeg, kept in ~/.cache/splash-player).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const VIDEO: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "m4v", "mpg", "mpeg", "ts", "m2ts", "mts", "wmv", "flv", "ogv", "3gp", "vob", "asf", "divx"];
const AUDIO: &[&str] = &["mp3", "flac", "ogg", "opus", "oga", "m4a", "aac", "wav", "wma", "aiff", "aif", "ape", "wv", "mka", "alac"];
/// Folders are read this deep, and not more files than this.
const DEPTH: usize = 6;
const MOST: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Video,
    Audio,
}

pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if VIDEO.contains(&ext.as_str()) {
        Some(Kind::Video)
    } else {
        AUDIO.contains(&ext.as_str()).then_some(Kind::Audio)
    }
}

/// A card in the library: one video, or a folder of music.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    pub subtitle: String,
    pub files: Vec<PathBuf>,
}

/// 2 before 10.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    fn number(i: &mut std::iter::Peekable<std::str::Chars>) -> (u128, usize) {
        let (mut n, mut len) = (0u128, 0);
        while let Some(d) = i.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(d as u128);
            len += 1;
            i.next();
        }
        (n, len)
    }
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let o = number(&mut a).cmp(&number(&mut b));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
    entries.sort_by(|a, b| natural(&a.file_name().to_string_lossy(), &b.file_name().to_string_lossy()));
    for e in entries {
        let Ok(t) = e.file_type() else { continue };
        let path = e.path();
        // links to files, not to folders: those can go round
        if t.is_dir() && depth > 0 {
            walk(&path, depth - 1, out);
        } else if (t.is_file() || (t.is_symlink() && path.is_file())) && out.len() < MOST {
            out.push(path);
        }
    }
}

/// The playable files in a folder, in order.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    walk(dir, DEPTH, &mut all);
    all.retain(|p| kind(p).is_some());
    all
}

/// "The_Movie.2019.mkv": as it is but without the ending and underscores.
pub fn title(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().replace('_', " ").trim().to_string()
}

/// Newest first.
pub fn videos(dir: &Path) -> Vec<Item> {
    let mut all: Vec<_> = files(dir).into_iter().filter(|p| kind(p) == Some(Kind::Video)).map(|p| (p.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH), p)).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter()
        .map(|(_, p)| {
            let folder = p.parent().filter(|d| *d != dir).and_then(|d| d.file_name()).unwrap_or_default().to_string_lossy().into_owned();
            Item { title: title(&p), subtitle: folder, files: vec![p] }
        })
        .collect()
}

/// A folder is an album; files directly in Music are cards of their own.
pub fn music(dir: &Path) -> Vec<Item> {
    let mut albums: Vec<(PathBuf, Item)> = Vec::new();
    for p in files(dir).into_iter().filter(|p| kind(p) == Some(Kind::Audio)) {
        let folder = p.parent().unwrap_or(dir).to_path_buf();
        if folder == dir {
            albums.push((PathBuf::new(), Item { title: title(&p), subtitle: String::new(), files: vec![p] }));
        } else if let Some((_, a)) = albums.iter_mut().find(|(f, _)| *f == folder) {
            a.files.push(p);
        } else {
            let above = folder.parent().filter(|d| *d != dir).and_then(|d| d.file_name()).unwrap_or_default().to_string_lossy().into_owned();
            let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
            albums.push((folder, Item { title: name, subtitle: above, files: vec![p] }));
        }
    }
    let mut all: Vec<Item> = albums.into_iter().map(|(_, a)| a).collect();
    all.sort_by(|a, b| natural(&a.title, &b.title));
    all
}

fn cache(key: &str) -> PathBuf {
    let sum = glib::compute_checksum_for_string(glib::ChecksumType::Sha256, key).unwrap_or_default();
    glib::user_cache_dir().join("splash-player/pictures").join(format!("{sum}.jpg"))
}

/// Writes a file through a neighbour: nobody sees half a picture.
fn make(to: &Path, f: impl FnOnce(&Path) -> bool) -> Option<PathBuf> {
    std::fs::create_dir_all(to.parent()?).ok()?;
    let part = to.with_extension("part.jpg");
    let ok = f(&part) && part.metadata().is_ok_and(|m| m.len() > 0);
    if ok && std::fs::rename(&part, to).is_ok() {
        return Some(to.to_path_buf());
    }
    let _ = std::fs::remove_file(part);
    None
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> bool {
    use std::process::{Command, Stdio};
    // files are not trusted to end; `timeout` is in coreutils
    Command::new("timeout").arg("20").arg(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// The picture of a file: a still, the cover in it, or one next to it. Slow:
/// for a thread.
pub fn picture(path: &Path) -> Option<PathBuf> {
    let audio = kind(path) == Some(Kind::Audio);
    if audio {
        for name in ["cover.jpg", "folder.jpg", "cover.png", "folder.png", "Cover.jpg", "Folder.jpg", "front.jpg"] {
            let p = path.with_file_name(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let changed = path.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let to = cache(&format!("{}\n{changed}", path.display()));
    if to.is_file() {
        return Some(to);
    }
    let still = |at: &str| {
        make(&to, |part| {
            let mut a: Vec<&std::ffi::OsStr> = ["-v", "error", "-nostdin", "-ss", at, "-i"].map(AsRef::as_ref).to_vec();
            let filter = if audio { "scale=480:-2" } else { "thumbnail=24,scale=480:-2" };
            a.push(path.as_os_str());
            a.extend(["-map", "0:v:0", "-frames:v", "1", "-vf", filter, "-y"].map(AsRef::<std::ffi::OsStr>::as_ref));
            a.push(part.as_os_str());
            run("ffmpeg", &a)
        })
    };
    if audio { still("0") } else { still("20").or_else(|| still("0")) }
}

/// The picture at an https address. Slow: for a thread.
pub fn download(url: &str) -> Option<PathBuf> {
    if !url.starts_with("https://") {
        return None;
    }
    let to = cache(url);
    if to.is_file() {
        return Some(to);
    }
    make(&to, |part| run("curl", &["--silent", "--fail", "--location", "--proto", "=https", "--max-time", "15", "--max-filesize", "3000000", "--user-agent", "Mozilla/5.0", "--output"].map(AsRef::as_ref).into_iter().chain([part.as_os_str(), "--".as_ref(), url.as_ref()]).collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order() {
        let mut v = ["b", "Track 10", "track 2", "Track 02b", "a"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "b", "track 2", "Track 02b", "Track 10"]);
    }

    #[test]
    fn scan() {
        let dir = std::env::temp_dir().join(format!("splash-player-library-{}", std::process::id()));
        for f in ["Film_one.mkv", "Show/E2.mp4", "Show/E10.mp4", "notes.txt", ".hidden/x.mp4", "Band/Album/10 b.flac", "Band/Album/2 a.flac", "single.mp3"] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        std::os::unix::fs::symlink(&dir, dir.join("loop")).unwrap();
        let v = videos(&dir);
        assert_eq!(v.len(), 3);
        assert!(v.iter().any(|i| i.title == "Film one" && i.subtitle.is_empty()) && v.iter().any(|i| i.title == "E10" && i.subtitle == "Show"));
        let m = music(&dir);
        assert_eq!(m.iter().map(|i| (i.title.as_str(), i.subtitle.as_str(), i.files.len())).collect::<Vec<_>>(), [("Album", "Band", 2), ("single", "", 1)]);
        assert!(m[0].files[0].ends_with("2 a.flac"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
