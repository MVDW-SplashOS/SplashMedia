//! An object of a picture by itself: hold the pointer on it and it comes off
//! the picture, to be copied, saved, dragged away or looked up. splash-cut
//! finds it, on this computer; only looking it up sends it anywhere.

use crate::image::Turn;
use crate::text;
use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use splash_ocr_client::{can_cut, picture, Cutter};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long it takes to come off, in microseconds.
const RISE: f32 = 220_000.0;
/// What is looked up is not larger than this, along the longest side.
const ASKED: usize = 1000;
/// What was made to be dragged or looked up stays this long.
const KEPT: Duration = Duration::from_secs(600);

pub fn available() -> bool {
    can_cut()
}

/// An object, in the pixels of the picture as it is held.
pub struct Piece {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// 4 bytes a pixel, red first
    pub pixels: Vec<u8>,
}

#[derive(Default)]
struct Laid {
    size: (usize, usize),
    pixels: Vec<u8>,
    cutter: Option<Cutter>,
}

/// A picture on the table, held like this, ready to be cut. Its functions are
/// for a thread.
#[derive(Clone)]
pub struct Table {
    pub turn: Turn,
    laid: Arc<Mutex<Laid>>,
}

impl Table {
    pub fn new(turn: Turn) -> Table {
        Table { turn, laid: Arc::default() }
    }

    /// Has the picture looked at, so that cutting takes no time.
    pub fn prepare(&self, t: &gdk::Texture) -> Result<(), String> {
        let mut l = self.laid.lock().unwrap_or_else(|l| l.into_inner());
        if l.pixels.is_empty() {
            let (w, h, pixels) = text::pixels(t);
            let (w, h, pixels) = text::held(&pixels, (w, h), self.turn);
            (l.size, l.pixels) = ((w, h), pixels);
        }
        if l.cutter.is_none() {
            l.cutter = Some(Cutter::new(&picture(l.size.0 as u32, l.size.1 as u32, &l.pixels))?);
        }
        Ok(())
    }

    /// `each` gets the object at this place, and once more when it is sharper.
    pub fn cut(&self, t: &gdk::Texture, (x, y): (f64, f64), each: impl Fn(Piece)) -> Result<bool, String> {
        self.prepare(t)?;
        let mut l = self.laid.lock().unwrap_or_else(|l| l.into_inner());
        let Laid { size, pixels, cutter } = &mut *l;
        let r = cutter.as_mut().ok_or("no splash-cut")?.object(x, y, |c| {
            if c.w > 0 && c.h > 0 && c.x + c.w <= size.0 && c.y + c.h <= size.1 {
                each(Piece { x: c.x, y: c.y, w: c.w, h: c.h, pixels: c.out_of(pixels, size.0) });
            }
        });
        // (the next time with a new one)
        if r.is_err() {
            *cutter = None;
        }
        r
    }
}

/// What came off the picture.
#[derive(Clone)]
pub struct Lifted {
    pub texture: gdk::Texture,
    /// left, top, width and height in the picture as it is held
    pub at: (f64, f64, f64, f64),
    since: i64,
}

impl Lifted {
    /// `before`: it was there already, less sharp.
    pub fn new(p: Piece, before: Option<&Lifted>) -> Lifted {
        let still = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations());
        let now = if still { i64::MIN / 2 } else { glib::monotonic_time() };
        let bytes = glib::Bytes::from_owned(p.pixels);
        let texture = gdk::MemoryTexture::new(p.w as i32, p.h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, p.w * 4).upcast();
        Lifted { texture, at: (p.x as f64, p.y as f64, p.w as f64, p.h as f64), since: before.map_or(now, |b| b.since) }
    }

    /// 0 to 1, and slower at the end.
    fn risen(&self) -> f32 {
        let t = (glib::monotonic_time().saturating_sub(self.since) as f32 / RISE).clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    pub fn rises(&self) -> bool {
        self.risen() < 1.0
    }

    pub fn over(&self, (x, y): (f64, f64)) -> bool {
        let (l, t, w, h) = self.at;
        (l..l + w).contains(&x) && (t..t + h).contains(&y)
    }

    /// Over the picture, whose middle is at 0, 0 and which has this size.
    pub fn paint(&self, s: &gtk::Snapshot, (w, h): (f32, f32), scale: f32) {
        let k = self.risen();
        s.append_color(&gdk::RGBA::BLACK.with_alpha(0.5 * k), &graphene::Rect::new(-w / 2.0, -h / 2.0, w, h));
        let (x, y, pw, ph) = self.at;
        let (pw, ph) = (pw as f32 * scale, ph as f32 * scale);
        s.save();
        s.translate(&graphene::Point::new(x as f32 * scale - w / 2.0 + pw / 2.0, y as f32 * scale - h / 2.0 + ph / 2.0));
        // (a large one does not leave the window)
        let grow = 1.0 + (12.0 / pw.max(ph).max(1.0)).min(0.05) * k;
        s.scale(grow, grow);
        s.push_shadow(&[gsk::Shadow::new(gdk::RGBA::BLACK.with_alpha(0.6 * k), 0.0, 10.0 * k, 18.0), gsk::Shadow::new(gdk::RGBA::WHITE.with_alpha(0.9 * k), 0.0, 0.0, 5.0)]);
        s.append_scaled_texture(&self.texture, gsk::ScalingFilter::Trilinear, &graphene::Rect::new(-pw / 2.0, -ph / 2.0, pw, ph));
        s.pop();
        s.restore();
    }

    /// Under the pointer while it is dragged.
    pub fn icon(&self) -> Option<gdk::Paintable> {
        let (_, _, w, h) = self.at;
        let k = (192.0 / w.max(h)).min(1.0);
        let (w, h) = ((w * k) as f32, (h * k) as f32);
        let s = gtk::Snapshot::new();
        s.append_scaled_texture(&self.texture, gsk::ScalingFilter::Trilinear, &graphene::Rect::new(0.0, 0.0, w, h));
        s.to_paintable(Some(&graphene::Size::new(w, h)))
    }
}

/// What the object of this picture is called.
pub fn name(of: Option<&Path>) -> String {
    format!("{} Cut-out.png", of.and_then(Path::file_stem).map_or("Picture".into(), |n| n.to_string_lossy()))
}

/// A file only this user can read, for a drag or the browser; the old ones go.
fn put(name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = glib::user_runtime_dir().join("splash-media");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    for f in std::fs::read_dir(&dir)?.flatten() {
        let old = f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > KEPT));
        if old {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?.write_all(bytes)?;
    Ok(path)
}

/// As a file, to be dragged into a folder. For a thread.
pub fn file(t: &gdk::Texture, name: &str) -> Option<PathBuf> {
    put(name, &t.save_to_png_bytes()).inspect_err(|e| eprintln!("cut-out: {e}")).ok()
}

/// On white and not larger than needed.
fn plain(w: usize, h: usize, rgba: &[u8]) -> (usize, usize, Vec<u8>) {
    let k = (w.max(h) as f64 / ASKED as f64).max(1.0);
    let (tw, th) = (((w as f64 / k) as usize).max(1), ((h as f64 / k) as usize).max(1));
    let span = |i: usize, n: usize| (i as f64 * k) as usize..(((i + 1) as f64 * k) as usize).clamp((i as f64 * k) as usize + 1, n.max(1));
    let mut out = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        for x in 0..tw {
            let (mut sum, mut n) = ([0u32; 3], 0);
            for v in span(y, h) {
                for u in span(x, w) {
                    let p = &rgba[(v * w + u) * 4..][..4];
                    let a = p[3] as u32;
                    (0..3).for_each(|c| sum[c] += (p[c] as u32 * a + 255 * (255 - a)) / 255);
                    n += 1;
                }
            }
            out.extend(sum.map(|c| (c / n) as u8));
            out.push(255);
        }
    }
    (tw, th, out)
}

/// A page that hands the picture to Google Lens, as its own page does.
fn page(png: &[u8], (w, h): (usize, usize), now: u128) -> String {
    let data = glib::base64_encode(png);
    format!(
        r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>Looking It Up…</title><meta name="referrer" content="no-referrer">
<style>:root {{ color-scheme: light dark; }} body {{ font: 1.15rem system-ui, sans-serif; text-align: center; margin-top: 30vh; }}</style></head>
<body><p>Looking it up with Google Lens…</p>
<form method="post" enctype="multipart/form-data" action="https://lens.google.com/v3/upload?ep=ccm&amp;re=dcsp&amp;s=4&amp;st={now}&amp;sideimagesize={w},{h}&amp;vpw=1280&amp;vph=800"><input type="file" name="encoded_image" hidden></form>
<script>
const bytes = Uint8Array.from(atob("{data}"), c => c.charCodeAt(0));
const all = new DataTransfer();
all.items.add(new File([bytes], "image.png", {{ type: "image/png" }}));
document.querySelector("input").files = all.files;
document.querySelector("form").submit();
</script></body></html>
"#
    )
}

/// The page for looking this up, as an address for the browser. For a thread.
pub fn asking(t: &gdk::Texture) -> Result<String, String> {
    let (w, h, pixels) = text::pixels(t);
    let (w, h, pixels) = plain(w, h, &pixels);
    let png = gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(pixels), w * 4).save_to_png_bytes();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let path = put(&format!("look-up-{now}.html"), page(&png, (w, h), now).as_bytes()).map_err(|e| e.to_string())?;
    glib::filename_to_uri(path, None).map(Into::into).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_white() {
        assert_eq!(plain(2, 1, &[10, 20, 30, 255, 10, 20, 30, 0]), (2, 1, vec![10, 20, 30, 255, 255, 255, 255, 255]));
        let (w, h, p) = plain(3001, 500, &[80; 3001 * 500 * 4]);
        assert_eq!((w, h, p.len()), (1000, 166, 1000 * 166 * 4));
        assert_eq!(plain(1, 4000, &[255; 16000]).0, 1);
    }

    #[test]
    fn the_page() {
        let p = page(b"png", (30, 20), 7);
        assert!(p.contains("atob(\"cG5n\")") && p.contains("sideimagesize=30,20") && p.contains("{ type: \"image/png\" }"));
        assert_eq!(name(Some(Path::new("/a/My dog.jpeg"))), "My dog Cut-out.png");
    }
}
