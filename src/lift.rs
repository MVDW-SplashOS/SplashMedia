//! An object of a picture by itself: hold the pointer on it, or draw a line
//! around it, and it comes off the picture, to be copied, saved, dragged away or looked up. splash-cut
//! finds it, on this computer; only looking it up sends it anywhere.

use crate::image::Turn;
use crate::text;
use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use splash_ocr_client::{can_cut, picture, Cut, Cutter};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long it takes to come off, in microseconds.
const RISE: f32 = 220_000.0;
/// A line goes around something when its ends are not further from each other
/// than this part of it, and when it is no line there and back.
const OPEN: f64 = 0.35;
const FLAT: f64 = 0.1;
/// So far a way goes before it tells whether it bends, and so much it does then
/// (15 degrees: a ring that is 600 wide, but not an arm that is not exact).
const TELLS: f64 = 160.0;
const BEND: f64 = 0.26;
/// Smaller than this on the screen is nothing that was drawn.
const SMALL: f64 = 12.0;
/// What is looked up is not larger than this, along the longest side.
const ASKED: usize = 1000;
/// What was made to be dragged or looked up stays this long.
const KEPT: Duration = Duration::from_secs(600);

pub fn available() -> bool {
    can_cut()
}

/// Which object is meant, in the pixels of the picture as it is held.
pub enum What {
    At((f64, f64)),
    /// what this line was drawn around
    Around(Vec<(f64, f64)>),
}

/// Whether this line, with `scale` pixels of the screen for each, goes around
/// something.
pub fn goes_around(line: &[(f64, f64)], scale: f64) -> bool {
    let (Some(a), Some(z)) = (line.first(), line.last()) else { return false };
    let far = |a: &(f64, f64), b: &(f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let long: f64 = line.windows(2).map(|p| far(&p[0], &p[1])).sum();
    let span = |f: fn(&(f64, f64)) -> f64| line.iter().map(f).fold(f64::MIN, f64::max) - line.iter().map(f).fold(f64::MAX, f64::min);
    let (w, h) = (span(|p| p.0), span(|p| p.1));
    let next = line.iter().skip(1).chain([a]);
    let inside = line.iter().zip(next).map(|(p, q)| p.0 * q.1 - q.0 * p.1).sum::<f64>().abs() / 2.0;
    w.min(h) * scale >= SMALL && far(a, z) <= long * OPEN && inside >= w * h * FLAT
}

/// The way of a pointer that holds something, on the screen: around it (true),
/// or away with it (false)? None: not far enough to tell.
pub fn bends(way: &[(f64, f64)]) -> Option<bool> {
    let far = |a: &(f64, f64), b: &(f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let mut long = 0.0;
    let mut half = None;
    for p in way.windows(2) {
        long += far(&p[0], &p[1]);
        if long >= TELLS / 2.0 && half.is_none() {
            half = Some(p[1]);
        }
    }
    let (a, z, m) = (way.first()?, way.last().filter(|_| long >= TELLS)?, half?);
    let (u, v) = ((m.0 - a.0, m.1 - a.1), (z.0 - m.0, z.1 - m.1));
    Some((u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1).abs() >= BEND)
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

    /// `each` gets the object, and once more when it is sharper.
    pub fn cut(&self, t: &gdk::Texture, what: &What, each: impl Fn(Piece)) -> Result<bool, String> {
        self.prepare(t)?;
        let mut l = self.laid.lock().unwrap_or_else(|l| l.into_inner());
        let Laid { size, pixels, cutter } = &mut *l;
        let each = |c: Cut| {
            if c.w > 0 && c.h > 0 && c.x + c.w <= size.0 && c.y + c.h <= size.1 {
                each(Piece { x: c.x, y: c.y, w: c.w, h: c.h, pixels: c.out_of(pixels, size.0) });
            }
        };
        let cut = cutter.as_mut().ok_or("no splash-cut")?;
        let r = match what {
            What::At((x, y)) => cut.object(*x, *y, each),
            What::Around(line) => cut.around(line, each),
        };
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
    pixels: glib::Bytes,
    since: i64,
}

impl Lifted {
    /// `before`: it was there already, less sharp.
    pub fn new(p: Piece, before: Option<&Lifted>) -> Lifted {
        let still = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations());
        let now = if still { i64::MIN / 2 } else { glib::monotonic_time() };
        let bytes = glib::Bytes::from_owned(p.pixels);
        let texture = gdk::MemoryTexture::new(p.w as i32, p.h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, p.w * 4).upcast();
        Lifted { texture, at: (p.x as f64, p.y as f64, p.w as f64, p.h as f64), pixels: bytes, since: before.map_or(now, |b| b.since) }
    }

    /// 0 to 1, and slower at the end.
    fn risen(&self) -> f32 {
        let t = (glib::monotonic_time().saturating_sub(self.since) as f32 / RISE).clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    pub fn rises(&self) -> bool {
        self.risen() < 1.0
    }

    /// On the object itself, or not further beside it than `near`.
    pub fn over(&self, (x, y): (f64, f64), near: f64) -> bool {
        let (l, t, w, h) = self.at;
        let on = |x: f64, y: f64| (0.0..w).contains(&x) && (0.0..h).contains(&y) && self.pixels[(y as usize * w as usize + x as usize) * 4 + 3] > 0;
        [(0.0, 0.0), (near, 0.0), (-near, 0.0), (0.0, near), (0.0, -near)].iter().any(|(i, j)| on(x - l + i, y - t + j))
    }

    /// A floor, a table: it reaches three sides of the picture, which has this
    /// size.
    pub fn wide(&self, (w, h): (f64, f64)) -> bool {
        let (l, t, pw, ph) = self.at;
        let near = w.max(h) * 0.01;
        [l < near, t < near, l + pw > w - near, t + ph > h - near].into_iter().filter(|s| *s).count() > 2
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
    fn around_something() {
        let round = |part: f64, h: f64| (0..=60).map(|i| (i as f64 / 60.0 * part * std::f64::consts::TAU).sin_cos()).map(|(s, c)| (300.0 + 100.0 * c, 300.0 + h * s)).collect::<Vec<_>>();
        for (part, h, yes) in [(1.0, 80.0, true), (0.8, 80.0, true), (1.4, 80.0, true), (0.5, 80.0, false), (0.25, 80.0, false), (1.0, 3.0, false)] {
            assert_eq!(goes_around(&round(part, h), 1.0), yes, "{part} {h}");
        }
        // from the middle of it outwards, and then around
        assert!(goes_around(&[vec![(300.0, 300.0)], round(1.0, 90.0)].concat(), 1.0));
        // there and back; far too small; nothing
        assert!(!goes_around(&[(0.0, 0.0), (200.0, 200.0), (4.0, 0.0)], 1.0));
        assert!(!goes_around(&round(1.0, 80.0), 0.05) && !goes_around(&[], 1.0) && !goes_around(&[(1.0, 1.0)], 1.0));
    }

    #[test]
    fn around_it_or_away() {
        let arc = |r: f64, long: f64| (0..=20).map(|i| i as f64 / 20.0 * long / r).map(|t| (r * t.sin(), r * (1.0 - t.cos()))).collect::<Vec<_>>();
        assert_eq!([bends(&arc(100.0, 165.0)), bends(&arc(280.0, 165.0)), bends(&arc(1000.0, 165.0)), bends(&arc(100.0, 150.0)), bends(&[])], [Some(true), Some(true), Some(false), None, None]);
        // in one go
        assert_eq!(bends(&[(0.0, 0.0), (900.0, 50.0)]), Some(false));
    }

    #[test]
    fn the_page() {
        let p = page(b"png", (30, 20), 7);
        assert!(p.contains("atob(\"cG5n\")") && p.contains("sideimagesize=30,20") && p.contains("{ type: \"image/png\" }"));
        assert_eq!(name(Some(Path::new("/a/My dog.jpeg"))), "My dog Cut-out.png");
    }
}
