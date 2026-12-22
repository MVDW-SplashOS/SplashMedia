//! Reading pictures: GTK does PNG, JPEG and TIFF, gdk-pixbuf SVG and moving
//! GIFs, and ffmpeg everything else (WebP, AVIF, HEIC, JPEG XL). For threads.

use crate::library;
use gtk::gdk_pixbuf::{Pixbuf, PixbufAnimation};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Larger files than this are not read.
const LARGEST: u64 = 512 << 20;
/// A moving picture is kept whole in memory: not more than this of it.
const FRAMES: usize = 600;
const MOVING: usize = 400 << 20;

#[derive(Clone, Debug)]
pub struct Picture {
    /// more than one: it moves
    pub frames: Vec<(gdk::Texture, Duration)>,
    /// how EXIF says to hold it
    pub turn: Turn,
}

/// Mirrored first, then turned clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    pub quarters: u8,
    pub mirrored: bool,
}

impl Turn {
    fn exif(n: u16) -> Turn {
        let (quarters, mirrored) = match n {
            2 => (0, true),
            3 => (2, false),
            4 => (2, true),
            5 => (3, true),
            6 => (1, false),
            7 => (1, true),
            8 => (3, false),
            _ => (0, false),
        };
        Turn { quarters, mirrored }
    }

    /// For ffmpeg.
    pub fn filter(self) -> String {
        let mut f = if self.mirrored { "hflip,".to_string() } else { String::new() };
        f.push_str(["", "transpose=clock,", "hflip,vflip,", "transpose=cclock,"][self.quarters as usize % 4]);
        f
    }
}

/// The orientation in the EXIF part of a JPEG.
fn orientation(jpeg: &[u8]) -> Option<u16> {
    let mut at = jpeg.starts_with(&[0xff, 0xd8]).then_some(2)?;
    let exif = loop {
        let head = jpeg.get(at..at + 4)?;
        let len = u16::from_be_bytes([head[2], head[3]]) as usize;
        // the picture itself starts: no EXIF
        if head[0] != 0xff || head[1] == 0xda || len < 2 {
            return None;
        }
        let part = jpeg.get(at + 4..at + 2 + len)?;
        if head[1] == 0xe1 && part.starts_with(b"Exif\0\0") {
            break &part[6..];
        }
        at += 2 + len;
    };
    let little = exif.starts_with(b"II");
    let short = |at: usize| exif.get(at..at.checked_add(2)?).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let long = |at: usize| exif.get(at..at.checked_add(4)?).map(|b| if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
    let first = long(4)? as usize;
    (0..short(first)? as usize).map(|i| first + 2 + i * 12).find(|e| short(*e) == Some(0x112)).and_then(|e| short(e + 8))
}

/// How to hold the picture in this file.
pub fn turn(path: &Path) -> Turn {
    use std::io::Read;
    let mut head = Vec::new();
    // EXIF comes first and is at most 64 KiB; others may be before it
    let read = std::fs::File::open(path).and_then(|f| f.take(512 << 10).read_to_end(&mut head));
    if read.is_ok() { orientation(&head).map_or(Turn::default(), Turn::exif) } else { Turn::default() }
}

fn still(texture: gdk::Texture, turn: Turn) -> Picture {
    Picture { frames: vec![(texture, Duration::ZERO)], turn }
}

fn moving(path: &Path) -> Option<Picture> {
    #[allow(deprecated)]
    let all = PixbufAnimation::from_file(path).ok().filter(|a| !a.is_static_image())?;
    let mut now = SystemTime::now();
    let mut frames = Vec::new();
    let mut size = 0;
    #[allow(deprecated)]
    let i = all.iter(Some(now));
    #[allow(deprecated)]
    let end = |frames: usize, size: usize| i.delay_time().is_none() || frames >= FRAMES || size > MOVING;
    let first = i.pixbuf();
    loop {
        #[allow(deprecated)]
        let p = i.pixbuf();
        size += p.byte_length();
        #[allow(deprecated)]
        let wait = i.delay_time().unwrap_or_default().max(Duration::from_millis(20));
        #[allow(deprecated)]
        frames.push((gdk::Texture::for_pixbuf(&p.copy()?), wait));
        now += wait;
        #[allow(deprecated)]
        i.advance(now);
        // gdk-pixbuf does not tell when it starts again
        #[allow(deprecated)]
        if end(frames.len(), size) || (frames.len() > 1 && i.pixbuf().read_pixel_bytes() == first.read_pixel_bytes()) {
            break;
        }
    }
    Some(Picture { frames, turn: Turn::default() })
}

pub fn read(path: &Path) -> Result<Picture, String> {
    let size = path.metadata().map_err(|e| e.to_string())?.len();
    if size > LARGEST {
        return Err("The picture is too large.".into());
    }
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if ext == "gif" {
        if let Some(p) = moving(path) {
            return Ok(p);
        }
    }
    // drawings have no size of their own: sharp when it is zoomed
    if ext == "svg" || ext == "svgz" {
        return Pixbuf::from_file_at_scale(path, 2048, 2048, true).map(|p| still(gdk::Texture::for_pixbuf(&p), Turn::default())).map_err(|e| e.message().to_string());
    }
    if let Ok(t) = gdk::Texture::from_filename(path) {
        return Ok(still(t, turn(path)));
    }
    let dir = glib::mkdtemp(glib::tmp_dir().join("splash-media-XXXXXX")).ok_or("There is no place for temporary files.")?;
    let png = dir.join("picture.png");
    let a = ["-v", "error", "-nostdin", "-i"].map(AsRef::<std::ffi::OsStr>::as_ref).into_iter().chain([path.as_os_str()]).chain(["-frames:v", "1", "-c:v", "png", "-y"].map(AsRef::as_ref)).chain([png.as_os_str()]).collect::<Vec<_>>();
    let made = library::run("ffmpeg", &a);
    let t = gdk::Texture::from_filename(&png);
    let _ = std::fs::remove_dir_all(dir);
    t.ok().filter(|_| made).map(|t| still(t, Turn::default())).ok_or("It is damaged, or of a kind that Media does not know.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(order: &[u8; 2], tag: &[u8]) -> Vec<u8> {
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend(order);
        exif.extend(tag);
        let mut j = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xe1];
        j.extend((exif.len() as u16 + 2).to_be_bytes());
        j.extend(exif);
        j
    }

    #[test]
    fn exif() {
        let little = jpeg(b"II", &[42, 0, 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        let big = jpeg(b"MM", &[0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, 8, 0, 0]);
        assert_eq!((orientation(&little), orientation(&big)), (Some(6), Some(8)));
        // cut off or nonsense
        for n in 0..little.len() - 3 {
            assert_eq!(orientation(&little[..n]), None);
        }
        assert_eq!(orientation(&jpeg(b"II", &[42, 0, 0xff, 0xff, 0xff, 0xff])), None);
        assert_eq!(Turn::exif(6), Turn { quarters: 1, mirrored: false });
        assert_eq!(Turn::exif(99), Turn::default());
        assert_eq!(Turn::exif(5).filter(), "hflip,transpose=cclock,");
    }

    #[test]
    fn all_ways_to_hold_it() {
        let all: Vec<_> = (1..=9).map(|n| Turn::exif(n)).map(|t| (t.quarters, t.mirrored)).collect();
        assert_eq!(all, [(0, false), (0, true), (2, false), (2, true), (3, true), (1, false), (1, true), (3, false), (0, false)]);
        // the picture starts, and no EXIF was there
        assert_eq!(orientation(&[0xff, 0xd8, 0xff, 0xda, 0, 9]), None);
    }

    #[test]
    fn other_kinds() {
        let dir = std::env::temp_dir().join(format!("splash-media-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let huge = dir.join("huge.png");
        std::fs::File::create(&huge).unwrap().set_len(LARGEST + 1).unwrap();
        assert_eq!(read(&huge).err().unwrap(), "The picture is too large.");
        assert!(read(&dir.join("none.png")).is_err());
        let bad = dir.join("bad.svg");
        std::fs::write(&bad, "<svg").unwrap();
        assert!(read(&bad).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
